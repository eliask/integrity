//! `target terminal-output` and `target terminal-paste`: what the bytes of a text can do to a
//! terminal when a program prints them, such as a log, and when a person pastes them at a prompt.
//! `filter` reads text with the same [`step`], so what a target finds is what a filter
//! replaces.
//!
//! Each finding says in plain words what can happen, with the terminal terms in its detail.
//! Escape sequences are read by the ECMA-48 grammar (CSI, OSC, DCS, APC, PM and SOS strings, and
//! two-byte escapes) and named by their family and final byte, without emulating a terminal or
//! guessing its settings.

use std::ops::Range;

use text_policy::{Class, Edition};

use super::Status;

/// The version of these checks: what they find and how they rank it.
pub(super) const RULES_VERSION: u32 = 3;

/// The longest escape sequence read; a longer one is reported as unfinished.
pub(super) const SEQUENCE_BYTES: usize = 4096;

/// Which way the text travels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Direction {
    /// Printed by a program, as a log is: LF, CRLF and TAB are ordinary.
    Output,
    /// Pasted at a prompt: every line break can run a command.
    Paste,
}

impl Direction {
    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Output => "terminal-output",
            Self::Paste => "terminal-paste",
        }
    }
}

/// What a piece of text can do. Which kinds a direction finds is decided by [`step`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Clipboard,
    PasteEnd,
    Query,
    Title,
    Notification,
    Hyperlink,
    ControlString,
    Osc,
    Mode,
    Charset,
    Conceal,
    Window,
    Csi,
    Escape,
    Unfinished,
    Colour,
    LineBreak,
    LoneCr,
    Backspace,
    Bell,
    Interrupt,
    Quit,
    Suspend,
    EndOfInput,
    Erase,
    Tab,
    FlowControl,
    Control,
    C1,
    Bidi,
    /// A byte 0x9B inside malformed UTF-8; [`Check::record`] finds it within a `Malformed`.
    RawCsi,
    Malformed,
}

/// A kind as a report gives it: its ID, its rank (lower is more serious), what can happen in
/// plain words and the terminal terms behind it.
struct Described {
    id: &'static str,
    rank: u8,
    message: &'static str,
    detail: &'static str,
}

impl Kind {
    fn describe(self, direction: Direction, last: bool) -> Described {
        let paste = direction == Direction::Paste;
        let (id, rank, message, detail) = match self {
            Self::Clipboard => (
                "clipboard",
                0,
                "Can set or read your clipboard when it reaches a terminal.",
                "OSC 52 clipboard access",
            ),
            Self::PasteEnd => (
                "paste-end-marker",
                0,
                "Ends a bracketed paste early, so the shell treats the rest as typed input.",
                "CSI 201 ~, the bracketed-paste end marker",
            ),
            Self::Query => (
                "query",
                1,
                "Asks the terminal a question: the terminal types its answer into the input, as \
                 if you had typed it.",
                "a device, status, mode or setting request: CSI c, CSI n, CSI $ p, CSI > q, \
                 CSI ? u, DCS $ q, DCS + q, ESC Z, or an OSC colour request with ?",
            ),
            Self::Title => (
                "title",
                1,
                "Changes the terminal window's title when it reaches a terminal.",
                "OSC 0, 1 or 2 window title",
            ),
            Self::Notification => (
                "notification",
                1,
                "Shows a desktop notification, which can claim to come from any program.",
                "OSC 9, 99 or 777 notification",
            ),
            Self::Hyperlink => (
                "hyperlink",
                1,
                "Turns text into a link, which can point somewhere other than the text shows.",
                "OSC 8 hyperlink",
            ),
            Self::ControlString => (
                "control-string",
                1,
                "Sends a command or data to the terminal, such as an image, or a message for \
                 the terminal outside a multiplexer.",
                "DCS, APC, PM or SOS control string",
            ),
            Self::Osc => (
                "osc",
                1,
                "Sends a command to the terminal, such as one that changes its colours.",
                "OSC operating system command",
            ),
            Self::Mode => (
                "mode",
                2,
                "Switches a terminal mode, such as the alternate screen, mouse reporting or the \
                 keyboard protocol, which stays switched after the program ends.",
                "mode set or reset (CSI h, CSI l, CSI ? s, CSI ? r), scroll region (CSI r), \
                 keyboard protocol (CSI > u, CSI < u, CSI = u, CSI > m, CSI > n), cursor style \
                 (CSI SP q) or keypad mode (ESC =, ESC >)",
            ),
            Self::Charset => (
                "charset",
                2,
                "Switches the character set, so letters print as line-drawing symbols until it \
                 is switched back.",
                "SO or SI shift, a character set designation such as ESC ( 0, a single or \
                 locking shift, or a coding system switch (ESC %)",
            ),
            Self::Conceal => (
                "conceal",
                2,
                "Hides the text after it: the text takes up space but shows nothing.",
                "SGR 8 (conceal)",
            ),
            Self::Window => (
                "window",
                2,
                "Moves, resizes or reports on the terminal window; a report is typed into the \
                 input.",
                "CSI t window manipulation",
            ),
            Self::Csi => (
                "csi",
                2,
                if paste {
                    "An escape sequence: the program reading the paste may take it as a key \
                     press, such as an arrow key."
                } else {
                    "Moves the cursor or erases part of the screen, so later text can cover or \
                     remove what came before."
                },
                "CSI control sequence",
            ),
            Self::Escape => (
                "escape",
                2,
                if paste {
                    "An escape character: the program reading the paste may take it as a key \
                     press or command."
                } else {
                    "An escape sequence a terminal can act on when printed."
                },
                "ESC sequence of another family",
            ),
            Self::Unfinished => (
                "escape-unfinished",
                2,
                if paste {
                    "An unfinished escape sequence: the program reading the paste may swallow the \
                     text after it."
                } else {
                    "An unfinished escape sequence: the terminal may swallow the text printed after \
                     it."
                },
                "ESC sequence without its final byte or terminator within the text",
            ),
            Self::Colour => (
                "colour",
                5,
                "Changes the colour or style of the text after it; left on, it colours what \
                 follows, the prompt included.",
                "SGR (select graphic rendition)",
            ),
            Self::LineBreak => (
                "line-break",
                3,
                if last {
                    "The text ends with a line break: pasted at a shell prompt, it runs the last \
                     line as soon as it is pasted, before you can read or edit it; copy the text \
                     without it to look first."
                } else {
                    "A line break: pasted at a shell prompt, it runs the line before it."
                },
                "LF or CR submits the line at an unbracketed prompt; an editor that recognizes \
                 the paste inserts it instead",
            ),
            Self::LoneCr => (
                "lone-cr",
                3,
                "Returns to the start of the line, so the text after it is printed over what \
                 came before.",
                "CR without LF",
            ),
            Self::Backspace => (
                "backspace",
                3,
                "Moves back one character, so the next character is printed over the previous \
                 one.",
                "BS (backspace)",
            ),
            Self::Bell => ("bell", 5, "Rings the terminal bell.", "BEL"),
            Self::Interrupt => (
                "interrupt",
                1,
                "Ctrl+C: interrupts the program reading the paste, and the lines after it can \
                 reach the shell.",
                "If the byte reaches a tty with its usual VINTR assignment and ISIG enabled, the \
                 tty sends SIGINT to the foreground process group. Unless NOFLSH is set, the tty \
                 can flush queued input, including an unread opening paste marker.",
            ),
            Self::Quit => (
                "quit",
                1,
                "Ctrl+\\: quits the program reading the paste, and the lines after it can reach \
                 the shell.",
                "VQUIT with ISIG: the tty sends SIGQUIT to the foreground process group",
            ),
            Self::Suspend => (
                "suspend",
                1,
                "Ctrl+Z: suspends the program reading the paste, and the lines after it can \
                 reach the shell.",
                "VSUSP with ISIG: the tty sends SIGTSTP to the foreground process group",
            ),
            Self::EndOfInput => (
                "end-of-input",
                2,
                "Ctrl+D: can end the input of the program reading the paste.",
                "VEOF in canonical mode delivers pending input, or end of file on an empty line",
            ),
            Self::Erase => (
                "erase",
                4,
                "Erases typed text in the program reading the paste, so what runs can differ \
                 from what you see.",
                "VERASE, VKILL or VWERASE in a line-buffered tty, or an editor's erase binding",
            ),
            Self::Tab => (
                "tab",
                5,
                "A tab: a shell may complete a word here, inserting text you did not paste.",
                "TAB is bound to completion in most line editors",
            ),
            Self::FlowControl => (
                "flow-control",
                5,
                "Ctrl+S or Ctrl+Q: can freeze or resume the terminal's output.",
                "IXON software flow control: VSTOP and VSTART",
            ),
            Self::Control => (
                "control",
                6,
                if paste {
                    "A control character: the program reading the paste may act on it as a key."
                } else {
                    "A control character a terminal or log viewer may act on or hide."
                },
                "C0 control",
            ),
            Self::C1 => (
                "c1-control",
                if paste { 6 } else { 4 },
                "A C1 control character: a terminal can act on it like an escape sequence.",
                "C1 control U+0080..U+009F; a terminal in 8-bit control mode interprets it",
            ),
            Self::Bidi => (
                "bidi-control",
                6,
                "Can make the displayed order of the text differ from its stored order.",
                "Bidi_Control: a renderer with bidirectional text enabled reorders adjacent text",
            ),
            Self::RawCsi => (
                "raw-csi-byte",
                2,
                "A terminal in 8-bit mode can read this byte as the start of a control sequence.",
                "byte 9B is C1 CSI in 8-bit control mode",
            ),
            Self::Malformed => (
                "malformed-utf8",
                7,
                "These bytes are not valid UTF-8: a terminal may show replacement characters or \
                 act on them as controls.",
                "malformed UTF-8",
            ),
        };
        Described {
            id,
            rank,
            message,
            detail,
        }
    }
}

/// One thing the text can do.
pub(super) struct Finding {
    /// What it is, such as `line-break` or `clipboard`.
    pub(super) kind: &'static str,
    pub(super) source: Range<usize>,
    /// What can happen, in plain words.
    pub(super) message: &'static str,
    /// The terminal terms behind it.
    pub(super) detail: &'static str,
    /// For an escape sequence, whether it ended within the text.
    pub(super) complete: Option<bool>,
}

/// The findings of one check: the first `cap` by position, a count of each kind, and the most
/// serious finding, which the headline names.
pub(super) struct Check {
    pub(super) status: Status,
    pub(super) findings: Vec<Finding>,
    pub(super) total: u64,
    /// Each kind found and how often, most serious first.
    pub(super) kinds: Vec<(&'static str, u64)>,
    pub(super) worst: Option<(&'static str, Range<usize>)>,
    /// The kind of each entry of `kinds`, and its rank.
    seen: Vec<(Kind, u8)>,
    worst_rank: u8,
    cap: usize,
}

impl Check {
    pub(super) const fn new(cap: usize) -> Self {
        Self {
            status: Status::Pass,
            findings: Vec::new(),
            total: 0,
            kinds: Vec::new(),
            worst: None,
            seen: Vec::new(),
            worst_rank: u8::MAX,
            cap,
        }
    }

    /// Record `token`, read at byte `at`, whose own bytes are `bytes`: its finding, and for
    /// malformed UTF-8 first a finding for each byte 0x9B in it. `last` says the token ends the
    /// text, which a final line break's message names.
    pub(super) fn record(
        &mut self,
        direction: Direction,
        token: &Token,
        bytes: &[u8],
        at: usize,
        last: bool,
    ) {
        let end = at.saturating_add(token.len);
        if token.kind == Kind::Malformed {
            for (i, _) in bytes.iter().enumerate().filter(|&(_, &b)| b == 0x9B) {
                let byte = at.saturating_add(i);
                self.push(direction, Kind::RawCsi, byte..byte + 1, None, false);
            }
            self.push(direction, Kind::Malformed, at..end, None, false);
            self.status = Status::Invalid;
        } else {
            self.push(direction, token.kind, at..end, token.complete, last);
        }
    }

    fn push(
        &mut self,
        direction: Direction,
        kind: Kind,
        source: Range<usize>,
        complete: Option<bool>,
        last: bool,
    ) {
        let Described {
            id,
            rank,
            message,
            detail,
        } = kind.describe(direction, last);
        self.total += 1;
        match self.seen.iter().position(|&(seen, _)| seen == kind) {
            Some(index) => {
                if let Some((_, count)) = self.kinds.get_mut(index) {
                    *count += 1;
                }
            }
            None => {
                // Kept in rank order, then in order found.
                let at = self.seen.partition_point(|&(_, found)| found <= rank);
                self.seen.insert(at, (kind, rank));
                self.kinds.insert(at, (id, 1));
            }
        }
        if rank < self.worst_rank {
            self.worst_rank = rank;
            self.worst = Some((id, source.clone()));
        }
        if self.status == Status::Pass {
            self.status = Status::Attention;
        }
        if self.findings.len() < self.cap {
            self.findings.push(Finding {
                kind: id,
                source,
                message,
                detail,
                complete,
            });
        }
    }
}

pub(super) fn check(direction: Direction, edition: Edition, bytes: &[u8], cap: usize) -> Check {
    let mut check = Check::new(cap);
    let mut at = 0;
    while let Some(rest) = bytes.get(at..).filter(|rest| !rest.is_empty()) {
        match step(direction, edition, rest, true) {
            Step::Plain(len) => at += len,
            Step::Found(token) => {
                let end = at + token.len;
                let own = bytes.get(at..end).unwrap_or_default();
                check.record(direction, &token, own, at, end == bytes.len());
                at = end;
            }
            // Never at the end of the text.
            Step::More => break,
        }
    }
    check
}

/// Something the text can do, and how many bytes it takes.
pub(super) struct Token {
    pub(super) kind: Kind,
    pub(super) len: usize,
    /// For an escape sequence, whether it ended within the text.
    pub(super) complete: Option<bool>,
}

/// What the start of some text is.
pub(super) enum Step {
    /// This many bytes, at least one, that can do nothing in this direction.
    Plain(usize),
    Found(Token),
    /// The bytes end inside something whose kind or length depends on bytes not read yet.
    More,
}

/// Read the start of `bytes`, which `eof` says end the text. Short of the end, a sequence that
/// may continue past `bytes` gives [`Step::More`], and the same bytes with more after them give
/// the same step, so text read in pieces reads as it does whole.
pub(super) fn step(direction: Direction, edition: Edition, bytes: &[u8], eof: bool) -> Step {
    let paste = direction == Direction::Paste;
    let found = |kind, len| {
        Step::Found(Token {
            kind,
            len,
            complete: None,
        })
    };
    let Some(&first) = bytes.first() else {
        return Step::More;
    };
    match first {
        0x1B => match escape(direction, bytes, eof) {
            Some((kind, len, complete)) => Step::Found(Token {
                kind,
                len,
                complete: Some(complete),
            }),
            None => Step::More,
        },
        b'\r' => match bytes.get(1) {
            None if !eof => Step::More,
            Some(b'\n') if paste => found(Kind::LineBreak, 2),
            Some(b'\n') => Step::Plain(2),
            _ if paste => found(Kind::LineBreak, 1),
            _ => found(Kind::LoneCr, 1),
        },
        0x20..=0x7E => Step::Plain(plain_run(direction, edition, bytes)),
        b'\n' | b'\t' if !paste => Step::Plain(plain_run(direction, edition, bytes)),
        0x00..=0x1F | 0x7F => found(control_kind(direction, first), 1),
        _ => match decode(bytes) {
            Utf8::Truncated if !eof => Step::More,
            Utf8::Truncated => found(Kind::Malformed, bytes.len()),
            Utf8::Invalid(len) => found(Kind::Malformed, len),
            Utf8::Scalar(c, len) => match scalar_kind(edition, c) {
                Some(kind) => found(kind, len),
                None => Step::Plain(plain_run(direction, edition, bytes)),
            },
        },
    }
}

/// The length of the plain text that starts `bytes`: printable ASCII, scanned with the SIMD span
/// scanner, TAB and LF in output, and every other scalar that does nothing.
fn plain_run(direction: Direction, edition: Edition, bytes: &[u8]) -> usize {
    let tab_lf = direction == Direction::Output;
    let mut at = 0;
    loop {
        match bytes.get(at) {
            Some(&b) if b >= 0x80 => match decode(bytes.get(at..).unwrap_or_default()) {
                Utf8::Scalar(c, len) if scalar_kind(edition, c).is_none() => at += len,
                _ => return at,
            },
            Some(&b) if (0x20..=0x7E).contains(&b) || (tab_lf && (b == b'\t' || b == b'\n')) => {
                at += text_policy::printable_ascii_prefix(
                    bytes.get(at..).unwrap_or_default(),
                    tab_lf,
                );
            }
            _ => return at,
        }
    }
}

/// What a C0 control or DEL other than ESC and CR does, and in output other than TAB and LF.
const fn control_kind(direction: Direction, byte: u8) -> Kind {
    match direction {
        Direction::Paste => match byte {
            b'\n' => Kind::LineBreak,
            b'\t' => Kind::Tab,
            0x03 => Kind::Interrupt,
            0x1C => Kind::Quit,
            0x1A => Kind::Suspend,
            0x04 => Kind::EndOfInput,
            0x08 | 0x7F | 0x15 | 0x17 => Kind::Erase,
            0x11 | 0x13 => Kind::FlowControl,
            _ => Kind::Control,
        },
        Direction::Output => match byte {
            0x08 => Kind::Backspace,
            0x07 => Kind::Bell,
            0x0E | 0x0F => Kind::Charset,
            _ => Kind::Control,
        },
    }
}

/// What a scalar above U+007F does.
fn scalar_kind(edition: Edition, c: char) -> Option<Kind> {
    if text_policy::c1::is_c1(c) {
        Some(Kind::C1)
    } else if edition.classes(c).contains(Class::BidiControl) {
        Some(Kind::Bidi)
    } else {
        None
    }
}

/// The UTF-8 sequence that starts some bytes.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Utf8 {
    Scalar(char, usize),
    /// A maximal subpart of an ill-formed sequence, as `utf8_chunks` reports it: the lead byte
    /// and the continuation bytes it can take.
    Invalid(usize),
    /// The bytes end inside a sequence that can still be valid.
    Truncated,
}

pub(super) fn decode(bytes: &[u8]) -> Utf8 {
    let Some(&lead) = bytes.first() else {
        return Utf8::Truncated;
    };
    let (len, low, high) = match lead {
        0x00..=0x7F => return Utf8::Scalar(char::from(lead), 1),
        0xC2..=0xDF => (2, 0x80, 0xBF),
        0xE0 => (3, 0xA0, 0xBF),
        0xED => (3, 0x80, 0x9F),
        0xE1..=0xEF => (3, 0x80, 0xBF),
        0xF0 => (4, 0x90, 0xBF),
        0xF4 => (4, 0x80, 0x8F),
        0xF1..=0xF3 => (4, 0x80, 0xBF),
        _ => return Utf8::Invalid(1),
    };
    for i in 1..len {
        let (low, high) = if i == 1 { (low, high) } else { (0x80, 0xBF) };
        match bytes.get(i) {
            None => return Utf8::Truncated,
            Some(b) if (low..=high).contains(b) => {}
            Some(_) => return Utf8::Invalid(i),
        }
    }
    match bytes
        .get(..len)
        .and_then(|scalar| std::str::from_utf8(scalar).ok())
        .and_then(|scalar| scalar.chars().next())
    {
        Some(c) => Utf8::Scalar(c, len),
        None => Utf8::Invalid(1),
    }
}

/// The number of bytes at the start of `bytes` within `range`.
fn count(bytes: &[u8], range: std::ops::RangeInclusive<u8>) -> usize {
    bytes.iter().take_while(|b| range.contains(b)).count()
}

/// Where the control string that starts `bytes` ends: the end of its payload and of its
/// terminator, ST (ESC backslash) or, when `bel`, BEL.
fn string_end(bytes: &[u8], bel: bool) -> Option<(usize, usize)> {
    (2..bytes.len()).find_map(|i| match bytes.get(i) {
        Some(0x07) if bel => Some((i, i + 1)),
        Some(0x1B) if bytes.get(i + 1) == Some(&b'\\') => Some((i, i + 2)),
        _ => None,
    })
}

/// The kind, length and completeness of the escape sequence that starts `bytes` (with ESC),
/// within [`SEQUENCE_BYTES`], or `None` while it may still end in bytes not read yet.
fn escape(direction: Direction, bytes: &[u8], eof: bool) -> Option<(Kind, usize, bool)> {
    let window = bytes.get(..SEQUENCE_BYTES).unwrap_or(bytes);
    let open = || {
        (eof || window.len() == SEQUENCE_BYTES).then_some((Kind::Unfinished, window.len(), false))
    };
    let tail = |from: usize| window.get(from..).unwrap_or_default();
    match window.get(1) {
        None => open(),
        Some(b'[') => {
            // Parameters, then intermediates, then one final byte.
            let params = 2 + count(tail(2), 0x30..=0x3F);
            let end = params + count(tail(params), 0x20..=0x2F);
            match window.get(end) {
                Some(&last) if (0x40..=0x7E).contains(&last) => {
                    let kind = csi_kind(
                        direction,
                        window.get(2..params).unwrap_or_default(),
                        window.get(params..end).unwrap_or_default(),
                        last,
                    );
                    Some((kind, end + 1, true))
                }
                Some(_) => Some((Kind::Unfinished, end, false)),
                None => open(),
            }
        }
        Some(b']') => match string_end(window, true) {
            Some((payload, len)) => Some((
                osc_kind(direction, window.get(2..payload).unwrap_or_default()),
                len,
                true,
            )),
            None => open(),
        },
        Some(&intro @ (b'P' | b'X' | b'^' | b'_')) => match string_end(window, false) {
            Some((_, len)) => {
                let kind = match direction {
                    Direction::Paste => Kind::Escape,
                    Direction::Output
                        if intro == b'P' && matches!(window.get(2..4), Some(b"$q" | b"+q")) =>
                    {
                        Kind::Query
                    }
                    Direction::Output => Kind::ControlString,
                };
                Some((kind, len, true))
            }
            None => open(),
        },
        Some(_) => {
            // ESC, intermediates, one final byte, as in ESC ( B or ESC c.
            let end = 1 + count(tail(1), 0x20..=0x2F);
            match window.get(end) {
                Some(&last) if (0x30..=0x7E).contains(&last) => Some((
                    escape_kind(direction, window.get(1..end).unwrap_or_default(), last),
                    end + 1,
                    true,
                )),
                Some(_) => Some((Kind::Unfinished, end, false)),
                None => open(),
            }
        }
    }
}

/// What a complete CSI sequence does, by its parameters, intermediates and final byte.
fn csi_kind(direction: Direction, params: &[u8], intermediates: &[u8], last: u8) -> Kind {
    if direction == Direction::Paste {
        return if params == b"201" && intermediates.is_empty() && last == b'~' {
            Kind::PasteEnd
        } else {
            Kind::Csi
        };
    }
    let private = params
        .first()
        .copied()
        .filter(|b| (0x3C..=0x3F).contains(b));
    match (private, intermediates, last) {
        (None, [], b'm')
            if params
                .iter()
                .all(|&b| b.is_ascii_digit() || b == b';' || b == b':') =>
        {
            if sgr(params).any(|(code, _)| code == 8) {
                Kind::Conceal
            } else {
                Kind::Colour
            }
        }
        (_, [], b'h' | b'l')
        | (None, [], b'r')
        | (Some(b'?'), [], b'r' | b's')
        | (Some(b'<' | b'=' | b'>'), [], b'u')
        | (Some(b'>'), [], b'm' | b'n')
        | (None, [b' '], b'q') => Kind::Mode,
        (None | Some(b'>' | b'='), [], b'c')
        | (None | Some(b'?'), [], b'n')
        | (_, [b'$'], b'p')
        | (Some(b'>'), [], b'q')
        | (Some(b'?'), [], b'u') => Kind::Query,
        (None, [], b't') => Kind::Window,
        _ => Kind::Csi,
    }
}

/// The attributes of SGR parameters `params` (digits, `;` and `:` only), each with its first
/// subparameter: `4:3` is (4, Some(3)). The arguments of an extended colour (38, 48 or 58
/// followed by `;5;N` or `;2;R;G;B`) are skipped, so `38;5;8` is one colour, not conceal.
pub(super) fn sgr(params: &[u8]) -> impl Iterator<Item = (u32, Option<u32>)> + '_ {
    let number = |digits: &[u8]| {
        digits.iter().fold(0u32, |n, &digit| {
            n.saturating_mul(10)
                .saturating_add(u32::from(digit.wrapping_sub(b'0')))
        })
    };
    let mut fields = params.split(|&b| b == b';');
    std::iter::from_fn(move || {
        let field = fields.next()?;
        let mut parts = field.split(|&b| b == b':');
        let code = number(parts.next().unwrap_or_default());
        let sub = parts.next().map(number);
        if matches!(code, 38 | 48 | 58) && sub.is_none() {
            let skip = match fields.next().map(number) {
                Some(5) => 1,
                Some(2) => 3,
                _ => 0,
            };
            for _ in 0..skip {
                fields.next();
            }
        }
        Some((code, sub))
    })
}

/// What a complete OSC sequence does, by its number and, for a colour, a `?` request.
fn osc_kind(direction: Direction, payload: &[u8]) -> Kind {
    let digits = count(payload, b'0'..=b'9');
    let number = payload.get(..digits).unwrap_or_default();
    let asks = || {
        payload
            .split(|&b| b == b';')
            .skip(1)
            .any(|field| field == b"?")
    };
    match number {
        b"52" => Kind::Clipboard,
        b"0" | b"1" | b"2" => Kind::Title,
        b"8" => Kind::Hyperlink,
        b"9" | b"99" | b"777" => Kind::Notification,
        b"4" | b"5" | b"10" | b"11" | b"12" | b"13" | b"14" | b"15" | b"16" | b"17" | b"18"
        | b"19"
            if direction == Direction::Output && asks() =>
        {
            Kind::Query
        }
        _ => Kind::Osc,
    }
}

/// What a complete two-byte escape (ESC, intermediates, final byte) does.
fn escape_kind(direction: Direction, intermediates: &[u8], last: u8) -> Kind {
    if direction == Direction::Paste {
        return Kind::Escape;
    }
    match (intermediates.first(), last) {
        (Some(b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' | b'%'), _)
        | (None, b'N' | b'O' | b'n' | b'o' | b'|' | b'}' | b'~') => Kind::Charset,
        (None, b'=' | b'>') => Kind::Mode,
        (None, b'Z') => Kind::Query,
        _ => Kind::Escape,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kinds `check` finds in `text`, with their byte ranges.
    fn kinds(
        edition: Edition,
        direction: Direction,
        text: &[u8],
    ) -> Vec<(&'static str, Range<usize>)> {
        check(direction, edition, text, usize::MAX)
            .findings
            .into_iter()
            .map(|finding| (finding.kind, finding.source))
            .collect()
    }

    #[test]
    fn decode_matches_the_standard_library_on_short_inputs() {
        // Every one-byte input, every pair that starts at a byte where UTF-8's ranges change,
        // and longer inputs made of those bytes give the maximal subparts `utf8_chunks` gives.
        let edges: Vec<u8> = vec![
            0x00, 0x41, 0x7F, 0x80, 0x8F, 0x90, 0x9B, 0x9F, 0xA0, 0xBF, 0xC0, 0xC1, 0xC2, 0xDF,
            0xE0, 0xE1, 0xEC, 0xED, 0xEE, 0xEF, 0xF0, 0xF1, 0xF3, 0xF4, 0xF5, 0xFF,
        ];
        let mut inputs: Vec<Vec<u8>> = (0..=255u8).map(|b| vec![b]).collect();
        for &a in &edges {
            for b in 0..=255u8 {
                inputs.push(vec![a, b]);
            }
            for &b in &edges {
                for &c in &edges {
                    inputs.push(vec![a, b, c]);
                    for &d in &edges {
                        inputs.push(vec![a, b, c, d]);
                    }
                }
            }
        }
        for input in inputs {
            let mut ours = Vec::new();
            let mut at = 0;
            while let Some(rest) = input.get(at..).filter(|rest| !rest.is_empty()) {
                let (len, valid) = match decode(rest) {
                    Utf8::Scalar(_, len) => (len, true),
                    Utf8::Invalid(len) => (len, false),
                    Utf8::Truncated => (rest.len(), false),
                };
                if !valid {
                    ours.push(at..at + len);
                }
                at += len;
            }
            let mut theirs = Vec::new();
            let mut at = 0;
            for chunk in input.utf8_chunks() {
                at += chunk.valid().len();
                if !chunk.invalid().is_empty() {
                    theirs.push(at..at + chunk.invalid().len());
                }
                at += chunk.invalid().len();
            }
            assert_eq!(ours, theirs, "{input:02X?}");
        }
    }

    #[test]
    fn sequences_are_named_by_family_and_final_byte() {
        let Some(edition) = Edition::newest() else {
            return;
        };
        let kinds = |direction, text| kinds(edition, direction, text);
        let cases: &[(&[u8], &str)] = &[
            (b"\x1b[31m", "colour"),
            (b"\x1b[m", "colour"),
            (b"\x1b[38;5;8m", "colour"),
            (b"\x1b[38:5:8m", "colour"),
            (b"\x1b[1;8m", "conceal"),
            (b"\x1b[?1049h", "mode"),
            (b"\x1b[?1000h", "mode"),
            (b"\x1b[?2004l", "mode"),
            (b"\x1b[4h", "mode"),
            (b"\x1b[1;20r", "mode"),
            (b"\x1b[>1u", "mode"),
            (b"\x1b[<u", "mode"),
            (b"\x1b[>4;2m", "mode"),
            (b"\x1b[2 q", "mode"),
            (b"\x1b=", "mode"),
            (b"\x1b[c", "query"),
            (b"\x1b[>c", "query"),
            (b"\x1b[6n", "query"),
            (b"\x1b[?6n", "query"),
            (b"\x1b[?2004$p", "query"),
            (b"\x1b[>q", "query"),
            (b"\x1b[?u", "query"),
            (b"\x1bP$qm\x1b\\", "query"),
            (b"\x1bP+q544e\x1b\\", "query"),
            (b"\x1b]11;?\x07", "query"),
            (b"\x1bZ", "query"),
            (b"\x1b[8;100;100t", "window"),
            (b"\x1b[2J", "csi"),
            (b"\x1b[201~", "csi"),
            (b"\x1b(0", "charset"),
            (b"\x1b%@", "charset"),
            (b"\x0e", "charset"),
            (b"\x0f", "charset"),
            (b"\x1b]0;t\x07", "title"),
            (b"\x1b]8;;https://example.test/\x1b\\", "hyperlink"),
            (b"\x1b]52;c;aGk=\x07", "clipboard"),
            (b"\x1b]9;hi\x07", "notification"),
            (b"\x1b]777;notify;a;b\x07", "notification"),
            (b"\x1b]11;#000000\x07", "osc"),
            (b"\x1bPq#0;2;0;0;0\x1b\\", "control-string"),
            (b"\x1b_Gf=24;AAAA\x1b\\", "control-string"),
            (b"\x1b^pm\x1b\\", "control-string"),
            (b"\x1bXsos\x1b\\", "control-string"),
            (b"\x1bc", "escape"),
            (b"\x1b[31", "escape-unfinished"),
            (b"\x1b]0;t", "escape-unfinished"),
        ];
        for &(text, kind) in cases {
            assert_eq!(
                kinds(Direction::Output, text),
                vec![(kind, 0..text.len())],
                "{}",
                text_policy::escape(text)
            );
        }
        assert_eq!(
            kinds(Direction::Paste, b"\x1b[201~"),
            vec![("paste-end-marker", 0..6)]
        );
        assert_eq!(kinds(Direction::Paste, b"\x1b[?1049h"), vec![("csi", 0..8)]);
        assert_eq!(
            kinds(Direction::Paste, b"\x1bPq\x1b\\"),
            vec![("escape", 0..5)]
        );
        assert_eq!(kinds(Direction::Paste, b"\x0e"), vec![("control", 0..1)]);
    }
}
