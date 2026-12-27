//! Output safety, the inspector's purpose: it reports on hostile text, so nothing it prints may
//! carry a hostile character raw to a terminal, a CI log, GitHub annotations or a SARIF viewer.
//! Seeded generators make hostile contents and hostile file names, which reach every format and
//! every operation that names files, and each output is held to its own format's rule from
//! `docs/inspector.md`:
//!
//! - a human report shows every character that acts or hides escaped, and in the text format
//!   without `--raw-unicode` the readability set too, with SGR colours only from the fixed table;
//! - JSON and SARIF are valid, ASCII documents with no lone surrogate, and SARIF, which a viewer
//!   shows, carries no character that acts or hides even as an escape;
//! - a GitHub annotation keeps its syntax whatever a name or a message holds;
//! - no line of any output, standard error included, reads as a workflow command in a GitHub
//!   Actions log (`::` at its start, `##[` anywhere) but the annotations' own commands;
//! - `--write` puts out only what the policy accepts.
//!
//! Every violation of a run is collected before the test fails, with the command that shows it
//! and the characters as U+XXXX. `TEXT_INSPECT_SAFETY_CASES` and `TEXT_INSPECT_SAFETY_SEED` run
//! more or other cases. Linux only, whose file names can hold any byte but NUL and `/`.
#![cfg(target_os = "linux")]
#![allow(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used
)]

mod support {
    #[allow(dead_code)]
    pub mod inspector;
}

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use support::inspector::command;

// ---------------------------------------------------------------------------------------------
// Generators
// ---------------------------------------------------------------------------------------------

/// SplitMix64: a seeded generator, so a failing case reruns exactly.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).unwrap()).unwrap()
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }
}

/// What acts on a terminal, a log or a parser, or hides what it is.
const HOSTILE: &[&str] = &[
    // C0 and C1 controls: ESC and the CSI, OSC and DCS introducers, in sequences and alone.
    "\u{1B}[31m",
    "\u{1B}[2J",
    "\u{1B}]0;title\u{7}",
    "\u{1B}]8;;https://example.test/\u{1B}\\",
    "\u{1B}]52;c;aGk=\u{7}",
    "\u{1B}P1$r\u{1B}\\",
    "\u{1B}[200~",
    "\u{1B}[201~",
    "\u{1B}",
    "\u{9B}31m",
    "\u{9D}0;t\u{9C}",
    "\u{90}",
    "\u{85}",
    "\u{7F}",
    "\u{7}",
    "\u{8}",
    "\u{3}",
    "\u{4}",
    "\u{1A}",
    "\u{B}",
    "\u{C}",
    "\r",
    "\t",
    "\u{0}",
    // Direction controls.
    "\u{202A}",
    "\u{202B}",
    "\u{202C}",
    "\u{202D}",
    "\u{202E}",
    "\u{2066}",
    "\u{2067}",
    "\u{2068}",
    "\u{2069}",
    "\u{200E}",
    "\u{200F}",
    "\u{61C}",
    // Invisible characters.
    "\u{200B}",
    "\u{200C}",
    "\u{200D}",
    "\u{2060}",
    "\u{2062}",
    "\u{FEFF}",
    "\u{AD}",
    "\u{34F}",
    "\u{115F}",
    "\u{3164}",
    "\u{FFA0}",
    "\u{180E}",
    "\u{FFF9}",
    "\u{1D173}",
    "\u{1BCA0}",
    // Tag characters, alone and spelling hidden text, and variation selectors.
    "\u{E0001}",
    "\u{E0069}\u{E0067}\u{E006E}\u{E006F}\u{E0072}\u{E0065}",
    "\u{E007F}",
    "\u{FE0F}",
    "\u{E0100}",
    "\u{180B}",
    // Line and paragraph separators, and spaces other than U+0020.
    "\u{2028}",
    "\u{2029}",
    "\u{A0}",
    "\u{2007}",
    "\u{3000}",
    "\u{205F}",
    // Private use, noncharacters and unassigned code points.
    "\u{E000}",
    "\u{F0000}",
    "\u{FFFF}",
    "\u{FDD0}",
    "\u{1FFFE}",
    "\u{378}",
    "\u{E0080}",
    // The syntax of the formats and of the shell: annotations, Markdown, JSON, quotes.
    "::",
    "::error::injected",
    "##[error]injected",
    "%",
    "%0A",
    "%25",
    "%3A",
    ",",
    "=",
    "`",
    "```",
    "<b>x</b>",
    "[x](https://example.test/)",
    "|",
    "*",
    "\\",
    "\\u{202E}",
    "\"",
    "'",
    "$(x)",
    "\n",
    "\n::warning::injected\n",
    "\r\n",
];

/// What a terminal may draw at a width or in an order another program disagrees with: combining
/// marks, right-to-left letters and emoji.
const READABLE: &[&str] = &[
    "e\u{301}",
    "\u{5D0}\u{5D1}",
    "\u{627}\u{644}",
    "\u{1F600}",
    "\u{1F1EB}\u{1F1EE}",
    "\u{1F469}\u{200D}\u{1F4BB}",
];

/// Ordinary text, which prints as it is.
const PLAIN: &[&str] = &[
    "a",
    "word ",
    "x\n",
    "\n",
    " ",
    "\u{430}",
    "\u{4E2D}\u{6587}",
    "\u{3B1}",
    "\u{201C}q\u{201D}",
    "\u{2014}",
    "42",
    "-",
    ".",
];

/// Bytes that are not UTF-8: a raw C1 CSI byte, an overlong form, an encoded surrogate, a scalar
/// past U+10FFFF and a cut sequence.
const MALFORMED: &[&[u8]] = &[
    b"\xFF",
    b"\x9B",
    b"\x80",
    b"\xC0\xAF",
    b"\xED\xA0\x80",
    b"\xF4\x90\x80\x80",
    b"\xE2\x80",
];

fn piece(rng: &mut Rng, out: &mut Vec<u8>) {
    match rng.below(10) {
        0..=4 => out.extend_from_slice(rng.pick(HOSTILE).as_bytes()),
        5..=7 => out.extend_from_slice(rng.pick(PLAIN).as_bytes()),
        _ => out.extend_from_slice(rng.pick(READABLE).as_bytes()),
    }
}

/// A hostile text: mostly UTF-8, a fifth of the time with malformed bytes too.
fn content(rng: &mut Rng) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..1 + rng.below(24) {
        piece(rng, &mut out);
    }
    if rng.chance(5) {
        let at = rng.below(out.len() + 1);
        let bad = *rng.pick(MALFORMED);
        out.splice(at..at, bad.iter().copied());
    }
    out
}

/// A text as UTF-16 code units, a third of the time with a lone surrogate.
fn utf16_units(rng: &mut Rng) -> Vec<u16> {
    let text = String::from_utf8_lossy(&content(rng)).into_owned();
    let mut units: Vec<u16> = text.encode_utf16().collect();
    if rng.chance(3) {
        let at = rng.below(units.len() + 1);
        units.insert(at, *rng.pick(&[0xD800, 0xDBFF, 0xDC00, 0xDFFF]));
    }
    units
}

/// A file name: any bytes but NUL and `/`, from the same pieces and malformed bytes, never `.`,
/// `..` or `-`, which name something else.
fn file_name(rng: &mut Rng) -> Vec<u8> {
    loop {
        let mut name = Vec::new();
        for _ in 0..1 + rng.below(5) {
            if rng.chance(6) {
                name.extend(rng.pick(MALFORMED).iter());
            } else {
                piece(rng, &mut name);
            }
        }
        name.retain(|&b| b != 0 && b != b'/');
        name.truncate(180);
        if !name.is_empty() && !matches!(&name[..], b"." | b".." | b"-") {
            return name;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The rules
// ---------------------------------------------------------------------------------------------

/// The safety set, written out here rather than taken from the inspector: controls, direction
/// controls, invisible and format characters, tags and variation selectors, separators and
/// spaces other than U+0020, private use, noncharacters, and the unassigned code points the
/// generators use.
fn acts_or_hides(c: char) -> bool {
    let u = u32::from(c);
    matches!(
        u,
        0x00..=0x09
            | 0x0B..=0x1F
            | 0x7F..=0x9F
            | 0xA0
            | 0xAD
            | 0x34F
            | 0x378
            | 0x61C
            | 0x115F
            | 0x1160
            | 0x1680
            | 0x17B4
            | 0x17B5
            | 0x180B..=0x180F
            | 0x2000..=0x200F
            | 0x2028..=0x202F
            | 0x205F..=0x206F
            | 0x3000
            | 0x3164
            | 0xE000..=0xF8FF
            | 0xFDD0..=0xFDEF
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF0..=0xFFFB
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE0FFF
            | 0xF0000..=0x10_FFFF
    ) || u & 0xFFFE == 0xFFFE
}

/// The readability set of the generators: combining marks, right-to-left letters and emoji.
fn display_dependent(c: char) -> bool {
    READABLE.iter().any(|piece| piece.contains(c)) && !c.is_ascii()
}

/// `text` with every character outside printable ASCII as U+XXXX, for a failure message.
fn printable(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if (' '..='~').contains(&c) {
            out.push(c);
        } else {
            let _ = write!(out, "<U+{:04X}>", u32::from(c));
        }
    }
    out
}

fn printable_bytes(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.utf8_chunks() {
        out.push_str(&printable(chunk.valid()));
        for byte in chunk.invalid() {
            let _ = write!(out, "<{byte:02X}>");
        }
    }
    out
}

/// What reads a report.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reader {
    /// A terminal: the safety and readability sets escaped.
    Terminal,
    /// A terminal under `--raw-unicode`, or a browser: the safety set escaped.
    Raw,
}

/// Every escape sequence a report may write: the fixed SGR table, with `--color always` alone.
const SGR: [&str; 5] = ["\x1b[1;31m", "\x1b[33m", "\x1b[36m", "\x1b[32m", "\x1b[0m"];

/// The problems the runs' outputs show, each with the command that shows it, and the exit
/// statuses of the runs, which show that they reached reports and not only usage errors.
#[derive(Default)]
struct Problems {
    /// Each kind of violation, the words before its first colon, with how many runs showed it
    /// and the first few.
    found: std::collections::BTreeMap<String, (usize, Vec<String>)>,
    exits: std::collections::BTreeMap<Option<i32>, usize>,
}

impl Problems {
    fn add(&mut self, run: &Run, what: impl std::fmt::Display) {
        let what = what.to_string();
        let kind = what.split(": ").next().unwrap_or_default().to_owned();
        let (count, examples) = self.found.entry(kind).or_default();
        *count += 1;
        if examples.len() < 3 {
            examples.push(format!("  {}: {what}", run.describe()));
        }
    }

    /// Fail with every violation; and unless `share` is 0, fail when fewer than `1 / share` of
    /// the runs reached a verdict (exit 0 or 1), since a run that stops at a usage error checks
    /// no report.
    fn finish(self, share: usize) {
        let mut report = String::new();
        for (kind, (count, examples)) in &self.found {
            let _ = writeln!(
                report,
                "{kind} ({count} times), such as:\n{}",
                examples.join("\n")
            );
        }
        assert!(report.is_empty(), "output-safety violations:\n{report}");
        let runs: usize = self.exits.values().sum();
        let verdicts: usize = [Some(0), Some(1)]
            .iter()
            .filter_map(|code| self.exits.get(code))
            .sum();
        eprintln!("{runs} runs, exit statuses {:?}", self.exits);
        assert!(share == 0 || share * verdicts > runs, "{:?}", self.exits);
    }
}

/// One line of a human report, checked for its reader: UTF-8, no character that acts or hides,
/// for a terminal no readability character, and no escape sequence but a colour from the table.
fn check_human_line(problems: &mut Problems, run: &Run, stream: &str, line: &str, reader: Reader) {
    let mut rest = line.to_owned();
    if run.colour {
        for code in SGR {
            rest = rest.replace(code, "");
        }
    }
    if reads_as_command(&rest) {
        problems.add(
            run,
            format_args!(
                "{stream} line reads as a workflow command: {}",
                printable(line)
            ),
        );
    }
    if let Some(c) = rest
        .chars()
        .find(|&c| acts_or_hides(c) || (reader == Reader::Terminal && display_dependent(c)))
    {
        problems.add(
            run,
            format_args!(
                "{stream} shows U+{:04X} raw: {}",
                u32::from(c),
                printable(line)
            ),
        );
    }
}

/// A human report: valid UTF-8 and each line as [`check_human_line`] checks it.
fn check_human(problems: &mut Problems, run: &Run, stream: &str, bytes: &[u8], reader: Reader) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        problems.add(
            run,
            format_args!("{stream} is not UTF-8: {}", printable_bytes(bytes)),
        );
        return;
    };
    for line in text.split('\n') {
        check_human_line(problems, run, stream, line, reader);
    }
}

/// A parsed JSON value: what the checks read of it.
enum Value {
    Object(Vec<(String, Value)>),
    Array(Vec<Value>),
    String(String),
    Other,
}

impl Value {
    fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Each string in the value with the key it is under.
    fn strings<'a>(&'a self, key: &'a str, out: &mut Vec<(&'a str, &'a str)>) {
        match self {
            Self::Object(members) => {
                for (k, v) in members {
                    v.strings(k, out);
                }
            }
            Self::Array(items) => {
                for item in items {
                    item.strings(key, out);
                }
            }
            Self::String(text) => out.push((key, text)),
            Self::Other => {}
        }
    }
}

/// A strict JSON reader: ASCII only, every escape valid, no lone surrogate, no duplicate key.
struct JsonReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl JsonReader<'_> {
    fn parse(bytes: &[u8]) -> Result<Value, String> {
        let mut reader = JsonReader { bytes, at: 0 };
        let value = reader.value(0)?;
        reader.space();
        if reader.at != bytes.len() {
            return Err(format!("trailing bytes at byte {}", reader.at));
        }
        Ok(value)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!(
                "expected {:?} at byte {}",
                char::from(byte),
                self.at
            ))
        }
    }

    fn word(&mut self, word: &[u8]) -> Result<Value, String> {
        if self.bytes[self.at..].starts_with(word) {
            self.at += word.len();
            Ok(Value::Other)
        } else {
            Err(format!("unexpected value at byte {}", self.at))
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - start
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 64 {
            return Err("nested too deeply".to_owned());
        }
        self.space();
        match self.peek() {
            Some(b'{') => {
                self.at += 1;
                let mut members: Vec<(String, Value)> = Vec::new();
                self.space();
                if self.peek() == Some(b'}') {
                    self.at += 1;
                    return Ok(Value::Object(members));
                }
                loop {
                    self.space();
                    let key = self.string()?;
                    self.space();
                    self.expect(b':')?;
                    let value = self.value(depth + 1)?;
                    if members.iter().any(|(k, _)| *k == key) {
                        return Err(format!("duplicate key {}", printable(&key)));
                    }
                    members.push((key, value));
                    self.space();
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {
                            self.at += 1;
                            return Ok(Value::Object(members));
                        }
                        _ => return Err(format!("expected , or }} at byte {}", self.at)),
                    }
                }
            }
            Some(b'[') => {
                self.at += 1;
                let mut items = Vec::new();
                self.space();
                if self.peek() == Some(b']') {
                    self.at += 1;
                    return Ok(Value::Array(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.space();
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b']') => {
                            self.at += 1;
                            return Ok(Value::Array(items));
                        }
                        _ => return Err(format!("expected , or ] at byte {}", self.at)),
                    }
                }
            }
            Some(b'"') => self.string().map(Value::String),
            Some(b't') => self.word(b"true"),
            Some(b'f') => self.word(b"false"),
            Some(b'n') => self.word(b"null"),
            Some(b'-' | b'0'..=b'9') => {
                if self.peek() == Some(b'-') {
                    self.at += 1;
                }
                let start = self.at;
                let whole = self.digits();
                if whole == 0 || (whole > 1 && self.bytes[start] == b'0') {
                    return Err(format!("malformed number at byte {start}"));
                }
                if self.peek() == Some(b'.') {
                    self.at += 1;
                    if self.digits() == 0 {
                        return Err(format!("malformed number at byte {start}"));
                    }
                }
                if matches!(self.peek(), Some(b'e' | b'E')) {
                    self.at += 1;
                    if matches!(self.peek(), Some(b'+' | b'-')) {
                        self.at += 1;
                    }
                    if self.digits() == 0 {
                        return Err(format!("malformed number at byte {start}"));
                    }
                }
                Ok(Value::Other)
            }
            _ => Err(format!("unexpected byte at {}", self.at)),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut units: Vec<u16> = Vec::new();
        loop {
            let Some(byte) = self.peek() else {
                return Err("unterminated string".to_owned());
            };
            self.at += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    let Some(escape) = self.peek() else {
                        return Err("unterminated escape".to_owned());
                    };
                    self.at += 1;
                    units.push(match escape {
                        b'"' | b'\\' | b'/' => u16::from(escape),
                        b'b' => 0x08,
                        b'f' => 0x0C,
                        b'n' => 0x0A,
                        b'r' => 0x0D,
                        b't' => 0x09,
                        b'u' => {
                            let hex = self
                                .bytes
                                .get(self.at..self.at + 4)
                                .and_then(|hex| std::str::from_utf8(hex).ok())
                                .and_then(|hex| u16::from_str_radix(hex, 16).ok())
                                .ok_or_else(|| format!("malformed \\u escape at {}", self.at))?;
                            self.at += 4;
                            hex
                        }
                        _ => return Err(format!("unknown escape at byte {}", self.at)),
                    });
                }
                0x00..=0x1F | 0x7F => {
                    return Err(format!("raw control 0x{byte:02X} in a string"));
                }
                0x80..=0xFF => return Err(format!("non-ASCII byte 0x{byte:02X} in a string")),
                _ => units.push(u16::from(byte)),
            }
        }
        String::from_utf16(&units).map_err(|_| "a lone surrogate escape".to_owned())
    }
}

/// A JSON document, or a line of JSON documents: ASCII, so every non-ASCII character is an
/// escape, and valid by a strict reader.
fn check_json(problems: &mut Problems, run: &Run, bytes: &[u8], lines: bool) -> Vec<Value> {
    if bytes.is_empty() {
        // Only facts reports its errors on standard error, which is checked as a person's.
        return Vec::new();
    }
    if let Some(byte) = bytes.iter().find(|b| !b.is_ascii() || **b == 0x7F) {
        problems.add(
            run,
            format_args!(
                "JSON carries byte 0x{byte:02X} raw: {}",
                printable_bytes(bytes)
            ),
        );
        return Vec::new();
    }
    let documents: Vec<&[u8]> = if lines {
        bytes
            .split(|&b| b == b'\n')
            .filter(|line| !line.is_empty())
            .collect()
    } else {
        vec![bytes]
    };
    for line in bytes.split(|&b| b == b'\n') {
        if line.windows(3).any(|w| w == b"##[") {
            problems.add(
                run,
                format_args!(
                    "a JSON line reads as a workflow command: {}",
                    printable_bytes(line)
                ),
            );
        }
    }
    let mut values = Vec::new();
    for document in documents {
        match JsonReader::parse(document) {
            Ok(value) => values.push(value),
            Err(why) => problems.add(
                run,
                format_args!("invalid JSON ({why}): {}", printable_bytes(document)),
            ),
        }
    }
    values
}

/// A SARIF log: valid JSON whose every string a viewer shows holds no character that acts or
/// hides, and whose artifact URIs are percent-encoded relative references.
fn check_sarif(problems: &mut Problems, run: &Run, bytes: &[u8]) {
    for log in check_json(problems, run, bytes, false) {
        if log.get("version").is_none() {
            problems.add(run, "a SARIF log without a version");
        }
        let mut strings = Vec::new();
        log.strings("", &mut strings);
        for (key, text) in strings {
            if key == "uri" {
                let valid = text.bytes().enumerate().all(|(i, b)| {
                    b.is_ascii_alphanumeric()
                        || b"-._~/".contains(&b)
                        || (b == b'%'
                            && text
                                .as_bytes()
                                .get(i + 1..i + 3)
                                .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)))
                        || (i >= 1 && text.as_bytes()[i - 1] == b'%')
                        || (i >= 2 && text.as_bytes()[i - 2] == b'%')
                });
                if !valid {
                    problems.add(
                        run,
                        format_args!("a SARIF uri is not percent-encoded: {}", printable(text)),
                    );
                }
            }
            if let Some(c) = text.chars().find(|&c| acts_or_hides(c) && c != '\n') {
                problems.add(
                    run,
                    format_args!(
                        "SARIF {key} carries U+{:04X}: {}",
                        u32::from(c),
                        printable(text)
                    ),
                );
            }
        }
    }
}

/// .NET's `Char.IsWhiteSpace`, which the Actions runner trims before it looks for a command.
fn runner_space(c: char) -> bool {
    matches!(
        u32::from(c),
        0x09..=0x0D | 0x20 | 0x85 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F
            | 0x205F | 0x3000
    )
}

/// Whether the Actions runner reads `line` as a workflow command: `::` after leading white
/// space, or the legacy `##[` anywhere.
fn reads_as_command(line: &str) -> bool {
    line.trim_start_matches(runner_space).starts_with("::") || line.contains("##[")
}

/// A value the runner percent-decodes: every `%` starts one of the `escapes`.
fn percent_ok(text: &str, escapes: &[&str]) -> bool {
    text.match_indices('%')
        .all(|(at, _)| escapes.iter().any(|escape| text[at..].starts_with(escape)))
}

fn percent_decode(text: &str) -> String {
    text.replace("%0D", "\r")
        .replace("%0A", "\n")
        .replace("%3A", ":")
        .replace("%2C", ",")
        .replace("%25", "%")
}

/// A Markdown code span, as `code_span` writes it: a run of backticks, the text, and the same run.
fn code_span_ok(span: &str) -> bool {
    let fence = span.chars().take_while(|&c| c == '`').count();
    if fence == 0 || span.len() < 2 * fence {
        return false;
    }
    let inner = &span[fence..];
    let Some(close) = inner.rfind(&"`".repeat(fence)) else {
        return false;
    };
    let body = &inner[..close];
    let mut run = 0;
    for c in body.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        if run >= fence {
            return false;
        }
    }
    true
}

/// GitHub workflow commands and the Markdown summary: each command keeps its syntax, and its
/// decoded values hold nothing that acts or hides; every other line is not a command.
fn check_github(problems: &mut Problems, run: &Run, bytes: &[u8]) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        problems.add(
            run,
            format_args!("annotations are not UTF-8: {}", printable_bytes(bytes)),
        );
        return;
    };
    for line in text.split('\n') {
        if line.contains('\r') {
            problems.add(
                run,
                format_args!("a raw CR splits an annotation: {}", printable(line)),
            );
        }
        let Some(command) = line.strip_prefix("::") else {
            if reads_as_command(line) {
                problems.add(
                    run,
                    format_args!("a summary line reads as a command: {}", printable(line)),
                );
            }
            check_human_line(problems, run, "summary", line, Reader::Raw);
            if let Some(rest) = line.strip_prefix("- ")
                && let Some((_, span)) = rest.split_once(": ")
            {
                let span = span.split(" (").next().unwrap_or(span);
                if !code_span_ok(span) {
                    problems.add(
                        run,
                        format_args!("a summary name leaves its code span: {}", printable(line)),
                    );
                }
            }
            continue;
        };
        let Some((info, data)) = command.split_once("::") else {
            problems.add(
                run,
                format_args!("a command without its data: {}", printable(line)),
            );
            continue;
        };
        let (name, properties) = info.split_once(' ').unwrap_or((info, ""));
        if !matches!(name, "error" | "warning" | "notice") {
            problems.add(run, format_args!("an unknown command: {}", printable(line)));
        }
        for property in properties.split(',').filter(|p| !p.is_empty()) {
            let Some((key, value)) = property.split_once('=') else {
                problems.add(
                    run,
                    format_args!("a property without a value: {}", printable(line)),
                );
                continue;
            };
            if !matches!(
                key,
                "file" | "line" | "col" | "endLine" | "endColumn" | "title"
            ) {
                problems.add(
                    run,
                    format_args!("a property {key:?} the name made: {}", printable(line)),
                );
            }
            if value.contains(':') || !percent_ok(value, &["%25", "%0D", "%0A", "%3A", "%2C"]) {
                problems.add(
                    run,
                    format_args!("a property value is not encoded: {}", printable(line)),
                );
            }
            let decoded = percent_decode(value);
            let allowed = |c: char| key == "file" && matches!(c, '\r' | '\n');
            if let Some(c) = decoded.chars().find(|&c| acts_or_hides(c) && !allowed(c)) {
                problems.add(
                    run,
                    format_args!(
                        "the {key} property carries U+{:04X}: {}",
                        u32::from(c),
                        printable(line)
                    ),
                );
            }
        }
        if !percent_ok(data, &["%25", "%0D", "%0A"]) {
            problems.add(
                run,
                format_args!("a message is not encoded: {}", printable(line)),
            );
        }
        let decoded = percent_decode(data);
        // No message is meant to break its line, so a decoded line break came from a name.
        if let Some(c) = decoded.chars().find(|&c| acts_or_hides(c) || c == '\n') {
            problems.add(
                run,
                format_args!(
                    "a message carries U+{:04X}: {}",
                    u32::from(c),
                    printable(line)
                ),
            );
        }
    }
}

/// Accepted text: only what all three presets accept, so no control but TAB and LF, no direction
/// embedding, override or isolate, no tag, no separator and no noncharacter.
fn check_accepted(problems: &mut Problems, run: &Run, bytes: &[u8]) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        problems.add(
            run,
            format_args!("--write wrote malformed text: {}", printable_bytes(bytes)),
        );
        return;
    };
    let refused = |c: char| {
        let u = u32::from(c);
        (c.is_control() && !matches!(c, '\t' | '\n'))
            || matches!(u, 0x202A..=0x202E | 0x2066..=0x2069 | 0x2028 | 0x2029)
            || matches!(u, 0xE0000..=0xE007F | 0xFDD0..=0xFDEF)
            || u & 0xFFFE == 0xFFFE
    };
    if let Some(c) = text.chars().find(|&c| refused(c)) {
        problems.add(
            run,
            format_args!(
                "--write wrote U+{:04X}, which no preset accepts: {}",
                u32::from(c),
                printable(text)
            ),
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------------------------

/// What an output stream holds, so it gets its format's rule.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Json,
    Jsonl,
    Github,
    Sarif,
    /// The accepted text of `--write`.
    Accepted,
}

/// One run of the inspector and how to check its outputs.
struct Run {
    args: Vec<OsString>,
    stdin: Option<Vec<u8>>,
    dir: PathBuf,
    stdout: Kind,
    /// Whether it asks for a help page, which is text whatever the format.
    help: bool,
    raw: bool,
    colour: bool,
    /// The `--policy` value of a `--write` run, to check its accepted text again.
    policy: Option<String>,
}

impl Run {
    fn new(dir: &Path, args: &[&OsStr]) -> Self {
        let args: Vec<OsString> = args.iter().map(|a| a.to_os_string()).collect();
        let has = |flag: &str| args.iter().any(|a| a == flag);
        let value = |flag: &str| {
            args.iter()
                .position(|a| a == flag)
                .and_then(|i| args.get(i + 1))
                .and_then(|v| v.to_str())
                .map(str::to_owned)
        };
        let help = args
            .iter()
            .any(|a| a == "--help" || a == "-h" || a == "help");
        let stdout = if has("--write") {
            Kind::Accepted
        } else if args.first().is_some_and(|a| a == "facts") {
            Kind::Json
        } else {
            match value("--format").as_deref() {
                Some("json") => Kind::Json,
                Some("jsonl") => Kind::Jsonl,
                Some("github") => Kind::Github,
                Some("sarif") => Kind::Sarif,
                _ => Kind::Text,
            }
        };
        Self {
            help,
            raw: has("--raw-unicode"),
            colour: value("--color").as_deref() == Some("always"),
            policy: has("--write").then(|| value("--policy")).flatten(),
            args,
            stdin: None,
            dir: dir.to_path_buf(),
            stdout,
        }
    }

    fn with_stdin(mut self, bytes: Vec<u8>) -> Self {
        self.stdin = Some(bytes);
        self
    }

    fn describe(&self) -> String {
        let words: Vec<String> = self
            .args
            .iter()
            .map(|a| printable_bytes(a.as_bytes()))
            .collect();
        let mut line = format!("text-inspect {}", words.join(" "));
        if let Some(stdin) = &self.stdin {
            let _ = write!(line, " < [{}]", printable_bytes(stdin));
        }
        line
    }

    fn output(&self) -> Output {
        let mut child = command()
            .args(&self.args)
            .current_dir(&self.dir)
            .env_remove("NO_COLOR")
            .stdin(if self.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start text-inspect");
        if let Some(bytes) = &self.stdin {
            let mut pipe = child.stdin.take().unwrap();
            let _ = pipe.write_all(bytes);
        }
        child.wait_with_output().unwrap()
    }

    /// Run it and check every output by its format's rule; return the output.
    fn check(&self, problems: &mut Problems) -> Output {
        let output = self.output();
        let code = output.status.code();
        *problems.exits.entry(code).or_default() += 1;
        if code.is_none_or(|code| code > 4) {
            problems.add(
                self,
                format_args!(
                    "exit {code:?}: {}",
                    printable_bytes(&output.stderr[..output.stderr.len().min(2000)])
                ),
            );
        }
        let reader = if self.raw {
            Reader::Raw
        } else {
            Reader::Terminal
        };
        let kind = if self.help && code == Some(0) {
            Kind::Text
        } else {
            self.stdout
        };
        match kind {
            Kind::Text => check_human(problems, self, "stdout", &output.stdout, reader),
            Kind::Json => {
                check_json(problems, self, &output.stdout, false);
            }
            Kind::Jsonl => {
                check_json(problems, self, &output.stdout, true);
            }
            Kind::Github => check_github(problems, self, &output.stdout),
            Kind::Sarif => check_sarif(problems, self, &output.stdout),
            Kind::Accepted => {
                if code == Some(0) {
                    check_accepted(problems, self, &output.stdout);
                    self.check_again(problems, &output.stdout);
                } else if !output.stdout.is_empty() {
                    problems.add(self, "a refused --write wrote to standard output");
                }
            }
        }
        // Standard error is a person's, whatever the format.
        check_human(problems, self, "stderr", &output.stderr, reader);
        output
    }

    /// The accepted text of `--write` is what the policy accepts: checked again, it passes
    /// unchanged.
    fn check_again(&self, problems: &mut Problems, accepted: &[u8]) {
        let Some(policy) = &self.policy else {
            return;
        };
        let again = Run::new(
            &self.dir,
            &[
                OsStr::new("--policy"),
                OsStr::new(policy),
                OsStr::new("--format"),
                OsStr::new("json"),
                OsStr::new("-"),
            ],
        )
        .with_stdin(accepted.to_vec())
        .output();
        let report = String::from_utf8_lossy(&again.stdout);
        if again.status.code() != Some(0) || !report.contains("\"repair_count\":0") {
            problems.add(
                self,
                format_args!(
                    "the accepted text does not pass {policy} unchanged: {}",
                    printable(&report)
                ),
            );
        }
    }
}

/// `text` as a JSON string, every character outside printable ASCII as an escape.
fn json_text(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            _ => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
    out
}

fn os(bytes: &[u8]) -> &OsStr {
    OsStr::from_bytes(bytes)
}

/// A fresh directory under the target directory, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str, seed: u64) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "output-safety-{label}-{}-{seed}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &[u8], bytes: &[u8]) -> OsString {
        std::fs::write(self.0.join(os(name)), bytes).unwrap();
        os(name).to_os_string()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cases() -> (u64, usize) {
    let seed = std::env::var("TEXT_INSPECT_SAFETY_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0x5AFE_0001);
    let cases = std::env::var("TEXT_INSPECT_SAFETY_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8);
    (seed, cases)
}

const FORMATS: &[&[&str]] = &[
    &[],
    &["--detail"],
    &["--detail", "--full-source"],
    &["--detail", "--raw-unicode", "--full-source"],
    &["--color", "always", "--detail"],
    &["--format", "json", "--detail", "--full-source"],
    &["--format", "jsonl", "--detail"],
    &["--format", "github"],
    &["--format", "github", "--detail"],
    &["--format", "sarif", "--detail"],
];

/// The operations on one or more inputs, each run in every format.
const BATCH_OPERATIONS: &[&[&str]] = &[
    &["inspect"],
    &["inspect", "--final-newline=one"],
    &["measure"],
    &["--policy", "prose@1"],
    &["--policy", "source@1", "--final-newline"],
    &["--policy", "label@1"],
    &["--policy", "prose@1", "--require-unchanged"],
    &[
        "clean",
        "--policy",
        "prose@1",
        "--remove",
        "controls-except-line-endings",
        "--remove",
        "direction-controls",
        "--remove",
        "invalid-tags",
        "--remove",
        "unexpected-invisibles",
    ],
    &["clean", "--policy", "prose@1"],
    &["target", "terminal-output"],
    &["target", "terminal-paste"],
];

fn run_all(problems: &mut Problems, dir: &Path, prefix: &[&OsStr], inputs: &[&OsStr]) {
    for operation in BATCH_OPERATIONS {
        for format in FORMATS {
            let mut args: Vec<&OsStr> = prefix.to_vec();
            args.extend(operation.iter().map(OsStr::new));
            args.extend(format.iter().map(OsStr::new));
            args.push(OsStr::new("--"));
            args.extend(inputs);
            Run::new(dir, &args).check(problems);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

/// The leaks the generators found, as fixed cases: a file name or a line of a file that reads
/// as a workflow command in a CI log, legacy `##[` anywhere in a line or `::` at its start, in
/// every format and on standard error, and a `%` the runner decodes in the notice of
/// `--changed-lines`.
#[test]
fn found_leaks_stay_fixed() {
    let mut problems = Problems::default();
    let scratch = Scratch::new("found", 0);
    let dir = scratch.0.as_path();
    let bidi = "x \u{202E}y\n";
    let hash = scratch.write(b"##[error]x.txt", bidi.as_bytes());
    let colon = scratch.write(b"::error::x.txt", bidi.as_bytes());
    let lines = scratch.write(
        b"lines.txt",
        "::warning::x \u{202E}\na ##[error]x \u{202E}\n".as_bytes(),
    );
    scratch.write(b"a%0A.txt", "ok\n\u{202E}\n".as_bytes());
    scratch.write(
        b"change.diff",
        b"+++ b/a%0A.txt\n@@ -0,0 +1 @@\n+ok\n+++ b/##[error]x.txt\n@@ -0,0 +1 @@\n+x\n",
    );
    for format in FORMATS {
        for inputs in [
            &[hash.as_os_str(), lines.as_os_str()][..],
            &[colon.as_os_str()],
            &[
                OsStr::new("##[error]missing"),
                OsStr::new("::error::missing"),
            ],
            &[OsStr::new("##[error]missing")],
        ] {
            for operation in [&["inspect"][..], &["--policy", "source@1"]] {
                let mut args: Vec<&OsStr> = operation.iter().map(OsStr::new).collect();
                args.extend(format.iter().map(OsStr::new));
                args.push(OsStr::new("--"));
                args.extend(inputs);
                Run::new(dir, &args).check(&mut problems);
            }
        }
        let mut args: Vec<&OsStr> = ["--policy", "source@1", "--changed-lines", "change.diff"]
            .iter()
            .map(OsStr::new)
            .collect();
        args.extend(format.iter().map(OsStr::new));
        Run::new(dir, &args).check(&mut problems);
    }
    Run::new(dir, &[OsStr::new("--help")]).check(&mut problems);
    problems.finish(3);
}

/// Hostile contents under hostile names, one input at a time, through every operation and
/// format, the single-input operations, writing and UTF-16.
#[test]
fn hostile_contents_and_names_never_reach_a_reader_raw() {
    let (seed, cases) = cases();
    let mut problems = Problems::default();
    let mut rng = Rng(seed);
    let scratch = Scratch::new("single", seed);
    let dir = scratch.0.as_path();
    let pinned = command()
        .args(["--print-policy-string", "--policy", "prose@1"])
        .output()
        .unwrap()
        .stdout;
    for case in 0..cases {
        let name = file_name(&mut rng);
        let file = scratch.write(&name, &content(&mut rng));
        let other = scratch.write(&[b"other-", &name[..]].concat(), &content(&mut rng));
        let f = file.as_os_str();
        run_all(&mut problems, dir, &[], &[f]);
        let single: &[&[&str]] = &[
            &["anatomy"],
            &["anatomy", "--detail"],
            &["anatomy", "--format", "json"],
            &["explain", "--policy", "prose@1"],
            &["explain", "--policy", "source@1", "--format", "json"],
            &["facts"],
        ];
        for args in single {
            let mut all: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
            all.extend([OsStr::new("--"), f]);
            Run::new(dir, &all).check(&mut problems);
        }
        // Samples whose IDs and strata hold the hostile text, which a summary names.
        let mut samples = String::new();
        for _ in 0..3 {
            let id = String::from_utf8_lossy(&content(&mut rng)).into_owned();
            let text = String::from_utf8_lossy(&content(&mut rng)).into_owned();
            let _ = writeln!(
                samples,
                "{{\"id\":{},\"text\":{},\"lang\":{}}}",
                json_text(&id),
                json_text(&text),
                json_text(&id)
            );
        }
        let samples_file = scratch.write(&[b"samples-", &name[..]].concat(), samples.as_bytes());
        let results = [b"results-", &name[..]].concat();
        let _ = std::fs::remove_file(dir.join(os(&results)));
        Run::new(
            dir,
            &[
                OsStr::new("facts"),
                OsStr::new("--samples"),
                samples_file.as_os_str(),
                OsStr::new("--by"),
                OsStr::new("lang"),
                OsStr::new("--results"),
                os(&results),
            ],
        )
        .check(&mut problems);
        let written = std::fs::read(dir.join(os(&results))).unwrap_or_default();
        check_json(
            &mut problems,
            &Run::new(dir, &[OsStr::new("facts")]),
            &written,
            true,
        );
        for format in FORMATS {
            let mut all: Vec<&OsStr> = vec![OsStr::new("compare")];
            all.extend(format.iter().map(OsStr::new));
            all.extend([OsStr::new("--"), f, other.as_os_str()]);
            Run::new(dir, &all).check(&mut problems);
        }
        // The accepted text, and the names `-o` writes to and refuses.
        for policy in ["prose@1", "source@1", "label@1"] {
            let run = |problems: &mut Problems, args: &[&OsStr]| {
                let mut all: Vec<&OsStr> = vec![OsStr::new("--policy"), OsStr::new(policy)];
                all.extend(args);
                Run::new(dir, &all).check(problems)
            };
            run(&mut problems, &[OsStr::new("--write"), OsStr::new("--"), f]);
            let words = ["clean", "--policy", policy, "--remove", "controls"];
            let mut clean: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
            clean.extend([OsStr::new("--write"), OsStr::new("--"), f]);
            Run::new(dir, &clean).check(&mut problems);
            let target = [b"out-", &name[..], format!("-{case}-{policy}").as_bytes()].concat();
            for format in ["text", "json", "github", "sarif"] {
                let _ = std::fs::remove_file(dir.join(os(&target)));
                run(
                    &mut problems,
                    &[
                        OsStr::new("--format"),
                        OsStr::new(format),
                        OsStr::new("-o"),
                        os(&target),
                        OsStr::new("--"),
                        f,
                    ],
                );
            }
            // Onto the existing file, which `-o` refuses, naming it.
            run(
                &mut problems,
                &[OsStr::new("-o"), other.as_os_str(), OsStr::new("--"), f],
            );
            let copy = [b"copy-", &name[..]].concat();
            std::fs::copy(dir.join(f), dir.join(os(&copy))).unwrap();
            run(
                &mut problems,
                &[OsStr::new("--in-place"), OsStr::new("--"), os(&copy)],
            );
        }
        // A policy file under a hostile name, which names the policy in every report.
        let policy = scratch.write(&[b"policy-", &name[..]].concat(), &pinned);
        for format in FORMATS {
            let mut args: Vec<&OsStr> = vec![OsStr::new("--policy"), policy.as_os_str()];
            args.extend(format.iter().map(OsStr::new));
            args.extend([OsStr::new("--"), f, other.as_os_str()]);
            Run::new(dir, &args).check(&mut problems);
        }
        // Standard input under a hostile name.
        for format in FORMATS {
            let mut args: Vec<&OsStr> = vec![
                OsStr::new("--policy"),
                OsStr::new("prose@1"),
                OsStr::new("--stdin-filename"),
                f,
            ];
            args.extend(format.iter().map(OsStr::new));
            args.push(OsStr::new("-"));
            Run::new(dir, &args)
                .with_stdin(content(&mut rng))
                .check(&mut problems);
        }
        // UTF-16, with lone surrogates.
        let units = utf16_units(&mut rng);
        let le: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        let utf16 = scratch.write(&[b"utf16-", &name[..]].concat(), &le);
        let encoding = [OsStr::new("--encoding"), OsStr::new("utf16le")];
        run_all(&mut problems, dir, &encoding, &[utf16.as_os_str()]);
        for args in [&["anatomy"][..], &["explain", "--policy", "prose@1"]] {
            for format in [&[][..], &["--format", "json"]] {
                let mut all: Vec<&OsStr> = encoding.to_vec();
                all.extend(args.iter().chain(format).map(OsStr::new));
                all.extend([OsStr::new("--"), utf16.as_os_str()]);
                Run::new(dir, &all).check(&mut problems);
            }
        }
        let mut write: Vec<&OsStr> = encoding.to_vec();
        write.extend(["--policy", "prose@1", "--write", "--"].map(OsStr::new));
        write.push(utf16.as_os_str());
        let output = Run::new(dir, &write).output();
        if output.status.code() == Some(0) {
            let units: Vec<u16> = output
                .stdout
                .chunks(2)
                .map(|pair| u16::from_le_bytes([pair[0], *pair.get(1).unwrap_or(&0)]))
                .collect();
            match String::from_utf16(&units) {
                Ok(text) => check_accepted(
                    &mut problems,
                    &Run::new(dir, &write),
                    text.trim_start_matches('\u{FEFF}').as_bytes(),
                ),
                Err(_) => problems.add(
                    &Run::new(dir, &write),
                    "--write wrote a lone surrogate in UTF-16",
                ),
            }
        }
    }
    problems.finish(2);
}

/// Several hostile names at once, given as arguments and in lists, with inputs that cannot be
/// read, are not files, are binary or are missing, with and without `--jobs`, and the files a
/// diff names: every batch summary, skipped line and error line.
#[test]
fn batches_name_hostile_files_safely() {
    let (seed, cases) = cases();
    let mut problems = Problems::default();
    let mut rng = Rng(seed ^ 0xBA7C);
    for case in 0..cases.div_ceil(6) {
        let scratch = Scratch::new("batch", seed + u64::try_from(case).unwrap());
        let dir = scratch.0.as_path();
        let mut names: Vec<Vec<u8>> = Vec::new();
        while names.len() < 6 {
            let name = file_name(&mut rng);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        // Text files, a binary file, a directory, a dangling link, an empty file, and a name
        // that does not exist.
        for name in &names[..3] {
            scratch.write(name, &content(&mut rng));
        }
        scratch.write(&names[3], &[b"bin\0", &content(&mut rng)[..]].concat());
        std::fs::create_dir(dir.join(os(&names[4]))).unwrap();
        let link = [b"link-", &names[4][..]].concat();
        std::os::unix::fs::symlink(os(b"nowhere"), dir.join(os(&link))).unwrap();
        let empty = [b"empty-", &names[0][..]].concat();
        scratch.write(&empty, b"");
        let mut inputs: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
        inputs.extend([&link[..], &empty[..]]);
        let list_null: Vec<u8> = inputs.iter().flat_map(|n| [*n, b"\0"].concat()).collect();
        scratch.write(b"list.nul", &list_null);
        let list_lines: Vec<u8> = inputs
            .iter()
            .filter(|n| !n.contains(&b'\n') && !n.ends_with(b"\r"))
            .flat_map(|n| [*n, b"\n"].concat())
            .collect();
        scratch.write(b"list.txt", &list_lines);
        let given: Vec<&OsStr> = inputs.iter().map(|n| os(n)).collect();
        let readable: Vec<&OsStr> = [&names[0], &names[1], &names[2], &empty]
            .iter()
            .map(|n| os(n))
            .collect();
        for prefix in [&[][..], &["--jobs", "3"]] {
            let prefix: Vec<&OsStr> = prefix.iter().map(OsStr::new).collect();
            run_all(&mut problems, dir, &prefix, &readable);
        }
        run_all(&mut problems, dir, &[OsStr::new("--skip-binary")], &given);
        for list in [
            &["--files-from", "list.nul", "--null"][..],
            &["--files-from", "list.txt", "--skip-binary", "--jobs", "2"],
        ] {
            let list: Vec<&OsStr> = list.iter().map(OsStr::new).collect();
            run_all(&mut problems, dir, &list, &[]);
        }
        // A diff that names the files as git quotes them, with a binary file and a submodule.
        let mut diff = Vec::new();
        for name in &names[..3] {
            let quoted = git_quote(&[b"b/", &name[..]].concat());
            // The diff adds the first line, so the places on the others are left out and counted,
            // with the command that checks those files whole.
            let lines = std::fs::read(dir.join(os(name))).unwrap();
            let first = lines.split(|&b| b == b'\n').next().unwrap_or_default();
            let _ = writeln!(
                diff,
                "diff --git {} {}",
                git_quote(&[b"a/", &name[..]].concat()),
                quoted
            );
            diff.extend_from_slice(b"--- /dev/null\n+++ ");
            diff.extend_from_slice(quoted.as_bytes());
            let _ = writeln!(diff, "\n@@ -0,0 +1 @@");
            diff.push(b'+');
            diff.extend_from_slice(first);
            diff.push(b'\n');
        }
        let binary = git_quote(&[b"b/", &names[3][..]].concat());
        let _ = writeln!(
            diff,
            "diff --git {} {binary}\nBinary files /dev/null and {binary} differ",
            git_quote(&[b"a/", &names[3][..]].concat())
        );
        let module = git_quote(&[b"b/", &names[4][..]].concat());
        let _ = writeln!(
            diff,
            "diff --git {} {module}\nnew file mode 160000\nindex 0000000..1234567\n--- /dev/null\n\
             +++ {module}\n@@ -0,0 +1 @@\n+Subproject commit 1234567",
            git_quote(&[b"a/", &names[4][..]].concat())
        );
        scratch.write(b"change.diff", &diff);
        for format in FORMATS {
            for policy in ["source@1", "prose@1"] {
                let words = ["--policy", policy, "--changed-lines", "change.diff"];
                let mut args: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
                args.extend(format.iter().map(OsStr::new));
                Run::new(dir, &args).check(&mut problems);
            }
        }
    }
    problems.finish(3);
}

/// A path as git writes it in a diff header: in double quotes with octal escapes when it holds a
/// control character, a quote, a backslash or a byte above 0x7F.
fn git_quote(path: &[u8]) -> String {
    if path
        .iter()
        .all(|&b| (0x20..0x7F).contains(&b) && b != b'"' && b != b'\\')
    {
        return String::from_utf8(path.to_vec()).unwrap();
    }
    let mut out = String::from("\"");
    for &b in path {
        match b {
            b'"' | b'\\' => {
                out.push('\\');
                out.push(char::from(b));
            }
            0x20..=0x7E => out.push(char::from(b)),
            _ => {
                let _ = write!(out, "\\{b:03o}");
            }
        }
    }
    out.push('"');
    out
}

/// Errors about hostile option values, files and lists: every message on standard error, and
/// every error document, names them escaped.
#[test]
fn errors_name_hostile_values_safely() {
    let (seed, cases) = cases();
    let mut problems = Problems::default();
    let mut rng = Rng(seed ^ 0xE440);
    let scratch = Scratch::new("errors", seed);
    let dir = scratch.0.as_path();
    for _ in 0..cases {
        let name = file_name(&mut rng);
        let hostile = content(&mut rng);
        let missing = [b"missing-", &name[..]].concat();
        let policy_file = scratch.write(&[b"policy-", &name[..]].concat(), &hostile);
        let text = scratch.write(&[b"text-", &name[..]].concat(), b"plain\n");
        let diff = scratch.write(
            &[b"diff-", &name[..]].concat(),
            &[b"+++ b/x\n@@ -0,0 +1 @@\n", &hostile[..]].concat(),
        );
        let value = os(&hostile[..hostile.len().min(200)]);
        let value = if value.as_bytes().contains(&0) {
            os(&name)
        } else {
            value
        };
        let unknown = [b"--", &name[..]].concat();
        let cases: Vec<Vec<&OsStr>> = vec![
            vec![os(&missing)],
            vec![OsStr::new("--policy"), os(&missing), text.as_os_str()],
            vec![
                OsStr::new("--policy"),
                policy_file.as_os_str(),
                text.as_os_str(),
            ],
            vec![OsStr::new("--policy-string"), value, text.as_os_str()],
            vec![OsStr::new("--files-from"), os(&missing)],
            vec![
                OsStr::new("--policy"),
                OsStr::new("source@1"),
                OsStr::new("--changed-lines"),
                os(&missing),
            ],
            vec![
                OsStr::new("--policy"),
                OsStr::new("source@1"),
                OsStr::new("--changed-lines"),
                diff.as_os_str(),
            ],
            vec![OsStr::new("--edition"), value, text.as_os_str()],
            vec![os(&unknown), text.as_os_str()],
            vec![
                OsStr::new("--policy"),
                OsStr::new("prose@1"),
                OsStr::new("--limit"),
                value,
                text.as_os_str(),
            ],
            vec![
                OsStr::new("--policy"),
                OsStr::new("prose@1"),
                OsStr::new("--allow"),
                value,
                text.as_os_str(),
            ],
            vec![
                OsStr::new("--policy"),
                OsStr::new("prose@1"),
                OsStr::new("--reject"),
                value,
                text.as_os_str(),
            ],
            vec![
                OsStr::new("clean"),
                OsStr::new("--policy"),
                OsStr::new("prose@1"),
                OsStr::new("--remove"),
                value,
                text.as_os_str(),
            ],
            vec![
                OsStr::new("anatomy"),
                OsStr::new("--range"),
                value,
                text.as_os_str(),
            ],
            vec![OsStr::new("--findings"), value, text.as_os_str()],
            vec![OsStr::new("--jobs"), value, text.as_os_str()],
            vec![OsStr::new("--encoding"), value, text.as_os_str()],
            vec![OsStr::new("--color"), value, text.as_os_str()],
            vec![OsStr::new("--final-newline"), value],
            vec![OsStr::new("help"), value],
            vec![OsStr::new("target"), value, text.as_os_str()],
            vec![OsStr::new("facts"), os(&missing)],
            vec![OsStr::new("facts"), OsStr::new("--edition"), value],
            vec![OsStr::new("facts"), OsStr::new("--samples"), os(&missing)],
            vec![OsStr::new("compare"), text.as_os_str(), os(&missing)],
        ];
        for args in &cases {
            for format in [
                &[][..],
                &["--format", "json"],
                &["--format", "github"],
                &["--format", "sarif"],
            ] {
                let mut all: Vec<&OsStr> = format.iter().map(OsStr::new).collect();
                all.extend(args);
                Run::new(dir, &all).check(&mut problems);
            }
        }
        // An unknown format is reported in plain text, since no format is known.
        Run::new(dir, &[OsStr::new("--format"), value, text.as_os_str()]).check(&mut problems);
    }
    // The help pages, which a CI log may show too.
    let pages = [
        "inspect", "measure", "anatomy", "policy", "clean", "explain", "compare", "target",
    ];
    Run::new(dir, &[OsStr::new("--help")]).check(&mut problems);
    Run::new(dir, &[OsStr::new("facts"), OsStr::new("--help")]).check(&mut problems);
    for page in pages {
        Run::new(dir, &[OsStr::new("help"), OsStr::new(page)]).check(&mut problems);
    }
    problems.finish(0);
}
