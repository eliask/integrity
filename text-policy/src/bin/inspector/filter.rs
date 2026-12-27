//! `filter terminal-output` and `filter terminal-paste`: copy text to standard output with
//! everything that can act on a terminal, or at a prompt, replaced by an inert rendering in the
//! reports' escaped notation, as ESC [ 2 J becomes `\u{001B}[2J`.
//!
//! The filter reads with [`terminal::step`], the reading `target` uses, so it replaces exactly
//! what the target of the same name finds, less what its mode keeps. It writes each read as soon
//! as it is read, holding back only the bytes of a sequence that has not ended yet, and passes
//! plain text through the SIMD span scanner, writing a read that holds nothing else without
//! copying it.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};

use text_policy::Edition;

use crate::terminal::{self, Check, Direction, Kind, Step, Token, Utf8};
use crate::{Stdout, did_you_mean, io_words, quote, select_edition, split_option_values};

pub(crate) const HELP: &str = "\
Usage: text-inspect filter terminal-output [--allow CLASS[,CLASS...]] [--quiet] [FILE...]
       text-inspect filter terminal-paste [--one-line] [--quiet] [FILE...]

Copy the text to standard output with everything that can act on a terminal replaced by an
inert rendering in the escaped notation of the reports: ESC [ 2 J becomes \\u{001B}[2J. Text
with nothing to replace passes byte for byte. Each read is written at once, less the bytes of a
sequence that has not ended yet, so tail -f app.log | text-inspect filter terminal-output shows
each line as it arrives. Each FILE is filtered on its own, in order; - or no FILE is standard
input.

terminal-output, for text a program prints, such as a log, replaces what text-inspect target
terminal-output finds: escape sequences (colour, cursor moves, modes, queries, window titles,
links, clipboard access, notifications and DCS, APC, PM and SOS strings, finished or not), C1
controls, SO and SI, a CR without LF, backspace, bell and other controls, direction controls
and malformed UTF-8. TAB, LF and CRLF pass. --allow lets these classes through, as
--allow colour,links; everything else is always replaced:
  colour    SGR colour and attributes, except conceal (SGR 8), which hides text; also erase
            to the end of the line (ESC [ K), which grep and gcc print beside each colour.
            The output ends in the default style, and nothing replaced is shown in a style
            left on, so a colour cannot hide it.
  links     OSC 8 hyperlinks. A link whose text is not its target gets the target added
            after its text, as text <https://example.com/>, since link text can name any
            place.
  progress  what progress bars and spinners need: CR without LF, backspace, erase in the
            line, moves along the line, and moves up and down within the lines this output
            wrote. Output can then overwrite its own earlier lines, the classic way to hide
            a line.
Colour that matches the background cannot be filtered: it depends on the terminal's palette.

terminal-paste, for text about to be pasted at a prompt, replaces control keys (Ctrl+C,
Ctrl+D, Ctrl+Z, Ctrl+\\, erase keys and other controls), escape sequences, a bracketed-paste
end marker, direction controls and malformed UTF-8. It keeps line breaks and tabs: a prompt
with bracketed paste (zsh, bash 5.1 and later, most editors) inserts them without running or
completing anything. --one-line is for a prompt without bracketed paste, where each line break
runs the line before it and TAB completes a word: it replaces line breaks and tabs too, so the
text arrives as one line that runs only when you press Enter.

Exit status: 0 the output equals the input, 1 something was replaced (the output is still
complete), 2 a usage or I/O error. Unless --quiet, a line on standard error counts what was
replaced, by the kinds text-inspect help target names.

Examples:
  tail -f app.log | text-inspect filter terminal-output
  text-inspect filter terminal-output --allow colour build.log
  xclip -o -sel clip | text-inspect filter terminal-paste | xclip -sel clip
  pbpaste | text-inspect filter terminal-paste | pbcopy
";

/// The classes `--allow` can let through.
const CLASSES: [&str; 3] = ["colour", "links", "progress"];

/// What a terminal-output filter lets through.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Allow {
    pub(crate) colour: bool,
    pub(crate) links: bool,
    pub(crate) progress: bool,
}

/// The SGR attributes a stream left on, one bit each, so that it can end in the default style.
/// An attribute this table does not know stays on until a full reset.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Style(u32);

impl Style {
    const OTHER: u32 = 1 << 15;

    /// Apply SGR parameters (digits, `;` and `:`), as a terminal would.
    pub(crate) fn apply(&mut self, params: &[u8]) {
        for (code, sub) in terminal::sgr(params) {
            // The attribute a code turns on, and the one it turns off.
            let (on, off) = match code {
                0 => (0, u32::MAX),
                1 | 2 => (1, 0),
                22 => (0, 1),
                3 | 20 => (1 << 1, 0),
                23 => (0, 1 << 1),
                4 if sub == Some(0) => (0, 1 << 2),
                4 | 21 => (1 << 2, 0),
                24 => (0, 1 << 2),
                5 | 6 => (1 << 3, 0),
                25 => (0, 1 << 3),
                7 => (1 << 4, 0),
                27 => (0, 1 << 4),
                9 => (1 << 5, 0),
                29 => (0, 1 << 5),
                11..=19 => (1 << 6, 0),
                10 => (0, 1 << 6),
                26 => (1 << 7, 0),
                50 => (0, 1 << 7),
                30..=38 | 90..=97 => (1 << 8, 0),
                39 => (0, 1 << 8),
                40..=48 | 100..=107 => (1 << 9, 0),
                49 => (0, 1 << 9),
                51 | 52 => (1 << 10, 0),
                54 => (0, 1 << 10),
                53 => (1 << 11, 0),
                55 => (0, 1 << 11),
                58 => (1 << 12, 0),
                59 => (0, 1 << 12),
                60..=64 => (1 << 13, 0),
                65 => (0, 1 << 13),
                73 | 74 => (1 << 14, 0),
                75 => (0, 1 << 14),
                // Reveal: conceal never passes, so there is nothing to turn off.
                28 => (0, 0),
                _ => (Self::OTHER, 0),
            };
            self.0 = (self.0 | on) & !off;
        }
    }

    pub(crate) const fn is_default(self) -> bool {
        self.0 == 0
    }
}

/// An OSC 8 link the output has opened and not closed: its target, and the end of the text shown
/// inside it, enough to tell whether that text is the target or ends with it in angle brackets.
struct Link {
    target: Vec<u8>,
    shown: usize,
    tail: Vec<u8>,
}

impl Link {
    fn see(&mut self, bytes: &[u8]) {
        let keep = self.target.len() + 3;
        self.shown = self.shown.saturating_add(bytes.len());
        self.tail.extend_from_slice(bytes);
        if self.tail.len() > 2 * keep {
            let cut = self.tail.len() - keep;
            self.tail.drain(..cut);
        }
    }

    /// Whether the text shown is the target, or ends with it, as ` <TARGET>`, as a filter shows
    /// it, so a filtered link passes a second filter unchanged.
    fn honest(&self) -> bool {
        let tail = self.tail.as_slice();
        let target = self.target.as_slice();
        (self.shown == target.len() && tail.ends_with(target))
            || tail
                .strip_suffix(b">")
                .and_then(|rest| rest.strip_suffix(target))
                .is_some_and(|rest| rest.ends_with(b" <"))
    }
}

/// A CSI sequence that `progress` can let through, or `colour` for erase to the right.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Motion {
    /// EL 0: erase from the cursor to the end of the line.
    EraseRight,
    /// EL 1 or 2: erase to the start of the line, or all of it.
    EraseLine,
    /// CUF, CUB, CHA or HPA: a move along the line.
    Along,
    /// CUU or CPL.
    Up(u64),
    /// CUD or CNL.
    Down(u64),
}

/// The motion of `bytes`, a CSI sequence, when it is one of the few `progress` knows: no private
/// marker, no intermediates, and at most one numeric parameter.
fn motion(bytes: &[u8]) -> Option<Motion> {
    let (&last, params) = bytes.strip_prefix(b"\x1b[")?.split_last()?;
    if !params.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let value = params.iter().fold(0u64, |n, &digit| {
        n.saturating_mul(10).saturating_add(u64::from(digit - b'0'))
    });
    let count = value.max(1);
    Some(match last {
        b'K' if value == 0 => Motion::EraseRight,
        b'K' if value <= 2 => Motion::EraseLine,
        b'A' | b'F' => Motion::Up(count),
        b'B' | b'E' => Motion::Down(count),
        b'C' | b'D' | b'G' | b'`' => Motion::Along,
        _ => return None,
    })
}

/// The target of `bytes`, an OSC 8 sequence (empty for one that closes a link), when everything
/// between its introducer and terminator is printable ASCII.
fn link_target(bytes: &[u8]) -> Option<&[u8]> {
    let body = bytes.strip_prefix(b"\x1b]8;")?;
    let body = body
        .strip_suffix(b"\x07")
        .or_else(|| body.strip_suffix(b"\x1b\\"))?;
    if !body.iter().all(|b| (0x20..=0x7E).contains(b)) {
        return None;
    }
    // Parameters, then the target, which may hold `;` itself.
    let split = body.iter().position(|&b| b == b';')?;
    body.get(split + 1..)
}

/// Write `bytes` in the escaped notation of [`text_policy::escape`], the reports' notation:
/// printable ASCII as it is, a backslash doubled, any other scalar as `\u{XXXX}` and a malformed
/// byte as `\xFF`.
fn render(out: &mut Vec<u8>, bytes: &[u8]) {
    /// The hex digits of `value`, at least `width` of them, upper case.
    fn hex(out: &mut Vec<u8>, value: u32, width: u32) {
        let digits = (u32::BITS - value.leading_zeros()).div_ceil(4).max(width);
        for shift in (0..digits).rev() {
            let digit = u8::try_from((value >> (4 * shift)) & 0xF).unwrap_or(0);
            out.push(if digit < 10 {
                b'0' + digit
            } else {
                b'A' + digit - 10
            });
        }
    }
    let mut at = 0;
    while let Some(rest) = bytes.get(at..).filter(|rest| !rest.is_empty()) {
        let malformed = match terminal::decode(rest) {
            Utf8::Scalar('\\', len) => {
                out.extend_from_slice(b"\\\\");
                at += len;
                continue;
            }
            Utf8::Scalar(c @ ' '..='~', len) => {
                out.push(u8::try_from(c).unwrap_or(b'?'));
                at += len;
                continue;
            }
            Utf8::Scalar(c, len) => {
                out.extend_from_slice(b"\\u{");
                hex(out, u32::from(c), 4);
                out.push(b'}');
                at += len;
                continue;
            }
            Utf8::Invalid(len) => len,
            Utf8::Truncated => rest.len(),
        };
        for &byte in rest.get(..malformed).unwrap_or_default() {
            out.extend_from_slice(b"\\x");
            hex(out, u32::from(byte), 2);
        }
        at += malformed;
    }
}

/// A streaming filter for one direction. Feed it each read in turn and finish it at the end of
/// each input; it counts across inputs what it replaced.
pub(crate) struct Filter {
    direction: Direction,
    edition: Edition,
    allow: Allow,
    /// terminal-paste: keep line breaks and tabs, which bracketed paste makes inert.
    keep_breaks: bool,
    /// The bytes of a sequence that has not ended yet, fewer than [`SEQUENCE_BYTES`].
    pending: Vec<u8>,
    /// The input offset of the first pending byte.
    at: usize,
    /// What was replaced: a finding for each, as the target would report it.
    pub(crate) replaced: Check,
    style: Style,
    link: Option<Link>,
    /// With `progress`: the line the cursor is on and the lowest line the output reached,
    /// counted from the line it started on.
    line: u64,
    lowest: u64,
    /// Link targets shown, links closed and styles reset at the end of an input.
    pub(crate) targets_shown: u64,
    pub(crate) links_closed: u64,
    pub(crate) styles_reset: u64,
}

impl Filter {
    /// `cap` bounds the findings kept in `replaced`; the counts are always complete.
    pub(crate) const fn new(
        direction: Direction,
        edition: Edition,
        allow: Allow,
        keep_breaks: bool,
        cap: usize,
    ) -> Self {
        Self {
            direction,
            edition,
            allow,
            keep_breaks,
            pending: Vec::new(),
            at: 0,
            replaced: Check::new(cap),
            style: Style(0),
            link: None,
            line: 0,
            lowest: 0,
            targets_shown: 0,
            links_closed: 0,
            styles_reset: 0,
        }
    }

    /// Whether any output so far differs from its input.
    pub(crate) const fn changed(&self) -> bool {
        self.replaced.total > 0
            || self.targets_shown > 0
            || self.links_closed > 0
            || self.styles_reset > 0
    }

    /// Filter `input`, the next read, holding back the bytes of a sequence that has not ended,
    /// and return what to write: `input` itself when it passes whole, otherwise what the filter
    /// wrote onto `out`.
    pub(crate) fn feed<'a>(&mut self, input: &'a [u8], out: &'a mut Vec<u8>) -> &'a [u8] {
        if self.pending.is_empty() {
            let (used, written) = self.run(input, false, out);
            if written == 0 && used == input.len() {
                return input;
            }
            out.extend_from_slice(input.get(written..used).unwrap_or_default());
            self.pending
                .extend_from_slice(input.get(used..).unwrap_or_default());
        } else {
            let mut bytes = std::mem::take(&mut self.pending);
            bytes.extend_from_slice(input);
            let (used, written) = self.run(&bytes, false, out);
            out.extend_from_slice(bytes.get(written..used).unwrap_or_default());
            bytes.drain(..used);
            self.pending = bytes;
        }
        out
    }

    /// End the input: filter what is held back as unfinished, show the target of a link left
    /// open and close it, and reset a style left on. The next feed starts a new input.
    pub(crate) fn finish(&mut self, out: &mut Vec<u8>) {
        let bytes = std::mem::take(&mut self.pending);
        let (used, written) = self.run(&bytes, true, out);
        out.extend_from_slice(bytes.get(written..used).unwrap_or_default());
        if self.link.is_some() {
            self.end_link(out);
            out.extend_from_slice(b"\x1b]8;;\x1b\\");
            self.links_closed += 1;
        }
        if !self.style.is_default() {
            self.reset(out);
            self.styles_reset += 1;
        }
        self.at = 0;
        self.line = 0;
        self.lowest = 0;
    }

    /// Filter `bytes`, which `eof` says end the input, onto `out`, and return how many were
    /// used, all of them but a sequence that may still continue, and how many of those the
    /// filter has written: the plain text after them is left for the caller to copy.
    fn run(&mut self, bytes: &[u8], eof: bool, out: &mut Vec<u8>) -> (usize, usize) {
        let mut at = 0;
        let mut written = 0;
        while let Some(rest) = bytes.get(at..).filter(|rest| !rest.is_empty()) {
            match terminal::step(self.direction, self.edition, rest, eof) {
                Step::More => break,
                Step::Plain(len) => {
                    let text = rest.get(..len).unwrap_or_default();
                    if self.allow.progress {
                        let breaks = text.iter().filter(|&&b| b == b'\n').count();
                        self.line = self.line.saturating_add(breaks as u64);
                        self.lowest = self.lowest.max(self.line);
                    }
                    if let Some(link) = &mut self.link {
                        link.see(text);
                    }
                    at += len;
                }
                Step::Found(token) => {
                    out.extend_from_slice(bytes.get(written..at).unwrap_or_default());
                    let own = rest.get(..token.len).unwrap_or_default();
                    if !self.keep(&token, own, out) {
                        let last = eof && at + token.len == bytes.len();
                        self.replaced.record(
                            self.direction,
                            &token,
                            own,
                            self.at.saturating_add(at),
                            last,
                        );
                        self.reset(out);
                        let start = out.len();
                        render(out, own);
                        if let Some(link) = &mut self.link {
                            link.see(out.get(start..).unwrap_or_default());
                        }
                    }
                    at += token.len;
                    written = at;
                }
            }
        }
        self.at = self.at.saturating_add(at);
        (at, written)
    }

    /// Pass `token` through onto `out` when the mode lets it through, and say whether it did.
    fn keep(&mut self, token: &Token, own: &[u8], out: &mut Vec<u8>) -> bool {
        let allow = self.allow;
        let kept = match token.kind {
            Kind::LineBreak | Kind::Tab => self.keep_breaks,
            Kind::Colour if allow.colour => {
                let params = own.get(2..own.len().saturating_sub(1)).unwrap_or_default();
                self.style.apply(params);
                out.extend_from_slice(own);
                return true;
            }
            Kind::Hyperlink if allow.links => match link_target(own) {
                Some(target) => {
                    self.end_link(out);
                    out.extend_from_slice(own);
                    if !target.is_empty() {
                        self.link = Some(Link {
                            target: target.to_vec(),
                            shown: 0,
                            tail: Vec::new(),
                        });
                    }
                    return true;
                }
                None => false,
            },
            Kind::LoneCr | Kind::Backspace => allow.progress,
            Kind::Csi => match motion(own) {
                Some(Motion::EraseRight) => allow.colour || allow.progress,
                Some(Motion::EraseLine | Motion::Along) => allow.progress,
                Some(Motion::Up(count)) if allow.progress && count <= self.line => {
                    self.line -= count;
                    true
                }
                Some(Motion::Down(count))
                    if allow.progress && count <= self.lowest.saturating_sub(self.line) =>
                {
                    self.line += count;
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if kept {
            out.extend_from_slice(own);
            if let Some(link) = &mut self.link {
                link.see(own);
            }
        }
        kept
    }

    /// End the open link, if any, first showing its target after its text when the text is
    /// not the target. The caller closes it or opens the next.
    fn end_link(&mut self, out: &mut Vec<u8>) {
        if let Some(link) = self.link.take()
            && !link.honest()
        {
            self.reset(out);
            out.extend_from_slice(b" <");
            out.extend_from_slice(&link.target);
            out.push(b'>');
            self.targets_shown += 1;
        }
    }

    /// Return to the default style, if a style is on, before text the filter writes itself.
    fn reset(&mut self, out: &mut Vec<u8>) {
        if !self.style.is_default() {
            out.extend_from_slice(b"\x1b[m");
            self.style = Style(0);
        }
    }

    /// One line on what the filter changed, or `None` when it changed nothing.
    pub(crate) fn summary(&self) -> Option<String> {
        if !self.changed() {
            return None;
        }
        let mut parts = Vec::new();
        if self.replaced.total > 0 {
            let kinds: Vec<String> = self
                .replaced
                .kinds
                .iter()
                .map(|(kind, count)| format!("{kind} {count}"))
                .collect();
            parts.push(format!("replaced {}", kinds.join(", ")));
        }
        let counted = |count: u64, one: &str, many: &str| match count {
            0 => None,
            1 => Some(one.to_owned()),
            _ => Some(format!("{many} ({count})")),
        };
        parts.extend(counted(
            self.targets_shown,
            "showed the target of a link whose text is not its target",
            "showed the targets of links whose text is not their target",
        ));
        parts.extend(counted(
            self.links_closed,
            "closed a link left open at the end",
            "closed links left open at the end",
        ));
        parts.extend(counted(
            self.styles_reset,
            "reset a style left on at the end",
            "reset styles left on at the end",
        ));
        Some(format!("text-inspect: filter {}", parts.join("; ")))
    }
}

/// The parsed command line of `filter`.
struct Args {
    direction: Direction,
    allow: Allow,
    one_line: bool,
    quiet: bool,
    paths: Vec<OsString>,
}

fn usage(message: impl Into<String>) -> (u8, String) {
    (2, message.into())
}

/// `None` for `--help`.
fn parse(args: impl Iterator<Item = OsString>) -> Result<Option<Args>, (u8, String)> {
    let args = split_option_values(args, |name| name == "--allow");
    let mut args = args.into_iter().peekable();
    let direction = match args.peek().and_then(|first| first.to_str()) {
        Some("--help" | "-h") => return Ok(None),
        None => {
            return Err(usage(
                "filter needs terminal-output or terminal-paste: text-inspect filter \
                 terminal-output [FILE...] (text-inspect help filter)",
            ));
        }
        Some("terminal-output") => Direction::Output,
        Some("terminal-paste") => Direction::Paste,
        Some(_) => {
            let first = args.peek().cloned().unwrap_or_default();
            return Err(usage(format!(
                "filter needs terminal-output or terminal-paste first, not {}{}",
                quote(&first),
                did_you_mean(
                    &first.to_string_lossy(),
                    ["terminal-output", "terminal-paste"]
                )
            )));
        }
    };
    args.next();
    let mut parsed = Args {
        direction,
        allow: Allow::default(),
        one_line: false,
        quiet: false,
        paths: Vec::new(),
    };
    let mut options = true;
    while let Some(arg) = args.next() {
        let flag = arg.to_str().filter(|_| options);
        match flag {
            Some("--") => options = false,
            Some("--help" | "-h") => return Ok(None),
            Some("--quiet" | "-q") => parsed.quiet = true,
            Some("--one-line") if direction == Direction::Paste => parsed.one_line = true,
            Some("--one-line") => {
                return Err(usage(
                    "--one-line applies to terminal-paste: terminal-output keeps line breaks",
                ));
            }
            Some("--allow") if direction == Direction::Output => {
                let value = args
                    .next()
                    .ok_or_else(|| usage("--allow requires a class: colour, links or progress"))?;
                for class in value.to_string_lossy().split(',') {
                    match class {
                        "colour" => parsed.allow.colour = true,
                        "links" => parsed.allow.links = true,
                        "progress" => parsed.allow.progress = true,
                        _ => {
                            return Err(usage(format!(
                                "--allow takes colour, links or progress, not {}{}",
                                quote(OsStr::new(class)),
                                did_you_mean(class, CLASSES)
                            )));
                        }
                    }
                }
            }
            Some("--allow") => {
                return Err(usage(
                    "--allow applies to terminal-output: terminal-paste lets no sequence through",
                ));
            }
            Some(name) if name.starts_with('-') && name != "-" => {
                let known: &[&str] = match direction {
                    Direction::Output => &["--allow", "--quiet", "--help"],
                    Direction::Paste => &["--one-line", "--quiet", "--help"],
                };
                return Err(usage(format!(
                    "unknown option {} for filter {}{} (options: {})",
                    quote(&arg),
                    direction.id(),
                    did_you_mean(name, known.iter().copied()),
                    known.join(", ")
                )));
            }
            _ => parsed.paths.push(arg),
        }
    }
    if parsed.paths.is_empty() {
        parsed.paths.push(OsString::from("-"));
    }
    if parsed.paths.iter().filter(|path| *path == "-").count() > 1 {
        return Err(usage("standard input can be read once"));
    }
    Ok(Some(parsed))
}

/// The bytes read at a time: a pipe's whole buffer on Linux.
const READ_BYTES: usize = 64 * 1024;

pub(crate) fn run(
    args: impl Iterator<Item = OsString>,
    stdout: &mut Stdout,
) -> Result<u8, (u8, String)> {
    let output_error =
        |error: io::Error| (2, format!("cannot write output ({})", io_words(&error)));
    let Some(args) = parse(args)? else {
        stdout.write_all(HELP.as_bytes()).map_err(output_error)?;
        return Ok(0);
    };
    let edition = select_edition(None).map_err(|error| (error.exit, error.message))?;
    let keep_breaks = args.direction == Direction::Paste && !args.one_line;
    let mut filter = Filter::new(args.direction, edition, args.allow, keep_breaks, 0);
    let mut buffer = vec![0u8; READ_BYTES];
    let mut out = Vec::with_capacity(READ_BYTES + READ_BYTES / 2);
    let mut failed = false;
    for path in &args.paths {
        let mut reader: Box<dyn Read> = if path == "-" {
            // With no file named, a run waiting on the terminal looks frozen.
            if io::IsTerminal::is_terminal(&io::stdin()) {
                crate::warn(
                    "text-inspect: filtering what you type: type or paste text, and press \
                     Ctrl+D at the start of a line to end; to filter a file, give its name",
                );
            }
            Box::new(io::stdin().lock())
        } else {
            match File::open(path) {
                Ok(file) => Box::new(file),
                Err(error) => {
                    crate::warn(format_args!(
                        "text-inspect: cannot read {} ({})",
                        quote(path),
                        io_words(&error)
                    ));
                    failed = true;
                    continue;
                }
            }
        };
        loop {
            let filtered = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => filter.feed(buffer.get(..n).unwrap_or_default(), &mut out),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    crate::warn(format_args!(
                        "text-inspect: cannot read {} ({})",
                        quote(path),
                        io_words(&error)
                    ));
                    failed = true;
                    break;
                }
            };
            stdout.write_all(filtered).map_err(output_error)?;
            stdout.flush().map_err(output_error)?;
            out.clear();
            if stdout.reader_left() {
                return Ok(2);
            }
        }
        filter.finish(&mut out);
        stdout.write_all(&out).map_err(output_error)?;
        stdout.flush().map_err(output_error)?;
        out.clear();
        if stdout.reader_left() {
            return Ok(2);
        }
    }
    if !args.quiet
        && let Some(summary) = filter.summary()
    {
        crate::warn(summary);
    }
    Ok(if failed {
        2
    } else {
        u8::from(filter.changed())
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic, clippy::indexing_slicing)]

    use super::*;
    use crate::terminal::SEQUENCE_BYTES;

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
            usize::try_from(self.next() % (n as u64)).unwrap_or(0)
        }
    }

    /// What the generator joins: plain text, and one or more of every kind both targets find,
    /// whole, unfinished and malformed. Every byte is written as an escape.
    const PIECES: &[&[u8]] = &[
        b"word",
        b" ",
        b"\n",
        b"\r\n",
        b"\t",
        b"\\",
        b"https://example.test/",
        b" <https://example.test/>",
        "\u{e9}t\u{e9}".as_bytes(),
        "\u{4e2d}\u{6587}".as_bytes(),
        "\u{1f600}".as_bytes(),
        "\u{5d0}".as_bytes(),
        "\u{200b}".as_bytes(),
        b"\r",
        b"\x00",
        b"\x03",
        b"\x04",
        b"\x07",
        b"\x08",
        b"\x0b",
        b"\x0e",
        b"\x0f",
        b"\x11",
        b"\x13",
        b"\x15",
        b"\x17",
        b"\x1a",
        b"\x1c",
        b"\x7f",
        "\u{85}".as_bytes(),
        "\u{9b}".as_bytes(),
        "\u{9d}".as_bytes(),
        "\u{202e}".as_bytes(),
        "\u{2066}".as_bytes(),
        "\u{200f}".as_bytes(),
        "\u{61c}".as_bytes(),
        b"\xff",
        b"\x9b",
        b"\xe2\x82",
        b"\xf0\x9f",
        b"\xc0\xaf",
        b"\xed\xa0\x80",
        b"\x1b",
        b"\x1b[",
        b"\x1b[31m",
        b"\x1b[0m",
        b"\x1b[m",
        b"\x1b[1;38;5;8m",
        b"\x1b[4:0m",
        b"\x1b[39m",
        b"\x1b[8m",
        b"\x1b[2J",
        b"\x1b[K",
        b"\x1b[2K",
        b"\x1b[1A",
        b"\x1b[A",
        b"\x1b[3B",
        b"\x1b[2E",
        b"\x1b[10G",
        b"\x1b[5D",
        b"\x1b[1;1H",
        b"\x1b[?1049h",
        b"\x1b[?1000h",
        b"\x1b[?25l",
        b"\x1b[6n",
        b"\x1b[c",
        b"\x1b[200~",
        b"\x1b[201~",
        b"\x1b[>4;2m",
        b"\x1b[>1u",
        b"\x1b[8;1;1t",
        b"\x1b(0",
        b"\x1b(B",
        b"\x1bc",
        b"\x1b=",
        b"\x1bZ",
        b"\x1b]0;title\x07",
        b"\x1b]2;t\x1b\\",
        b"\x1b]8;;https://example.test/\x1b\\",
        b"\x1b]8;;\x1b\\",
        b"\x1b]8;id=1;https://example.test/a;b\x07",
        b"\x1b]8;;\x07",
        "\x1b]8;;https://example.test/\u{e9}\x07".as_bytes(),
        b"\x1b]52;c;aGk=\x07",
        b"\x1b]9;note\x07",
        b"\x1b]11;?\x07",
        b"\x1b]4;1;rgb:00/00/00\x07",
        b"\x1bP$qm\x1b\\",
        b"\x1bPq#0\x1b\\",
        b"\x1b_Gf=24\x1b\\",
        b"\x1b]0;unterminated",
        b"\x1b[31",
        b"\x1b]",
        b"\x1bP",
        b"\x1b\x1b",
        b"\x1b[3\n1m",
        b"\x1b]0;\xff\x07",
    ];

    fn input(rng: &mut Rng) -> Vec<u8> {
        let mut bytes = Vec::new();
        for _ in 0..rng.below(14) {
            bytes.extend_from_slice(PIECES.get(rng.below(PIECES.len())).unwrap_or(&&b""[..]));
        }
        // Now and then a sequence that runs past the longest one read.
        if rng.below(40) == 0 {
            bytes.extend_from_slice(b"\x1b]0;");
            bytes.resize(bytes.len() + SEQUENCE_BYTES + rng.below(64), b'x');
            bytes.extend_from_slice(b"\x07tail");
        }
        bytes
    }

    /// A mode: the direction and what it keeps.
    #[derive(Clone, Copy, Debug)]
    struct Mode {
        direction: Direction,
        allow: Allow,
        keep_breaks: bool,
    }

    const fn output(colour: bool, links: bool, progress: bool) -> Mode {
        Mode {
            direction: Direction::Output,
            allow: Allow {
                colour,
                links,
                progress,
            },
            keep_breaks: false,
        }
    }

    const PASTE: Mode = Mode {
        direction: Direction::Paste,
        allow: Allow {
            colour: false,
            links: false,
            progress: false,
        },
        keep_breaks: true,
    };

    const MODES: [Mode; 7] = [
        output(false, false, false),
        output(true, false, false),
        output(false, true, false),
        output(false, false, true),
        output(true, true, true),
        PASTE,
        ONE_LINE,
    ];

    const ONE_LINE: Mode = Mode {
        direction: Direction::Paste,
        allow: Allow {
            colour: false,
            links: false,
            progress: false,
        },
        keep_breaks: false,
    };

    /// `bytes` filtered in reads of the given lengths, then the rest, with the filter after it.
    fn filtered(edition: Edition, mode: Mode, bytes: &[u8], reads: &[usize]) -> (Vec<u8>, Filter) {
        let mut filter = Filter::new(
            mode.direction,
            edition,
            mode.allow,
            mode.keep_breaks,
            usize::MAX,
        );
        let mut out = Vec::new();
        let mut buffer = Vec::new();
        let mut at = 0;
        for &len in reads {
            let end = (at + len).min(bytes.len());
            buffer.clear();
            out.extend_from_slice(filter.feed(bytes.get(at..end).unwrap_or_default(), &mut buffer));
            at = end;
        }
        buffer.clear();
        out.extend_from_slice(filter.feed(bytes.get(at..).unwrap_or_default(), &mut buffer));
        filter.finish(&mut out);
        (out, filter)
    }

    fn findings(check: &Check) -> Vec<(&'static str, std::ops::Range<usize>)> {
        check
            .findings
            .iter()
            .map(|finding| (finding.kind, finding.source.clone()))
            .collect()
    }

    /// Everything a filter's output must not hold in `mode`, where each output's own SGR state
    /// must end at the default.
    fn unsafe_output(edition: Edition, mode: Mode, out: &[u8]) -> Option<String> {
        let check = terminal::check(mode.direction, edition, out, usize::MAX);
        let mut style = Style::default();
        for finding in &check.findings {
            let bytes = out.get(finding.source.clone()).unwrap_or_default();
            let allowed = match finding.kind {
                "line-break" | "tab" => mode.keep_breaks,
                "colour" if mode.allow.colour => {
                    style.apply(
                        bytes
                            .get(2..bytes.len().saturating_sub(1))
                            .unwrap_or_default(),
                    );
                    true
                }
                "hyperlink" => mode.allow.links && link_target(bytes).is_some(),
                "lone-cr" | "backspace" => mode.allow.progress,
                "csi" => match motion(bytes) {
                    Some(Motion::EraseRight) => mode.allow.colour || mode.allow.progress,
                    Some(_) => mode.allow.progress,
                    None => false,
                },
                _ => false,
            };
            if !allowed {
                return Some(format!(
                    "{} at {:?}: {}",
                    finding.kind,
                    finding.source,
                    text_policy::escape(bytes)
                ));
            }
        }
        (!style.is_default()).then(|| "ends in a style left on".to_owned())
    }

    #[test]
    fn filter_agrees_with_target_reads_in_any_pieces_and_leaves_nothing_that_acts() {
        let Some(edition) = Edition::newest() else {
            return;
        };
        let mut rng = Rng(0x5EED_F117_E400_0001);
        for case in 0..1500 {
            let bytes = input(&mut rng);
            let shown = text_policy::escape(&bytes).to_string();
            // Replacements are written in the reports' notation.
            let mut rendered = Vec::new();
            render(&mut rendered, &bytes);
            assert_eq!(rendered, shown.as_bytes(), "{case}");
            for mode in MODES {
                let (out, filter) = filtered(edition, mode, &bytes, &[]);
                // Changed exactly when the output differs.
                assert_eq!(filter.changed(), out != bytes, "{case} {mode:?} {shown}");
                // The same output whatever the reads: split once at every byte for short
                // inputs, and byte by byte.
                let splits: Vec<usize> = if bytes.len() <= 160 {
                    (0..=bytes.len()).collect()
                } else {
                    (0..24).map(|_| rng.below(bytes.len() + 1)).collect()
                };
                for split in splits {
                    let (pieces, _) = filtered(edition, mode, &bytes, &[split]);
                    assert_eq!(pieces, out, "{case} {mode:?} split at {split}: {shown}");
                }
                if bytes.len() <= 400 {
                    let ones = vec![1; bytes.len()];
                    let (bytewise, _) = filtered(edition, mode, &bytes, &ones);
                    assert_eq!(bytewise, out, "{case} {mode:?} byte by byte: {shown}");
                }
                // Filtering again changes nothing.
                let (again, second) = filtered(edition, mode, &out, &[]);
                assert_eq!(again, out, "{case} {mode:?} twice: {shown}");
                assert!(!second.changed(), "{case} {mode:?} second pass: {shown}");
                // Nothing in the output acts but what the mode lets through.
                if let Some(problem) = unsafe_output(edition, mode, &out) {
                    panic!(
                        "{case} {mode:?} {shown} -> {}: {problem}",
                        text_policy::escape(&out)
                    );
                }
            }
            // With nothing let through, the filter replaces exactly what the target finds.
            for (direction, keep_breaks) in [
                (Direction::Output, false),
                (Direction::Paste, false),
                (Direction::Paste, true),
            ] {
                let mode = Mode {
                    direction,
                    allow: Allow::default(),
                    keep_breaks,
                };
                let split = rng.below(bytes.len() + 1);
                let (_, filter) = filtered(edition, mode, &bytes, &[split]);
                let target = terminal::check(direction, edition, &bytes, usize::MAX);
                let mut expected = findings(&target);
                expected
                    .retain(|(kind, _)| !(keep_breaks && matches!(*kind, "line-break" | "tab")));
                assert_eq!(
                    findings(&filter.replaced),
                    expected,
                    "{case} {direction:?} {shown}"
                );
            }
        }
    }

    #[test]
    fn every_kind_the_targets_find_is_replaced() {
        let Some(edition) = Edition::newest() else {
            return;
        };
        let mut seen = std::collections::BTreeSet::new();
        for piece in PIECES {
            for direction in [Direction::Output, Direction::Paste] {
                let target = terminal::check(direction, edition, piece, usize::MAX);
                let mode = Mode {
                    direction,
                    allow: Allow::default(),
                    keep_breaks: false,
                };
                let (out, filter) = filtered(edition, mode, piece, &[]);
                assert_eq!(
                    filter.replaced.total,
                    target.total,
                    "{direction:?} {}",
                    text_policy::escape(piece)
                );
                assert_eq!(target.total == 0, out == *piece);
                seen.extend(target.kinds.iter().map(|&(kind, _)| (direction.id(), kind)));
            }
        }
        // The pieces hold every kind either target names, so the property test above covers
        // them all.
        let output = [
            "clipboard",
            "query",
            "title",
            "notification",
            "hyperlink",
            "control-string",
            "osc",
            "mode",
            "charset",
            "conceal",
            "window",
            "csi",
            "escape",
            "escape-unfinished",
            "colour",
            "lone-cr",
            "backspace",
            "bell",
            "control",
            "c1-control",
            "bidi-control",
            "raw-csi-byte",
            "malformed-utf8",
        ];
        let paste = [
            "paste-end-marker",
            "clipboard",
            "title",
            "notification",
            "hyperlink",
            "osc",
            "csi",
            "escape",
            "escape-unfinished",
            "line-break",
            "interrupt",
            "quit",
            "suspend",
            "end-of-input",
            "erase",
            "tab",
            "flow-control",
            "control",
            "c1-control",
            "bidi-control",
            "raw-csi-byte",
            "malformed-utf8",
        ];
        for kind in output {
            assert!(seen.contains(&("terminal-output", kind)), "output {kind}");
        }
        for kind in paste {
            assert!(seen.contains(&("terminal-paste", kind)), "paste {kind}");
        }
    }

    /// `text` filtered in `mode`, as a string with ESC shown as `<ESC>` for reading.
    fn shown(edition: Edition, mode: Mode, text: &[u8]) -> (String, bool) {
        let (out, filter) = filtered(edition, mode, text, &[]);
        let out = String::from_utf8_lossy(&out).replace('\u{1b}', "<ESC>");
        (out, filter.changed())
    }

    #[test]
    fn replacements_use_the_reports_notation() {
        let Some(edition) = Edition::newest() else {
            return;
        };
        let plain = output(false, false, false);
        let cases: &[(&[u8], &str)] = &[
            (b"a\x1b[2Jb\n", "a\\u{001B}[2Jb\n"),
            (b"x\ry\r\n", "x\\u{000D}y\r\n"),
            (b"\x1b]0;t\x1b\\", "\\u{001B}]0;t\\u{001B}\\\\"),
            (b"\x0e\xff", "\\u{000E}\\xFF"),
            ("\u{202e}".as_bytes(), "\\u{202E}"),
            ("caf\u{e9} \u{4e2d}\t".as_bytes(), "caf\u{e9} \u{4e2d}\t"),
        ];
        for &(text, expected) in cases {
            let (out, changed) = shown(edition, plain, text);
            assert_eq!(out, expected);
            assert_eq!(changed, text != expected.as_bytes());
        }
        assert_eq!(
            shown(edition, PASTE, b"ls\x03\n\x1b[201~rm\t-r\r\n"),
            ("ls\\u{0003}\n\\u{001B}[201~rm\t-r\r\n".to_owned(), true)
        );
        assert_eq!(
            shown(edition, ONE_LINE, b"a\nb\tc\r\n"),
            ("a\\u{000A}b\\u{0009}c\\u{000D}\\u{000A}".to_owned(), true)
        );
    }

    #[test]
    fn colour_passes_ends_in_the_default_style_and_cannot_hide_a_replacement() {
        let Some(edition) = Edition::newest() else {
            return;
        };
        let colour = output(true, false, false);
        let cases: &[(&[u8], &str, bool)] = &[
            // Balanced colour, as ls, git and grep print it, passes unchanged.
            (
                b"\x1b[01;31m\x1b[Kred\x1b[m\x1b[K\n",
                "<ESC>[01;31m<ESC>[Kred<ESC>[m<ESC>[K\n",
                false,
            ),
            (b"\x1b[1;4mx\x1b[22;24m", "<ESC>[1;4mx<ESC>[22;24m", false),
            (
                b"\x1b[38;5;8mgrey\x1b[39m",
                "<ESC>[38;5;8mgrey<ESC>[39m",
                false,
            ),
            // Cut short, the stream gets a reset.
            (b"\x1b[31mred", "<ESC>[31mred<ESC>[m", true),
            // Conceal is replaced, and so is what it would hide behind a colour left on.
            (b"\x1b[8msecret", "\\u{001B}[8msecret", true),
            (
                b"\x1b[30;40m\x1b[2Jx",
                "<ESC>[30;40m<ESC>[m\\u{001B}[2Jx",
                true,
            ),
        ];
        for &(text, expected, changed) in cases {
            assert_eq!(
                shown(edition, colour, text),
                (expected.to_owned(), changed),
                "{}",
                text_policy::escape(text)
            );
        }
    }

    #[test]
    fn links_show_a_target_their_text_does_not_name() {
        let Some(edition) = Edition::newest() else {
            return;
        };
        let links = output(false, true, false);
        let open = "<ESC>]8;;https://example.test/<ESC>\\";
        let close = "<ESC>]8;;<ESC>\\";
        let cases: &[(&[u8], String, bool)] = &[
            (
                b"\x1b]8;;https://example.test/\x1b\\https://example.test/\x1b]8;;\x1b\\",
                format!("{open}https://example.test/{close}"),
                false,
            ),
            (
                b"\x1b]8;;https://example.test/\x1b\\click\x1b]8;;\x1b\\",
                format!("{open}click <https://example.test/>{close}"),
                true,
            ),
            (
                b"\x1b]8;;https://example.test/\x1b\\left open",
                format!("{open}left open <https://example.test/>{close}"),
                true,
            ),
        ];
        for (text, expected, changed) in cases {
            assert_eq!(
                shown(edition, links, text),
                (expected.clone(), *changed),
                "{}",
                text_policy::escape(text)
            );
        }
        // A target that is not printable ASCII is not let through.
        let (out, changed) = shown(
            edition,
            links,
            "\x1b]8;;https://example.test/\u{e9}\x1b\\x".as_bytes(),
        );
        assert!(changed && !out.contains("<ESC>"), "{out}");
    }

    #[test]
    fn progress_moves_stay_within_the_lines_the_output_wrote() {
        let Some(edition) = Edition::newest() else {
            return;
        };
        let progress = output(false, false, true);
        let cases: &[(&[u8], &str, bool)] = &[
            (b"10%\r20%\r\x1b[K30%\n", "10%\r20%\r<ESC>[K30%\n", false),
            (
                b"a\nb\n\x1b[2A\x1b[2Kc\x1b[1B",
                "a\nb\n<ESC>[2A<ESC>[2Kc<ESC>[1B",
                false,
            ),
            (b"|\x08/\x08-", "|\x08/\x08-", false),
            // Above the first line it wrote, or below the lowest, is out of reach.
            (b"a\n\x1b[2A", "a\n\\u{001B}[2A", true),
            (b"\x1b[B", "\\u{001B}[B", true),
            (b"\x1b[1;1H\x1b[J", "\\u{001B}[1;1H\\u{001B}[J", true),
        ];
        for &(text, expected, changed) in cases {
            assert_eq!(
                shown(edition, progress, text),
                (expected.to_owned(), changed),
                "{}",
                text_policy::escape(text)
            );
        }
    }

    #[test]
    fn the_summary_counts_by_kind() {
        let Some(edition) = Edition::newest() else {
            return;
        };
        let (_, filter) = filtered(
            edition,
            output(true, false, false),
            b"\x1b[?1049h\x1b[6n\x1b[?1000h\rx\x1b[31m",
            &[],
        );
        assert_eq!(
            filter.summary().as_deref(),
            Some(
                "text-inspect: filter replaced query 1, mode 2, lone-cr 1; reset a style left on \
                 at the end"
            )
        );
        let (_, clean) = filtered(edition, output(false, false, false), b"plain\n", &[]);
        assert_eq!(clean.summary(), None);
    }

    #[test]
    fn options_are_checked_against_the_direction() {
        let parse = |words: &[&str]| parse(words.iter().map(OsString::from));
        let error = |words: &[&str]| match parse(words) {
            Err((2, message)) => message,
            _ => String::new(),
        };
        assert!(error(&[]).contains("terminal-output or terminal-paste"));
        assert!(matches!(parse(&["--help"]), Ok(None)));
        assert!(matches!(parse(&["terminal-output", "-h"]), Ok(None)));
        let Ok(Some(args)) = parse(&[
            "terminal-output",
            "--allow=colour,links",
            "--allow",
            "progress",
            "a",
        ]) else {
            panic!("allow");
        };
        assert_eq!(
            args.allow,
            Allow {
                colour: true,
                links: true,
                progress: true
            }
        );
        assert_eq!(args.paths, vec![OsString::from("a")]);
        assert!(error(&["terminal-output", "--allow", "color"]).contains("did you mean colour?"));
        assert!(error(&["terminal-paste", "--allow", "colour"]).contains("terminal-output"));
        assert!(error(&["terminal-output", "--one-line"]).contains("terminal-paste"));
        assert!(error(&["terminal-outptu"]).contains("did you mean terminal-output?"));
        assert!(error(&["terminal-paste", "--quite"]).contains("did you mean --quiet?"));
        assert!(error(&["terminal-paste", "-", "-"]).contains("once"));
    }
}
