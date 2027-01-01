//! `text-inspect strings`: the runs of text in any file, as GNU strings finds runs of printable
//! ASCII, but decoded as UTF-8 (and on request UTF-16), shown with every hazard escaped, named by
//! script, and judged under a policy on request. Text fields that a file format declares, such as
//! a PNG `iTXt` title or a zip member name, are read by their declared encoding and reported
//! with their source.
//!
//! The scan decodes with the engine's strict decoder, [`observe_verified_prefix`], and skips
//! printable ASCII with the SIMD span scanner, so it reads a binary at close to validation speed.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read, Write};
use std::ops::Range;

use bounded_unicode::ScalarClasses;
use bounded_unicode::anatomy::{DecodePrefixOutcome, RawSource, observe_verified_prefix};
use text_policy::{
    Admission, Edition, Input, Location, Policy, PresetId, Reason, Subject, Violation,
};

use crate::diagnostic::{display_name, shown_id};
use crate::records::{self, Style};
use crate::shown::{self, Shown};
use crate::{
    Base, PolicySelectors, Stdout, did_you_mean, io_words, not_a_policy_file, parse_count,
    path_policy, quote, select_edition, split_option_values,
};

pub(crate) const HELP: &str = "\
Usage: text-inspect strings [-n N] [-t d|o|x] [-e ENC[,ENC...]] [-f] [--detail] [--raw-unicode]
                            [--policy PRESET|FILE | --policy-string STRING] [--edition ID]
                            [--format text|jsonl] [--input-bytes N] [FILE...]

Print the runs of text in any file, as GNU strings does, but decoded as UTF-8, so Finnish,
Arabic and CJK text stays whole, and written so that nothing in it can act on a terminal.
With --policy source, check every run, such as the string literals of a program, and print
only what the policy refuses.

Each run is a line. A character that acts or hides (a control such as TAB, a direction
control, a zero width or other format character, a private-use character) is written as
\\u{202E}; so, unless --raw-unicode, are combining marks, emoji and right-to-left letters,
whose display terminals disagree on; a backslash is written \\\\.

A run is a stretch of the file that decodes, with no control character other than TAB, no
noncharacter and no unassigned code point. It is printed when it holds at least N characters
(-n, default 4), counting scalars, not bytes, and not counting combining marks or format
characters: e with U+0301 counts 1, a joiner counts 0, and a direction control cannot
lengthen a run enough to be shown. A run over 65,536 bytes is printed in pieces.

Text fields a file format declares are read by their declared encoding, whatever their
length, labelled with their source, as png:iTXt:Title: TEXT, and judged like any run:
  png   tEXt (Latin-1) and uncompressed iTXt (UTF-8) text and translated keywords
  zip   member names and comments, from the central directory and each local header, in
        UTF-8 when the entry's flag says so and CP437 otherwise; the Info-ZIP Unicode path;
        the archive comment, in UTF-8 when it decodes and CP437 otherwise (so jar, wheel
        and docx files too)
  font  the name table of a TrueType, OpenType or collection file, in UTF-16BE
Not read, and named on standard error where a file has them: compressed text (PNG zTXt and
compressed iTXt, zip member contents, PDF streams, WOFF fonts, gzip files such as npm
tarballs), zip64 directories and Mac Roman font names. To read a member, extract it:
unzip -p app.jar META-INF/MANIFEST.MF | text-inspect strings -

  -n N            the minimum run length in characters, as counted above (default 4)
  -t d|o|x        write each run's byte offset first, in decimal, octal or hex
  -e ENC[,ENC...] utf8 (the default), utf16le, utf16be. Any two bytes of data decode as
                  some UTF-16 character, so a UTF-16 run holds letters of one script, not
                  a CJK one, with ASCII and Latin-1 punctuation, digits and spaces; ends at
                  U+0000 unless it is Latin; and is not printed where a UTF-8 run stands or
                  where it reads ASCII in the other byte order
  -f              write the file name before each run
  --detail        write each run as OFFSET ENCODING SCRIPTS: TEXT, such as
                  4096 utf-8 Hira+Hani: TEXT; a field's source comes before its encoding
  --raw-unicode   show combining marks, emoji and right-to-left letters as they are
  --format jsonl  one JSON object per run, then one per file

With --policy PRESET or FILE, or --policy-string STRING, each run is checked as a field the
policy guards, and after a headline per file, only refused runs are printed, each finding as
PATH:OFFSET: error[RULE]: U+202E RIGHT-TO-LEFT OVERRIDE at its byte offset in the file, then
the text around it. A policy file's path lines choose the policy for each FILE, as in a
policy check. Each run is checked on its own: a rule that reads the characters around a
match sees only its run.

Inputs: each FILE, or - or no FILE for standard input, read whole up to --input-bytes
(default 1073741824). Exit status: 0 complete (with a policy, every run accepted), 1 a run
refused, 2 a usage or I/O error, 3 an input over --input-bytes, not read, or a run that
could not be checked, 4 an edition this build does not install. Several inputs exit with
the first status present in the order 2, 4, 3, 1, 0.

Examples:
  text-inspect strings -t x app.wasm
  text-inspect strings --policy source target/release/app
  text-inspect strings --detail font.ttf
  text-inspect strings --format jsonl -e utf8,utf16le setup.exe
";

/// The default minimum run length, as GNU strings.
const DEFAULT_MIN: usize = 4;
/// The default input cap.
const DEFAULT_INPUT_BYTES: u64 = 1 << 30;
/// The longest run printed as one; a longer run is printed in pieces of about this size.
const RUN_BYTES: usize = 65_536;
/// Output is written once this much is buffered.
const FLUSH_BYTES: usize = 65_536;
/// The bytes of a refused run shown on each side of its first finding.
const EXCERPT_BYTES: usize = 48;
/// The findings kept for each refused run.
const FINDINGS_PER_RUN: usize = 16;

/// How a run's bytes decode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Decoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Latin1,
    Cp437,
}

impl Decoding {
    const fn id(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16Le => "utf-16le",
            Self::Utf16Be => "utf-16be",
            Self::Latin1 => "latin-1",
            Self::Cp437 => "cp437",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Radix {
    Decimal,
    Octal,
    Hex,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Text,
    Jsonl,
}

struct Args {
    min: usize,
    radix: Option<Radix>,
    utf8: bool,
    utf16le: bool,
    utf16be: bool,
    file_names: bool,
    detail: bool,
    shown: Shown,
    base: Option<Base>,
    edition: Option<OsString>,
    format: Format,
    input_bytes: u64,
    paths: Vec<OsString>,
}

fn usage(message: impl Into<String>) -> (u8, String) {
    (2, message.into())
}

const VALUED: &[&str] = &[
    "--policy",
    "--policy-string",
    "--edition",
    "--format",
    "--input-bytes",
];

const FLAGS: &[&str] = &["--detail", "--raw-unicode", "--help"];

fn parse(args: impl Iterator<Item = OsString>) -> Result<Option<Args>, (u8, String)> {
    let args = split_option_values(args, |name| VALUED.contains(&name));
    let mut args = args.into_iter();
    let mut parsed = Args {
        min: DEFAULT_MIN,
        radix: None,
        utf8: false,
        utf16le: false,
        utf16be: false,
        file_names: false,
        detail: false,
        shown: Shown::TERMINAL,
        base: None,
        edition: None,
        format: Format::Text,
        input_bytes: DEFAULT_INPUT_BYTES,
        paths: Vec::new(),
    };
    let mut options = true;
    let mut encodings = false;
    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str().filter(|_| options) else {
            parsed.paths.push(arg);
            continue;
        };
        // `-n4`, `-tx` and `-eutf8`, as GNU strings takes them.
        let (name, attached) = match flag.as_bytes() {
            [b'-', b'n' | b't' | b'e', _, ..] => (flag.get(..2).unwrap_or(flag), flag.get(2..)),
            _ => (flag, None),
        };
        let mut value = |option: &str| -> Result<OsString, (u8, String)> {
            match attached {
                Some(value) => Ok(value.into()),
                None => args
                    .next()
                    .ok_or_else(|| usage(format!("{option} requires a value"))),
            }
        };
        match name {
            "--" => options = false,
            "-" => parsed.paths.push(arg),
            "-h" | "--help" => return Ok(None),
            "-n" => {
                let raw = value("-n")?;
                let count = parse_count("-n", &raw).map_err(usage)?;
                if count == 0 {
                    return Err(usage(
                        "-n takes 1 or more: a run of 0 characters is no text",
                    ));
                }
                parsed.min = usize::try_from(count).unwrap_or(usize::MAX);
            }
            "-t" => {
                parsed.radix = Some(match value("-t")?.to_str() {
                    Some("d") => Radix::Decimal,
                    Some("o") => Radix::Octal,
                    Some("x") => Radix::Hex,
                    _ => return Err(usage("-t takes d, o or x: decimal, octal or hex offsets")),
                });
            }
            "-e" => {
                let raw = value("-e")?;
                encodings = true;
                for id in raw.to_string_lossy().split(',') {
                    match id {
                        "utf8" => parsed.utf8 = true,
                        "utf16le" => parsed.utf16le = true,
                        "utf16be" => parsed.utf16be = true,
                        _ => {
                            let gnu = matches!(id, "s" | "S" | "b" | "l" | "B" | "L");
                            return Err(usage(format!(
                                "-e takes utf8, utf16le or utf16be, or several separated by \
                                 commas, not {}{}",
                                quote(OsStr::new(id)),
                                if gnu {
                                    "; GNU's letters name byte widths, and every run here is \
                                     decoded: utf8 covers s and S, utf16le l and utf16be b; \
                                     32-bit text (L, B) is not read"
                                        .to_owned()
                                } else {
                                    did_you_mean(id, ["utf8", "utf16le", "utf16be"])
                                }
                            )));
                        }
                    }
                }
            }
            "-f" => parsed.file_names = true,
            "--detail" => parsed.detail = true,
            "--raw-unicode" => parsed.shown = Shown::BROWSER,
            "--policy" | "--policy-string" => {
                if parsed.base.is_some() {
                    return Err(usage("give one of --policy and --policy-string, once"));
                }
                let raw = value(name)?;
                parsed.base = Some(if name == "--policy-string" {
                    Base::String(raw)
                } else if let Some(preset) = raw.to_str().and_then(PresetId::resolve) {
                    Base::Preset(preset)
                } else {
                    if let Some(why) = raw
                        .to_str()
                        .filter(|_| !std::path::Path::new(&raw).exists())
                        .and_then(not_a_policy_file)
                    {
                        return Err(usage(format!(
                            "invalid value {} for \"--policy\": {why}",
                            quote(&raw)
                        )));
                    }
                    Base::File(raw)
                });
            }
            "--edition" => parsed.edition = Some(value(name)?),
            "--format" => {
                parsed.format = match value(name)?.to_str() {
                    Some("text") => Format::Text,
                    Some("jsonl") => Format::Jsonl,
                    Some("json") => {
                        return Err(usage(
                            "strings writes a record per run as it finds it: use --format jsonl",
                        ));
                    }
                    _ => return Err(usage("--format takes text or jsonl")),
                };
            }
            "--input-bytes" => {
                let raw = value(name)?;
                parsed.input_bytes = parse_count(name, &raw).map_err(usage)?;
            }
            "-a" | "--all" | "-d" | "--data" => {
                return Err(usage(format!(
                    "{name} is not needed: strings always reads the whole file"
                )));
            }
            other if other.starts_with('-') => {
                let known = VALUED.iter().chain(FLAGS).copied();
                return Err(usage(format!(
                    "unknown option {}{} (text-inspect strings --help)",
                    quote(&arg),
                    did_you_mean(other, known)
                )));
            }
            _ => parsed.paths.push(arg),
        }
    }
    if !encodings {
        parsed.utf8 = true;
    }
    if parsed.paths.is_empty() {
        parsed.paths.push("-".into());
    }
    if parsed.paths.iter().filter(|path| *path == "-").count() > 1 {
        return Err(usage("standard input can be read once"));
    }
    if matches!(&parsed.base, Some(Base::File(path)) if path == "-")
        && parsed.paths.iter().any(|path| path == "-")
    {
        return Err(usage(
            "standard input can be read once: as an input or as the policy file",
        ));
    }
    Ok(Some(parsed))
}

// ---------------------------------------------------------------------------------------------
// Runs

/// A stretch of the file to report: a run the scan found, or a field a format declares.
struct Item {
    span: Range<usize>,
    decoding: Decoding,
    /// A field's source, such as `png:iTXt:Title`.
    source: Option<String>,
}

/// What a scalar is to a run: outside it, or inside and counted or not.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Outside,
    Counted,
    Uncounted,
}

fn part(data: bounded_unicode::Edition, c: char) -> Part {
    if c.is_ascii() {
        return if (' '..='~').contains(&c) || c == '\t' {
            Part::Counted
        } else {
            Part::Outside
        };
    }
    let classes = data.scalar_classes(c);
    if classes.contains(ScalarClasses::CC)
        || classes.contains(ScalarClasses::CN)
        || classes.contains(ScalarClasses::NONCHARACTER)
    {
        Part::Outside
    } else if classes.contains(ScalarClasses::CF) || data.is_mark(c) {
        Part::Uncounted
    } else {
        Part::Counted
    }
}

/// What each byte is to the scan: 0 printable ASCII or TAB, which a run holds; 1 another
/// ASCII byte, a control, which ends a run; 2 a byte above 0x7F, which only decoding can place.
#[allow(clippy::indexing_slicing)] // `b` counts up to 0x7F, below the table's 256 entries.
const BYTE_CLASS: [u8; 256] = {
    let mut table = [2; 256];
    let mut b = 0;
    while b < 0x80 {
        table[b] = if (b >= 0x20 && b < 0x7F) || b == 0x09 {
            0
        } else {
            1
        };
        b += 1;
    }
    table
};

/// Whether a run holds this ASCII byte: printable ASCII and TAB.
#[inline]
fn printable(b: u8) -> bool {
    BYTE_CLASS.get(usize::from(b)) == Some(&0)
}

/// A run found by the scan.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    start: usize,
    end: usize,
    decoding: Decoding,
    /// The characters counted toward the minimum.
    count: usize,
    /// The counted characters U+xx00 with xx not 00: ASCII read as UTF-16 in the other byte
    /// order or alignment.
    mirrored: usize,
    /// The letters, of the run's one writing system.
    letters: usize,
    /// The script of a UTF-16 run's letters, with the scripts of Chinese, Japanese and Korean
    /// as one.
    system: Option<&'static str>,
    /// Whether a UTF-16 run ends at U+0000, as a C string does.
    terminated: bool,
}

/// The scripts whose characters fill most of the UTF-16 code space, so that any two bytes of
/// data read as one of them as often as not: a UTF-16 run holds none.
const EAST_ASIAN: &[&str] = &["Hani", "Hira", "Kana", "Bopo", "Hang", "Yiii"];

/// What a UTF-16 run notes about a character.
#[derive(Clone, Copy, Default)]
struct Traits {
    mirrored: bool,
    letter: bool,
    system: Option<&'static str>,
}

/// The run being read and the runs found.
struct Scan {
    data: bounded_unicode::Edition,
    min: usize,
    decoding: Decoding,
    current: Option<Candidate>,
    found: Vec<Candidate>,
}

impl Scan {
    fn new(data: bounded_unicode::Edition, min: usize, decoding: Decoding) -> Self {
        Self {
            data,
            min,
            decoding,
            current: None,
            found: Vec::new(),
        }
    }

    /// End the current run, keeping it when it is long enough.
    fn end(&mut self) {
        match &self.current {
            Some(run) if run.count >= self.min => self.found.push(*run),
            Some(_) => {}
            // Most calls end no run: nothing to write.
            None => return,
        }
        self.current = None;
    }

    /// Add `count` characters at `start..end` to the current run.
    #[inline]
    fn extend(&mut self, start: usize, end: usize, part: Part, count: usize, traits: Traits) {
        if part == Part::Outside {
            self.end();
            return;
        }
        let counted = if part == Part::Counted { count } else { 0 };
        let mirrored = usize::from(traits.mirrored && part == Part::Counted);
        let letters = usize::from(traits.letter);
        match &mut self.current {
            Some(run) if end - run.start <= RUN_BYTES => {
                run.end = end;
                run.count += counted;
                run.mirrored += mirrored;
                run.letters += letters;
                run.system = run.system.or(traits.system);
            }
            _ => {
                self.end();
                self.current = Some(Candidate {
                    start,
                    end,
                    decoding: self.decoding,
                    count: counted,
                    mirrored,
                    letters,
                    system: traits.system,
                    terminated: false,
                });
            }
        }
    }

    fn scalar(&mut self, c: char, start: usize, end: usize) {
        let part = part(self.data, c);
        self.extend(start, end, part, 1, Traits::default());
    }

    /// A UTF-16 character. Any two bytes of data decode as some UTF-16 character, so a UTF-16
    /// run holds only what text in UTF-16 is made of: letters of one script other than those
    /// of Chinese, Japanese and Korean, which fill most of the code space, marks of that
    /// script, and ASCII, Latin-1 and general punctuation, digits and spaces.
    fn wide_scalar(&mut self, c: char, start: usize, end: usize) {
        let data = self.data;
        if c == '\0'
            && let Some(run) = &mut self.current
        {
            run.terminated = true;
        }
        let category = data.major_category(c);
        let script = if c.is_ascii() {
            c.is_ascii_alphabetic().then_some("Latn")
        } else {
            data.raw_script(c)
                .filter(|script| !script.is_common() && !script.is_inherited())
                .map(|script| script.code())
        };
        let current = self.current.as_ref().and_then(|run| run.system);
        let inside = !data.scalar_classes(c).contains(ScalarClasses::CO)
            && !('\u{FF00}'..='\u{FFEF}').contains(&c)
            && match category {
                bounded_unicode::MajorCategory::Letter => {
                    script.is_none_or(|script| !EAST_ASIAN.contains(&script))
                }
                bounded_unicode::MajorCategory::Mark => script.is_none() || script == current,
                _ => u32::from(c) <= 0xFF || ('\u{2000}'..='\u{206F}').contains(&c),
            };
        if !inside {
            self.end();
            return;
        }
        let letter = category == bounded_unicode::MajorCategory::Letter;
        let system = script.filter(|_| letter);
        if let (Some(system), Some(current)) = (system, current)
            && system != current
        {
            self.end();
        }
        let code = u32::from(c);
        let traits = Traits {
            mirrored: code & 0xFF == 0 && code > 0xFF && code <= 0xFFFF,
            letter,
            system,
        };
        self.extend(start, end, part(data, c), 1, traits);
    }

    /// Scan `bytes`, which stand at `base` in the file, as UTF-8.
    fn utf8(&mut self, bytes: &[u8], base: usize) {
        let mut pos = 0;
        while let Some(rest) = bytes.get(pos..).filter(|rest| !rest.is_empty()) {
            let first = rest.first().copied().unwrap_or(0);
            if printable(first) {
                // Most stretches of printable ASCII in a binary are short: a plain loop finds
                // their end, and the SIMD span scanner takes over in a long one.
                let head = rest.get(..32).unwrap_or(rest);
                let mut len = head
                    .iter()
                    .position(|&b| !printable(b))
                    .unwrap_or(head.len());
                if len == 32 {
                    len += text_policy::printable_ascii_prefix(
                        rest.get(32..).unwrap_or_default(),
                        false,
                    );
                }
                let end = pos + len;
                // A stretch too short for a run, with a control on each side, as most are in
                // machine code, is no run: nothing to note.
                if self.current.is_none()
                    && len < self.min
                    && bytes.get(end).is_none_or(|&b| b < 0x80)
                {
                    pos = end;
                    continue;
                }
                // In pieces no longer than a run, so a long line splits.
                let mut at = pos;
                while at < end {
                    let room = match &self.current {
                        Some(run) => (run.start + RUN_BYTES).saturating_sub(base + at),
                        None => RUN_BYTES,
                    };
                    let take = (end - at).min(room.max(1));
                    self.extend(
                        base + at,
                        base + at + take,
                        Part::Counted,
                        take,
                        Traits::default(),
                    );
                    at += take;
                }
                pos = end;
                continue;
            }
            if first < 0x80 {
                // Controls, as NUL padding is: they end a run.
                self.end();
                pos += rest
                    .iter()
                    .position(|&b| BYTE_CLASS.get(usize::from(b)) != Some(&1))
                    .unwrap_or(rest.len());
                continue;
            }
            // A multibyte sequence holds no ASCII byte, so the stretch up to the next one
            // decodes on its own, and a sequence cut at its end is malformed.
            let stretch_len = bytes
                .get(pos..)
                .unwrap_or_default()
                .iter()
                .position(|&b| b < 0x80)
                .unwrap_or(bytes.len() - pos);
            let stretch = bytes.get(pos..pos + stretch_len).unwrap_or_default();
            let mut at = 0;
            while let Some(&lead) = stretch.get(at) {
                // A byte that starts no UTF-8 sequence, as most bytes of data above 0x7F, ends
                // a run without a call to the decoder.
                if !(0xC2..=0xF4).contains(&lead) {
                    self.end();
                    at += 1;
                    continue;
                }
                let offset = base + pos + at;
                let outcome = observe_verified_prefix(
                    RawSource::Utf8(stretch.get(at..).unwrap_or_default()),
                    |d| {
                        self.scalar(d.scalar, offset + d.start, offset + d.end);
                        Ok::<(), ()>(())
                    },
                );
                match outcome {
                    Ok(DecodePrefixOutcome::Invalid { failure, .. }) => {
                        self.end();
                        at += failure.end.max(failure.start + 1);
                    }
                    _ => at = stretch.len(),
                }
            }
            pos += stretch_len;
        }
    }

    /// Scan `bytes`, which stand at `base` in the file, as UTF-16 at the alignment of `bytes`.
    fn utf16(&mut self, bytes: &[u8], base: usize) {
        let mut at = 0;
        while at + 1 < bytes.len() {
            let rest = bytes.get(at..).unwrap_or_default();
            let source = match self.decoding {
                Decoding::Utf16Be => RawSource::Utf16Be(rest),
                _ => RawSource::Utf16Le(rest),
            };
            let offset = base + at;
            let outcome = observe_verified_prefix(source, |d| {
                self.wide_scalar(d.scalar, offset + d.start, offset + d.end);
                Ok::<(), ()>(())
            });
            match outcome {
                Ok(DecodePrefixOutcome::Invalid { failure, .. }) => {
                    self.end();
                    // Stay on the alignment: a failure spans whole units.
                    let skip = failure.end.max(failure.start + 2);
                    at += skip + (skip & 1);
                }
                _ => break,
            }
        }
        self.end();
    }

    fn finish(mut self) -> Vec<Candidate> {
        self.end();
        self.found
    }
}

/// The runs in `gaps` of `bytes`, in file order: UTF-8 runs, and UTF-16 runs where no UTF-8 run
/// stands, not mirrored ASCII, and not overlapping a longer UTF-16 run.
fn scan(
    bytes: &[u8],
    gaps: &[Range<usize>],
    args: &Args,
    data: bounded_unicode::Edition,
) -> Vec<Candidate> {
    let utf16 = args.utf16le || args.utf16be;
    let mut utf8 = Vec::new();
    if args.utf8 || utf16 {
        for gap in gaps {
            let mut scan = Scan::new(data, args.min, Decoding::Utf8);
            scan.utf8(bytes.get(gap.clone()).unwrap_or_default(), gap.start);
            utf8.extend(scan.finish());
        }
    }
    if !utf16 {
        return utf8;
    }
    let mut wide = Vec::new();
    for (wanted, decoding) in [
        (args.utf16le, Decoding::Utf16Le),
        (args.utf16be, Decoding::Utf16Be),
    ] {
        if !wanted {
            continue;
        }
        for gap in gaps {
            for alignment in 0..2 {
                let start = gap.start + ((alignment + 2 - gap.start % 2) % 2);
                if start >= gap.end {
                    continue;
                }
                let mut scan = Scan::new(data, args.min, decoding);
                scan.utf16(bytes.get(start..gap.end).unwrap_or_default(), start);
                wide.extend(scan.finish());
            }
        }
    }
    // A UTF-16 run that stands where a UTF-8 run does is ASCII text read two bytes at a time
    // (one that shares only a byte at each end with one is text beside it, since ASCII in
    // UTF-16 alternates with zero bytes); one most
    // of whose characters end in 00 is ASCII in the other byte order or alignment; one that is
    // mostly not letters is most likely numbers or code; and one in a script other than Latin
    // that does not end at U+0000 is most likely data.
    wide.retain(|run| {
        run.mirrored * 2 < run.count
            && run.letters * 2 >= run.count
            && (run.terminated || run.system.is_none_or(|system| system == "Latn"))
            && overlap(&utf8, run.start..run.end) <= 2
    });
    // Of overlapping UTF-16 runs, the one with more characters, as `ello` read one byte into
    // UTF-16LE `hello` as UTF-16BE.
    wide.sort_by(|a, b| b.count.cmp(&a.count).then(a.start.cmp(&b.start)));
    let mut kept: Vec<Candidate> = Vec::new();
    for run in wide {
        if !overlaps_any(&kept, run.start..run.end) {
            let at = kept.partition_point(|k| k.start < run.start);
            kept.insert(at, run);
        }
    }
    if args.utf8 {
        kept.extend(utf8);
        kept.sort_by_key(|run| run.start);
    }
    kept
}

/// How many bytes of `span` the runs of `sorted`, in file order and disjoint, cover.
fn overlap(sorted: &[Candidate], span: Range<usize>) -> usize {
    let at = sorted.partition_point(|run| run.end <= span.start);
    sorted
        .get(at..)
        .unwrap_or_default()
        .iter()
        .take_while(|run| run.start < span.end)
        .map(|run| run.end.min(span.end) - run.start.max(span.start))
        .sum()
}

/// Whether `span` overlaps a run of `sorted`, which are in file order and disjoint.
fn overlaps_any(sorted: &[Candidate], span: Range<usize>) -> bool {
    let at = sorted.partition_point(|run| run.end <= span.start);
    sorted.get(at).is_some_and(|run| run.start < span.end)
}

// ---------------------------------------------------------------------------------------------
// Fields a format declares

/// A field a format declares, and what its reader could not read.
#[derive(Default)]
struct Fields {
    items: Vec<Item>,
    /// What was not read, such as `png: 2 compressed text chunks (zTXt)`.
    not_read: Vec<String>,
}

impl Fields {
    fn add(&mut self, span: Range<usize>, decoding: Decoding, source: String) {
        if span.start < span.end {
            self.items.push(Item {
                span,
                decoding,
                source: Some(source),
            });
        }
    }
}

fn u16_be(bytes: &[u8], at: usize) -> Option<usize> {
    let b = bytes.get(at..at + 2)?;
    Some(usize::from(u16::from_be_bytes([*b.first()?, *b.get(1)?])))
}

fn u32_be(bytes: &[u8], at: usize) -> Option<usize> {
    let b: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(b)).ok()
}

fn u16_le(bytes: &[u8], at: usize) -> Option<usize> {
    let b = bytes.get(at..at + 2)?;
    Some(usize::from(u16::from_le_bytes([*b.first()?, *b.get(1)?])))
}

fn u32_le(bytes: &[u8], at: usize) -> Option<usize> {
    let b: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    usize::try_from(u32::from_le_bytes(b)).ok()
}

/// The fields of the format `bytes` is in, one level deep.
fn fields(bytes: &[u8]) -> Fields {
    let mut fields = Fields::default();
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(bytes, &mut fields);
    } else if matches!(
        bytes.get(..4),
        Some(b"\x00\x01\x00\x00" | b"OTTO" | b"true" | b"ttcf")
    ) {
        font(bytes, &mut fields);
    } else if bytes.starts_with(b"wOFF") || bytes.starts_with(b"wOF2") {
        fields
            .not_read
            .push("font: a WOFF font's tables are compressed".into());
    } else if bytes.starts_with(b"\x1f\x8b") {
        fields
            .not_read
            .push("gzip: the file is compressed; decompress it first, as with gzip -dc".into());
    } else if bytes.starts_with(b"%PDF-") {
        let streams = bytes
            .windows(b"/FlateDecode".len())
            .filter(|window| *window == b"/FlateDecode")
            .count();
        if streams > 0 {
            fields.not_read.push(format!(
                "pdf: {streams} compressed stream{} (FlateDecode), which hold most of a PDF's text",
                if streams == 1 { "" } else { "s" }
            ));
        }
    }
    // A zip file is found by its end record, so a self-extracting program is one too.
    zip(bytes, &mut fields);
    fields.items.sort_by_key(|item| item.span.start);
    fields
}

/// A Latin-1 PNG keyword as a label: every byte one character.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// PNG `tEXt` and uncompressed `iTXt` chunks (PNG specification, 11.3.4).
fn png(bytes: &[u8], fields: &mut Fields) {
    let mut at = 8;
    let (mut ztxt, mut compressed_itxt) = (0usize, 0usize);
    while let (Some(len), Some(kind)) = (u32_be(bytes, at), bytes.get(at + 4..at + 8)) {
        let start = at + 8;
        let Some(end) = start.checked_add(len).filter(|&end| end <= bytes.len()) else {
            break;
        };
        let data = bytes.get(start..end).unwrap_or_default();
        let nul = |from: usize| {
            data.get(from..)
                .and_then(|rest| rest.iter().position(|&b| b == 0))
                .map(|i| from + i)
        };
        match kind {
            b"tEXt" => {
                if let Some(k) = nul(0) {
                    let keyword = latin1(data.get(..k).unwrap_or_default());
                    fields.add(
                        start + k + 1..end,
                        Decoding::Latin1,
                        format!("png:tEXt:{keyword}"),
                    );
                }
            }
            b"iTXt" => {
                // keyword NUL flag method language NUL translated-keyword NUL text
                if let Some(k) = nul(0)
                    && let Some(lang_end) = nul(k + 3)
                    && let Some(translated_end) = nul(lang_end + 1)
                {
                    let keyword = latin1(data.get(..k).unwrap_or_default());
                    if data.get(k + 1) == Some(&0) {
                        fields.add(
                            start + lang_end + 1..start + translated_end,
                            Decoding::Utf8,
                            format!("png:iTXt:{keyword}:translated-keyword"),
                        );
                        fields.add(
                            start + translated_end + 1..end,
                            Decoding::Utf8,
                            format!("png:iTXt:{keyword}"),
                        );
                    } else {
                        compressed_itxt += 1;
                    }
                }
            }
            b"zTXt" => ztxt += 1,
            b"IEND" => break,
            _ => {}
        }
        at = end + 4;
    }
    if ztxt + compressed_itxt > 0 {
        fields.not_read.push(format!(
            "png: {} compressed text chunk{} (zTXt or compressed iTXt)",
            ztxt + compressed_itxt,
            if ztxt + compressed_itxt == 1 { "" } else { "s" }
        ));
    }
}

/// The name IDs of the OpenType `name` table with a word for them.
fn name_id(id: usize) -> String {
    let word = match id {
        0 => "copyright",
        1 => "family",
        2 => "subfamily",
        3 => "unique-id",
        4 => "full-name",
        5 => "version",
        6 => "postscript-name",
        7 => "trademark",
        8 => "manufacturer",
        9 => "designer",
        10 => "description",
        11 => "vendor-url",
        12 => "designer-url",
        13 => "license",
        14 => "license-url",
        16 => "typographic-family",
        17 => "typographic-subfamily",
        18 => "compatible-full-name",
        19 => "sample-text",
        _ => return id.to_string(),
    };
    word.into()
}

/// The `name` table of each font in a TrueType, OpenType or collection file.
fn font(bytes: &[u8], fields: &mut Fields) {
    let mut directories = Vec::new();
    if bytes.starts_with(b"ttcf") {
        let count = u32_be(bytes, 8).unwrap_or(0).min(bytes.len() / 4);
        directories.extend((0..count).filter_map(|i| u32_be(bytes, 12 + 4 * i)));
    } else {
        directories.push(0);
    }
    let mut tables = Vec::new();
    for directory in directories {
        let tables_in = u16_be(bytes, directory + 4).unwrap_or(0);
        for i in 0..tables_in {
            let record = directory + 12 + 16 * i;
            if bytes.get(record..record + 4) == Some(b"name")
                && let Some(offset) = u32_be(bytes, record + 8)
                && !tables.contains(&offset)
            {
                tables.push(offset);
            }
        }
    }
    let mut mac = 0usize;
    for table in tables {
        let count = u16_be(bytes, table + 2).unwrap_or(0);
        let storage = table + u16_be(bytes, table + 4).unwrap_or(0);
        for i in 0..count {
            let record = table + 6 + 12 * i;
            let (Some(platform), Some(encoding), Some(id), Some(len), Some(offset)) = (
                u16_be(bytes, record),
                u16_be(bytes, record + 2),
                u16_be(bytes, record + 6),
                u16_be(bytes, record + 8),
                u16_be(bytes, record + 10),
            ) else {
                break;
            };
            let start = storage + offset;
            let end = (start + len).min(bytes.len());
            match (platform, encoding) {
                (0, _) | (3, 0 | 1 | 10) => fields.add(
                    start..end,
                    Decoding::Utf16Be,
                    format!("font:name:{}", name_id(id)),
                ),
                _ => mac += 1,
            }
        }
    }
    if mac > 0 {
        fields.not_read.push(format!(
            "font: {mac} name record{} in a Macintosh or other legacy encoding, scanned as other bytes are",
            if mac == 1 { "" } else { "s" }
        ));
    }
}

/// Zip member names and comments (APPNOTE.TXT 4.3), from the central directory and the local
/// headers, and the archive comment.
fn zip(bytes: &[u8], fields: &mut Fields) {
    // The end record is 22 bytes and a comment of up to 65,535.
    let Some(last) = bytes.len().checked_sub(22) else {
        return;
    };
    let first = last.saturating_sub(65_535);
    let Some(eocd) = (first..=last)
        .rev()
        .find(|&at| bytes.get(at..at + 4) == Some(b"PK\x05\x06"))
    else {
        return;
    };
    let (Some(entries), Some(size), Some(offset), Some(comment_len)) = (
        u16_le(bytes, eocd + 10),
        u32_le(bytes, eocd + 12),
        u32_le(bytes, eocd + 16),
        u16_le(bytes, eocd + 20),
    ) else {
        return;
    };
    let comment = eocd + 22..(eocd + 22 + comment_len).min(bytes.len());
    let comment_decoding =
        if std::str::from_utf8(bytes.get(comment.clone()).unwrap_or_default()).is_ok() {
            Decoding::Utf8
        } else {
            Decoding::Cp437
        };
    fields.add(comment, comment_decoding, "zip:archive-comment".into());
    if entries == 0xFFFF || size == 0xFFFF_FFFF || offset == 0xFFFF_FFFF {
        fields
            .not_read
            .push("zip: a zip64 directory, whose names are not read".into());
        return;
    }
    // Data before the archive, as in a self-extracting program, moves every offset.
    let shift = eocd.saturating_sub(size).saturating_sub(offset);
    let mut at = offset + shift;
    let mut compressed = 0usize;
    for _ in 0..entries {
        if bytes.get(at..at + 4) != Some(b"PK\x01\x02") {
            break;
        }
        let (Some(flags), Some(method), Some(name_len), Some(extra_len), Some(comment_len)) = (
            u16_le(bytes, at + 8),
            u16_le(bytes, at + 10),
            u16_le(bytes, at + 28),
            u16_le(bytes, at + 30),
            u16_le(bytes, at + 32),
        ) else {
            break;
        };
        let Some(local) = u32_le(bytes, at + 42) else {
            break;
        };
        compressed += usize::from(method != 0);
        let decoding = if flags & 0x800 != 0 {
            Decoding::Utf8
        } else {
            Decoding::Cp437
        };
        let name = at + 46;
        let extra = name + name_len;
        let comment = extra + extra_len;
        fields.add(name..extra, decoding, "zip:name".into());
        unicode_path(bytes, extra..comment, fields);
        fields.add(
            comment..comment + comment_len,
            decoding,
            "zip:member-comment".into(),
        );
        let local = local + shift;
        if bytes.get(local..local + 4) == Some(b"PK\x03\x04")
            && let (Some(flags), Some(name_len), Some(extra_len)) = (
                u16_le(bytes, local + 6),
                u16_le(bytes, local + 26),
                u16_le(bytes, local + 28),
            )
        {
            let decoding = if flags & 0x800 != 0 {
                Decoding::Utf8
            } else {
                Decoding::Cp437
            };
            let name = local + 30;
            fields.add(name..name + name_len, decoding, "zip:local-name".into());
            unicode_path(bytes, name + name_len..name + name_len + extra_len, fields);
        }
        at = comment + comment_len;
    }
    if compressed > 0 {
        fields.not_read.push(format!(
            "zip: the contents of {compressed} compressed member{}",
            if compressed == 1 { "" } else { "s" }
        ));
    }
    fields.items.retain(|item| item.span.end <= bytes.len());
}

/// The Info-ZIP Unicode Path extra field (0x7075) in `extra`: a version, a CRC and the name in
/// UTF-8, which unzip shows in place of the name.
fn unicode_path(bytes: &[u8], extra: Range<usize>, fields: &mut Fields) {
    let mut at = extra.start;
    while at + 4 <= extra.end {
        let (Some(id), Some(len)) = (u16_le(bytes, at), u16_le(bytes, at + 2)) else {
            return;
        };
        let data = at + 4;
        if id == 0x7075 && len > 5 && data + len <= extra.end {
            fields.add(
                data + 5..data + len,
                Decoding::Utf8,
                "zip:unicode-path".into(),
            );
        }
        at = data + len;
    }
}

/// CP437 bytes 0x80 to 0xFF (the IBM PC character set, which zip names use without the UTF-8
/// flag); 0x00 to 0x7F are ASCII.
const CP437_HIGH: [char; 128] = [
    '\u{00C7}', '\u{00FC}', '\u{00E9}', '\u{00E2}', '\u{00E4}', '\u{00E0}', '\u{00E5}', '\u{00E7}',
    '\u{00EA}', '\u{00EB}', '\u{00E8}', '\u{00EF}', '\u{00EE}', '\u{00EC}', '\u{00C4}', '\u{00C5}',
    '\u{00C9}', '\u{00E6}', '\u{00C6}', '\u{00F4}', '\u{00F6}', '\u{00F2}', '\u{00FB}', '\u{00F9}',
    '\u{00FF}', '\u{00D6}', '\u{00DC}', '\u{00A2}', '\u{00A3}', '\u{00A5}', '\u{20A7}', '\u{0192}',
    '\u{00E1}', '\u{00ED}', '\u{00F3}', '\u{00FA}', '\u{00F1}', '\u{00D1}', '\u{00AA}', '\u{00BA}',
    '\u{00BF}', '\u{2310}', '\u{00AC}', '\u{00BD}', '\u{00BC}', '\u{00A1}', '\u{00AB}', '\u{00BB}',
    '\u{2591}', '\u{2592}', '\u{2593}', '\u{2502}', '\u{2524}', '\u{2561}', '\u{2562}', '\u{2556}',
    '\u{2555}', '\u{2563}', '\u{2551}', '\u{2557}', '\u{255D}', '\u{255C}', '\u{255B}', '\u{2510}',
    '\u{2514}', '\u{2534}', '\u{252C}', '\u{251C}', '\u{2500}', '\u{253C}', '\u{255E}', '\u{255F}',
    '\u{255A}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}', '\u{2550}', '\u{256C}', '\u{2567}',
    '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}', '\u{2552}', '\u{2553}', '\u{256B}',
    '\u{256A}', '\u{2518}', '\u{250C}', '\u{2588}', '\u{2584}', '\u{258C}', '\u{2590}', '\u{2580}',
    '\u{03B1}', '\u{00DF}', '\u{0393}', '\u{03C0}', '\u{03A3}', '\u{03C3}', '\u{00B5}', '\u{03C4}',
    '\u{03A6}', '\u{0398}', '\u{03A9}', '\u{03B4}', '\u{221E}', '\u{03C6}', '\u{03B5}', '\u{2229}',
    '\u{2261}', '\u{00B1}', '\u{2265}', '\u{2264}', '\u{2320}', '\u{2321}', '\u{00F7}', '\u{2248}',
    '\u{00B0}', '\u{2219}', '\u{00B7}', '\u{221A}', '\u{207F}', '\u{00B2}', '\u{25A0}', '\u{00A0}',
];

// ---------------------------------------------------------------------------------------------
// Decoding, judging and writing an item

/// An item's text, decoded as it is read.
#[derive(Clone, Copy)]
struct Decoded<'a> {
    raw: &'a [u8],
    decoding: Decoding,
}

fn decode<'a>(bytes: &'a [u8], item: &Item) -> Decoded<'a> {
    Decoded {
        raw: bytes.get(item.span.clone()).unwrap_or_default(),
        decoding: item.decoding,
    }
}

impl Decoded<'_> {
    /// Each character, `Ok`, or malformed byte, `Err`, in order.
    fn each(self, mut visit: impl FnMut(Result<char, u8>)) {
        let raw = self.raw;
        match self.decoding {
            Decoding::Utf8 => {
                for chunk in raw.utf8_chunks() {
                    chunk.valid().chars().for_each(|c| visit(Ok(c)));
                    chunk.invalid().iter().for_each(|&b| visit(Err(b)));
                }
            }
            Decoding::Utf16Le | Decoding::Utf16Be => {
                let big = self.decoding == Decoding::Utf16Be;
                let units = raw.chunks_exact(2).map(|pair| match *pair {
                    [a, b] if big => u16::from_be_bytes([a, b]),
                    [a, b] => u16::from_le_bytes([a, b]),
                    _ => 0,
                });
                for unit in char::decode_utf16(units) {
                    match unit {
                        Ok(c) => visit(Ok(c)),
                        Err(error) => {
                            let unit = error.unpaired_surrogate();
                            let pair = if big {
                                unit.to_be_bytes()
                            } else {
                                unit.to_le_bytes()
                            };
                            pair.into_iter().for_each(|b| visit(Err(b)));
                        }
                    }
                }
                if raw.len() % 2 == 1
                    && let Some(&last) = raw.last()
                {
                    visit(Err(last));
                }
            }
            Decoding::Latin1 => raw.iter().for_each(|&b| visit(Ok(char::from(b)))),
            Decoding::Cp437 => raw.iter().for_each(|&b| {
                visit(Ok(match b.checked_sub(0x80) {
                    Some(high) => CP437_HIGH.get(usize::from(high)).copied().unwrap_or('?'),
                    None => char::from(b),
                }));
            }),
        }
    }

    fn text(self) -> String {
        let mut text = String::new();
        self.each(|piece| {
            if let Ok(c) = piece {
                text.push(c);
            }
        });
        text
    }

    fn write(self, out: &mut String, show: &mut ShowCache) {
        // Most runs in a binary are printable ASCII, which prints as it is.
        if self.decoding == Decoding::Utf8
            && self
                .raw
                .iter()
                .all(|&b| (0x20..0x7F).contains(&b) && b != b'\\')
            && let Ok(text) = std::str::from_utf8(self.raw)
        {
            out.push_str(text);
            return;
        }
        self.each(|piece| match piece {
            Ok(c) => show.char(out, c),
            Err(b) => {
                let _ = write!(out, "\\x{b:02X}");
            }
        });
    }

    /// The pieces that start within `window`, in bytes from the start of the item, with `...`
    /// where the item goes on.
    fn write_window(self, out: &mut String, show: &mut ShowCache, window: Range<usize>) {
        let (mut at, mut before, mut after) = (0, false, false);
        let transcoded = matches!(self.decoding, Decoding::Latin1 | Decoding::Cp437);
        let utf16 = matches!(self.decoding, Decoding::Utf16Le | Decoding::Utf16Be);
        let mut text = String::new();
        self.each(|piece| {
            let len = match piece {
                Ok(_) if transcoded => 1,
                Ok(c) if utf16 => 2 * c.len_utf16(),
                Ok(c) => c.len_utf8(),
                Err(_) => 1,
            };
            if at < window.start {
                before = true;
            } else if at < window.end {
                match piece {
                    Ok(c) => show.char(&mut text, c),
                    Err(b) => {
                        let _ = write!(text, "\\x{b:02X}");
                    }
                }
            } else {
                after = true;
            }
            at += len;
        });
        if before {
            out.push_str("...");
        }
        out.push_str(&text);
        if after {
            out.push_str("...");
        }
    }

    /// The characters counted toward the minimum length.
    fn length(self, data: bounded_unicode::Edition) -> usize {
        let mut count = 0;
        self.each(|piece| {
            count += usize::from(piece.is_ok_and(|c| part(data, c) == Part::Counted));
        });
        count
    }

    /// The ISO 15924 codes of the scripts of its characters, in order of first appearance,
    /// other than Common and Inherited; `Zyyy` (Common) when there are none.
    fn scripts(self, data: bounded_unicode::Edition) -> Vec<&'static str> {
        let mut scripts = Vec::new();
        self.each(|piece| {
            let code = match piece {
                Ok(c) if c.is_ascii_alphabetic() => "Latn",
                Ok(c) if !c.is_ascii() => match data.raw_script(c) {
                    Some(script)
                        if !script.is_common()
                            && !script.is_inherited()
                            && !script.is_unknown() =>
                    {
                        script.code()
                    }
                    _ => return,
                },
                _ => return,
            };
            if !scripts.contains(&code) {
                scripts.push(code);
            }
        });
        if scripts.is_empty() {
            scripts.push("Zyyy");
        }
        scripts
    }
}

/// What [`Shown`] decides for each character, remembered, since a run repeats the letters of
/// its alphabet: a slot per code point modulo its size. An empty slot holds U+0000, which
/// never shows, so it is already right.
struct ShowCache {
    shown: Shown,
    slots: Box<[(char, bool); 1024]>,
}

impl ShowCache {
    fn new(shown: Shown) -> Self {
        Self {
            shown,
            slots: Box::new([('\0', false); 1024]),
        }
    }

    fn char(&mut self, out: &mut String, c: char) {
        if c != '\\' && (' '..='~').contains(&c) {
            out.push(c);
            return;
        }
        let index = usize::try_from(u32::from(c)).unwrap_or(0) % 1024;
        let shows = match self.slots.get(index) {
            Some(&(cached, shows)) if cached == c => shows,
            _ => {
                let shows = self.shown.shows(c);
                if let Some(slot) = self.slots.get_mut(index) {
                    *slot = (c, shows);
                }
                shows
            }
        };
        if shows {
            out.push(c);
        } else {
            let _ = shown::escaped(out, c);
        }
    }
}

/// A policy's verdict on one item.
struct Verdict {
    violations: Vec<Violation>,
    total: u64,
    /// Why the check could not finish, when it could not.
    stopped: Option<String>,
}

/// Judge `item` under `policy`; `None` when it is accepted.
fn judge(bytes: &[u8], item: &Item, decoded: Decoded<'_>, policy: &Policy) -> Option<Verdict> {
    let raw = bytes.get(item.span.clone()).unwrap_or_default();
    let text = match item.decoding {
        Decoding::Latin1 | Decoding::Cp437 => decoded.text(),
        _ => String::new(),
    };
    let input = match item.decoding {
        Decoding::Utf8 => Input::utf8_bytes(raw),
        Decoding::Utf16Le => Input::utf16_le_bytes(raw),
        Decoding::Utf16Be => Input::utf16_be_bytes(raw),
        Decoding::Latin1 | Decoding::Cp437 => Input::str(&text),
    };
    let len = match item.decoding {
        Decoding::Latin1 | Decoding::Cp437 => text.len(),
        _ => raw.len(),
    };
    let options = policy.options_for_input(u64::try_from(len).unwrap_or(u64::MAX));
    match policy.admit(input, &options) {
        Ok(Admission::Refuse(refused)) => Some(Verdict {
            violations: refused
                .violations()
                .iter()
                .take(FINDINGS_PER_RUN)
                .cloned()
                .collect(),
            total: refused.total(),
            stopped: None,
        }),
        Ok(_) => None,
        Err(error) => Some(Verdict {
            violations: Vec::new(),
            total: 0,
            stopped: Some(error.to_string()),
        }),
    }
}

/// Where an offset in the item's own units (bytes, or UTF-8 bytes of a transcoded item) stands
/// in the file.
fn file_offset(item: &Item, decoded: Decoded<'_>, offset: usize) -> usize {
    match item.decoding {
        Decoding::Latin1 | Decoding::Cp437 => {
            // One byte per character: count the characters before the UTF-8 offset.
            let (mut utf8, mut chars) = (0, 0);
            decoded.each(|piece| {
                if utf8 < offset {
                    utf8 += piece.map_or(1, char::len_utf8);
                    chars += 1;
                }
            });
            item.span.start + chars
        }
        _ => item.span.start + offset,
    }
}

/// `1 run`, `2 runs`.
fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

fn offset_text(offset: usize, radix: Radix) -> String {
    match radix {
        Radix::Decimal => offset.to_string(),
        Radix::Octal => format!("{offset:o}"),
        Radix::Hex => format!("{offset:x}"),
    }
}

/// `U+202E RIGHT-TO-LEFT OVERRIDE`, or what a reason says when it is not about one character.
fn message(reason: &Reason, edition: Edition) -> String {
    match reason {
        Reason::Rule { kind, .. } | Reason::OutsideRepertoire { kind } => match kind.scalar() {
            Some(c) => format!(
                "U+{:04X} {}",
                u32::from(c),
                edition.unicode().scalar_display_name(c).unwrap_or_default()
            ),
            None => kind.label(edition).into_owned(),
        },
        Reason::InvalidEncoding(kind) => kind.to_string(),
        Reason::Limit {
            unit,
            bound,
            actual,
            ..
        } => format!("{actual} {} outside the bound {bound}", unit.id()),
        other => other.id().replace('_', " "),
    }
}

/// `direction-overrides`, `repertoire`, `encoding` or `limit`: a subject as a reader sees it.
fn subject_word(subject: Subject, exact: bool) -> String {
    match subject {
        Subject::Rule(id) if exact => id.as_str().to_owned(),
        Subject::Rule(id) => shown_id(id.as_str()).to_owned(),
        other => other.id().to_owned(),
    }
}

/// `{"kind":"exact","span":[S,E]}` and the other location kinds, in file offsets.
fn json_location(out: &mut String, location: &Location<'_>, to_file: impl Fn(usize) -> usize) {
    let pair = |out: &mut String, range: Range<usize>| {
        let _ = write!(out, "[{},{}]", to_file(range.start), to_file(range.end));
    };
    match location {
        Location::Exact(range) => {
            out.push_str("{\"kind\":\"exact\",\"span\":");
            pair(out, range.clone());
        }
        Location::Covering(range) => {
            out.push_str("{\"kind\":\"covering\",\"span\":");
            pair(out, range.clone());
        }
        Location::Disjoint(spans) => {
            out.push_str("{\"kind\":\"disjoint\",\"spans\":[");
            for (i, range) in spans.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pair(out, range);
            }
            out.push(']');
        }
        Location::WholeField => out.push_str("{\"kind\":\"whole_field\""),
    }
    out.push('}');
}

/// The first offset of a location, for a report line.
fn location_start(location: &Location<'_>) -> Option<usize> {
    match location {
        Location::Exact(range) | Location::Covering(range) => Some(range.start),
        Location::Disjoint(spans) => spans.iter().next().map(|range| range.start),
        Location::WholeField => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Running

/// Why an input gave no runs.
enum Unread {
    TooLarge(u64),
    Io(io::Error),
}

fn read(path: &OsStr, cap: u64) -> Result<Vec<u8>, Unread> {
    let mut reader: Box<dyn Read> = if path == "-" {
        Box::new(io::stdin().lock())
    } else {
        let file = File::open(path).map_err(Unread::Io)?;
        if let Ok(meta) = file.metadata() {
            if meta.is_dir() {
                return Err(Unread::Io(io::Error::other("a directory")));
            }
            if meta.is_file() && meta.len() > cap {
                return Err(Unread::TooLarge(meta.len()));
            }
        }
        Box::new(file)
    };
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(Unread::Io)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > cap {
        return Err(Unread::TooLarge(cap.saturating_add(1)));
    }
    Ok(bytes)
}

/// The exit statuses of several inputs: the first present in the order 2, 4, 3, 1, 0.
fn worse(a: u8, b: u8) -> u8 {
    let rank = |code: u8| match code {
        2 => 0,
        4 => 1,
        3 => 2,
        1 => 3,
        _ => 4,
    };
    if rank(b) < rank(a) { b } else { a }
}

/// The policy selected on the command line, with its label and a policy file's path lines.
struct Selection {
    policy: Box<Policy>,
    label: String,
    paths: Vec<crate::PathPolicy>,
}

pub(crate) fn run(
    args: impl Iterator<Item = OsString>,
    stdout: &mut Stdout,
) -> Result<u8, (u8, String)> {
    let output_error =
        |error: io::Error| (2, format!("cannot write output ({})", io_words(&error)));
    let Some(mut args) = parse(args)? else {
        stdout.write_all(HELP.as_bytes()).map_err(output_error)?;
        return Ok(0);
    };
    let selection = match args.base.take() {
        None => None,
        Some(base) => {
            let selected = PolicySelectors {
                base: Some(base),
                edition: args.edition.clone(),
                ..PolicySelectors::default()
            }
            .build()
            .map_err(|error| (error.exit, error.message))?;
            Some(Selection {
                policy: selected.policy,
                label: selected.label,
                paths: selected.paths,
            })
        }
    };
    let edition = match &selection {
        Some(selection) => selection.policy.edition(),
        None => {
            select_edition(args.edition.as_deref()).map_err(|error| (error.exit, error.message))?
        }
    };
    shown::use_edition(edition);
    let mut status = 0;
    let mut out = String::new();
    for path in &args.paths {
        let code = one(&args, path, selection.as_ref(), edition, &mut out, stdout)
            .map_err(output_error)?;
        status = worse(status, code);
        stdout.write_all(out.as_bytes()).map_err(output_error)?;
        out.clear();
        if stdout.reader_left() {
            return Ok(status);
        }
    }
    stdout.flush().map_err(output_error)?;
    Ok(status)
}

/// A file record's fields after `"operation"`.
fn json_head(out: &mut String, label: Option<&str>, edition: Edition, outcome: &str, exit: u8) {
    out.push_str("{\"schema\":");
    let _ = write!(out, "{}", crate::SCHEMA);
    out.push_str(",\"operation\":\"strings\",\"record\":\"file\"");
    if let Some(label) = label {
        out.push_str(",\"label\":");
        let _ = records::string(out, label, true);
    }
    let _ = write!(
        out,
        ",\"edition\":\"{}\",\"outcome\":\"{outcome}\",\"exit\":{exit}",
        edition.id()
    );
}

fn json_path(out: &mut String, path: &OsStr) {
    out.push_str(",\"path\":");
    let shown = Shown::BROWSER.bytes(path.as_encoded_bytes());
    let _ = records::string(out, &shown, true);
}

/// Report one input; the exit status of its outcome.
fn one(
    args: &Args,
    path: &OsStr,
    selection: Option<&Selection>,
    edition: Edition,
    out: &mut String,
    stdout: &mut Stdout,
) -> io::Result<u8> {
    let name = display_name(path.as_encoded_bytes(), args.shown);
    // A policy file's path line chooses the policy, or leaves the input out.
    let policy = match selection {
        None => None,
        Some(selection) => match path_policy(&selection.paths, path) {
            None => Some((selection.policy.as_ref(), selection.label.as_str())),
            Some(line) => match &line.checked {
                Some(checked) => Some((checked.policy.as_ref(), line.label.as_str())),
                None => {
                    match args.format {
                        Format::Text => {
                            let _ =
                                writeln!(out, "{name}: not checked: left out by {}", line.label);
                        }
                        Format::Jsonl => {
                            json_head(out, Some(&line.label), edition, "skipped", 0);
                            json_path(out, path);
                            out.push_str("}\n");
                        }
                    }
                    return Ok(0);
                }
            },
        },
    };
    let bytes = match read(path, args.input_bytes) {
        Ok(bytes) => bytes,
        Err(unread) => {
            let (exit, outcome, why) = match unread {
                Unread::TooLarge(size) => (
                    3,
                    "not-evaluated",
                    format!(
                        "not read: {size} bytes or more, over the {}-byte --input-bytes cap",
                        args.input_bytes
                    ),
                ),
                Unread::Io(error) => (
                    2,
                    "unreadable",
                    format!("cannot read ({})", io_words(&error)),
                ),
            };
            match args.format {
                Format::Text => crate::warn(format_args!("{name}: {why}")),
                Format::Jsonl => {
                    json_head(out, policy.map(|(_, label)| label), edition, outcome, exit);
                    json_path(out, path);
                    out.push_str(",\"message\":");
                    let _ = records::string(out, &why, true);
                    out.push_str("}\n");
                }
            }
            return Ok(exit);
        }
    };
    let data = edition.unicode();
    let fields = fields(&bytes);
    // Fields are read by their declared encoding; the scan reads the bytes between them.
    let mut gaps = Vec::new();
    let mut from = 0;
    for field in &fields.items {
        if field.span.start > from {
            gaps.push(from..field.span.start);
        }
        from = from.max(field.span.end);
    }
    if from < bytes.len() {
        gaps.push(from..bytes.len());
    }
    let runs = scan(&bytes, &gaps, args, data);
    let mut items: Vec<Item> = fields.items;
    items.extend(runs.into_iter().map(|run| Item {
        span: run.start..run.end,
        decoding: run.decoding,
        source: None,
    }));
    items.sort_by_key(|item| item.span.start);

    let mut refused = 0usize;
    let mut stopped = 0usize;
    let mut findings = 0u64;
    let mut show = ShowCache::new(args.shown);
    let mut json_show = ShowCache::new(Shown::BROWSER);
    let mut body = String::new();
    let style = Style {
        edition,
        ascii: true,
    };
    for item in &items {
        let decoded = decode(&bytes, item);
        let verdict = policy.and_then(|(policy, _)| judge(&bytes, item, decoded, policy));
        // A check prints only refused runs.
        if policy.is_some() && verdict.is_none() {
            continue;
        }
        match &verdict {
            Some(Verdict {
                stopped: Some(_), ..
            }) => stopped += 1,
            Some(verdict) => {
                refused += 1;
                findings += verdict.total;
            }
            None => {}
        }
        match args.format {
            Format::Text => match &verdict {
                None => write_run(&mut body, args, &mut show, &name, item, decoded, data),
                Some(verdict) => {
                    write_refusal(
                        &mut body, args, &mut show, &name, item, decoded, verdict, edition,
                    );
                }
            },
            Format::Jsonl => {
                json_run(
                    &mut body,
                    &mut json_show,
                    path,
                    item,
                    decoded,
                    verdict.as_ref(),
                    style,
                    data,
                );
            }
        }
        // A check report opens with its headline, so it is written whole at the end.
        if body.len() >= FLUSH_BYTES && (policy.is_none() || args.format == Format::Jsonl) {
            out.push_str(&body);
            body.clear();
            stdout.write_all(out.as_bytes())?;
            out.clear();
            if stdout.reader_left() {
                return Ok(0);
            }
        }
    }
    let exit = if stopped > 0 {
        3
    } else {
        u8::from(refused > 0)
    };
    match args.format {
        Format::Text => {
            if let Some((_, label)) = policy {
                let runs = plural(items.len(), "run");
                let _ = match (refused, stopped) {
                    (0, 0) => writeln!(out, "{name}: {label}: accepted: {runs}"),
                    (_, 0) => writeln!(
                        out,
                        "{name}: {label}: refused: {refused} of {runs} ({})",
                        plural(usize::try_from(findings).unwrap_or(usize::MAX), "finding")
                    ),
                    _ => writeln!(
                        out,
                        "{name}: {label}: {stopped} of {runs} could not be checked; {refused} \
                         refused"
                    ),
                };
            }
            out.push_str(&body);
            for note in &fields.not_read {
                crate::warn(format_args!("{name}: not read: {note}"));
            }
        }
        Format::Jsonl => {
            out.push_str(&body);
            let outcome = match (policy.is_some(), stopped > 0, refused > 0) {
                (false, ..) => "complete",
                (true, true, _) => "stopped",
                (true, false, false) => "pass",
                (true, false, true) => "refuse",
            };
            json_head(out, policy.map(|(_, label)| label), edition, outcome, exit);
            json_path(out, path);
            let _ = write!(out, ",\"runs\":{}", items.len());
            if policy.is_some() {
                let _ = write!(out, ",\"refused\":{refused},\"stopped\":{stopped}");
            }
            out.push_str(",\"not_read\":[");
            for (i, note) in fields.not_read.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = records::string(out, note, true);
            }
            out.push_str("]}\n");
        }
    }
    Ok(exit)
}

/// `[FILE: ][OFFSET ][SOURCE: ]TEXT`, or with `--detail` `OFFSET ENCODING SCRIPTS: TEXT`.
fn write_run(
    out: &mut String,
    args: &Args,
    show: &mut ShowCache,
    name: &str,
    item: &Item,
    decoded: Decoded<'_>,
    data: bounded_unicode::Edition,
) {
    if args.file_names {
        let _ = write!(out, "{name}: ");
    }
    if args.detail {
        let radix = args.radix.unwrap_or(Radix::Decimal);
        let _ = write!(out, "{:>7} ", offset_text(item.span.start, radix));
        if let Some(source) = &item.source {
            args.shown.write(out, source.as_bytes()).ok();
            out.push(' ');
        }
        let _ = write!(
            out,
            "{} {}: ",
            item.decoding.id(),
            decoded.scripts(data).join("+")
        );
    } else {
        if let Some(radix) = args.radix {
            let _ = write!(out, "{:>7} ", offset_text(item.span.start, radix));
        }
        if let Some(source) = &item.source {
            args.shown.write(out, source.as_bytes()).ok();
            out.push_str(": ");
        }
    }
    decoded.write(out, show);
    out.push('\n');
}

/// `PATH:OFFSET: error[RULE]: MESSAGE` per finding, then the run.
fn write_refusal(
    out: &mut String,
    args: &Args,
    show: &mut ShowCache,
    name: &str,
    item: &Item,
    decoded: Decoded<'_>,
    verdict: &Verdict,
    edition: Edition,
) {
    let radix = args.radix.unwrap_or(Radix::Decimal);
    if let Some(why) = &verdict.stopped {
        let _ = writeln!(
            out,
            "{name}:{}: error[stopped]: could not check this run ({why})",
            offset_text(item.span.start, radix)
        );
    }
    for violation in &verdict.violations {
        let at = location_start(&violation.location())
            .map_or(item.span.start, |offset| file_offset(item, decoded, offset));
        let _ = write!(
            out,
            "{name}:{}: error[{}]: ",
            offset_text(at, radix),
            subject_word(violation.reason().subject(), false)
        );
        let text = message(violation.reason(), edition);
        let _ = args.shown.write(out, text.as_bytes());
        out.push('\n');
    }
    let kept = u64::try_from(verdict.violations.len()).unwrap_or(u64::MAX);
    if verdict.total > kept {
        let _ = writeln!(out, "  and {} more in this run", verdict.total - kept);
    }
    let _ = write!(out, "  in ");
    match &item.source {
        Some(source) => {
            args.shown.write(out, source.as_bytes()).ok();
            let _ = write!(out, " ({})", item.decoding.id());
        }
        None => {
            let _ = write!(out, "{} run", item.decoding.id());
        }
    }
    let _ = write!(out, " at {}: ", offset_text(item.span.start, radix));
    // The text around the first finding, as far as a line shows.
    let first = verdict
        .violations
        .first()
        .and_then(|violation| location_start(&violation.location()))
        .unwrap_or(0);
    let first = file_offset(item, decoded, first) - item.span.start;
    decoded.write_window(
        out,
        show,
        first.saturating_sub(EXCERPT_BYTES)..first + EXCERPT_BYTES,
    );
    out.push('\n');
}

fn json_run(
    out: &mut String,
    show: &mut ShowCache,
    path: &OsStr,
    item: &Item,
    decoded: Decoded<'_>,
    verdict: Option<&Verdict>,
    style: Style,
    data: bounded_unicode::Edition,
) {
    let _ = write!(
        out,
        "{{\"schema\":{},\"operation\":\"strings\",\"record\":\"run\"",
        crate::SCHEMA
    );
    json_path(out, path);
    let _ = write!(
        out,
        ",\"offset\":{},\"end\":{},\"encoding\":\"{}\"",
        item.span.start,
        item.span.end,
        item.decoding.id()
    );
    if let Some(source) = &item.source {
        out.push_str(",\"source\":");
        let _ = records::string(out, &Shown::BROWSER.bytes(source.as_bytes()), true);
    }
    out.push_str(",\"scripts\":[");
    for (i, code) in decoded.scripts(data).iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{code}\"");
    }
    let _ = write!(out, "],\"length\":{}", decoded.length(data));
    out.push_str(",\"text\":");
    let mut text = String::new();
    decoded.write(&mut text, show);
    let _ = records::string(out, &text, true);
    if let Some(Verdict {
        stopped: Some(why), ..
    }) = verdict
    {
        out.push_str(",\"outcome\":\"stopped\",\"error\":");
        let _ = records::string(out, why, true);
    } else if let Some(verdict) = verdict {
        out.push_str(",\"outcome\":\"refuse\",\"violations\":[");
        for (i, violation) in verdict.violations.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"location\":");
            json_location(out, &violation.location(), |offset| {
                file_offset(item, decoded, offset)
            });
            out.push_str(",\"reason\":");
            let _ = records::reason(out, style, violation.reason());
            out.push_str(",\"subject\":");
            let _ = records::string(out, &subject_word(violation.reason().subject(), true), true);
            out.push('}');
        }
        let _ = write!(out, "],\"total\":{}", verdict.total);
    }
    out.push_str("}\n");
}
