//! `target terminal-output` and `target terminal-paste`: what the bytes of a text can do to a
//! terminal when a program prints them, such as a log, and when a person pastes them at a prompt.
//!
//! Each finding says in plain words what can happen, with the terminal terms in its detail.
//! Escape sequences are read as bounded families (CSI, OSC title, OSC 8 hyperlink, OSC 52
//! clipboard, other OSC, other, unfinished) without emulating a terminal or guessing its
//! settings.

use std::ops::Range;

use text_policy::{Class, Edition};

use super::Status;

/// The version of these checks: what they find and how they rank it.
pub(super) const RULES_VERSION: u32 = 2;

/// The longest escape sequence read; a longer one is reported as unfinished.
const SEQUENCE_BYTES: usize = 4096;

/// Which way the text travels.
#[derive(Clone, Copy, PartialEq, Eq)]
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
    /// Lower is more serious.
    rank: u8,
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
    ranks: Vec<u8>,
    worst_rank: u8,
    cap: usize,
}

impl Check {
    const fn new(cap: usize) -> Self {
        Self {
            status: Status::Pass,
            findings: Vec::new(),
            total: 0,
            kinds: Vec::new(),
            worst: None,
            ranks: Vec::new(),
            worst_rank: u8::MAX,
            cap,
        }
    }

    fn push(&mut self, finding: Finding) {
        self.total += 1;
        match self
            .kinds
            .iter()
            .position(|(kind, _)| *kind == finding.kind)
        {
            Some(index) => {
                if let Some((_, count)) = self.kinds.get_mut(index) {
                    *count += 1;
                }
            }
            None => {
                // Kept in rank order, then in order found.
                let at = self.ranks.partition_point(|&rank| rank <= finding.rank);
                self.ranks.insert(at, finding.rank);
                self.kinds.insert(at, (finding.kind, 1));
            }
        }
        if finding.rank < self.worst_rank {
            self.worst_rank = finding.rank;
            self.worst = Some((finding.kind, finding.source.clone()));
        }
        if self.status == Status::Pass {
            self.status = Status::Attention;
        }
        if self.findings.len() < self.cap {
            self.findings.push(finding);
        }
    }
}

pub(super) fn check(direction: Direction, edition: Edition, bytes: &[u8], cap: usize) -> Check {
    let mut check = Check::new(cap);
    let mut base = 0;
    for chunk in bytes.utf8_chunks() {
        let valid = chunk.valid();
        let mut chars = valid.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            let at = base + i;
            let rest = bytes.get(at..).unwrap_or_default();
            if c == '\x1b' {
                let sequence = escape_sequence(rest);
                let end = at + sequence.len;
                check.push(escape_finding(direction, &sequence, at..end));
                // Skip the scalars the sequence holds, within this valid chunk.
                while chars.peek().is_some_and(|&(j, _)| base + j < end) {
                    chars.next();
                }
                continue;
            }
            if c == '\r' && rest.get(1) == Some(&b'\n') {
                chars.next();
                if direction == Direction::Paste {
                    check.push(line_break(at..at + 2, at + 2 == bytes.len()));
                }
                continue;
            }
            let end = at + c.len_utf8();
            if let Some(finding) =
                scalar_finding(direction, edition, c, at..end, end == bytes.len())
            {
                check.push(finding);
            }
        }
        let start = base + valid.len();
        let invalid = chunk.invalid();
        for (i, &b) in invalid.iter().enumerate() {
            if b == 0x9B {
                check.push(Finding {
                    kind: "raw-csi-byte",
                    source: start + i..start + i + 1,
                    message: "A terminal in 8-bit mode can read this byte as the start of a \
                              control sequence.",
                    detail: "byte 9B is C1 CSI in 8-bit control mode",
                    complete: None,
                    rank: 2,
                });
            }
        }
        if !invalid.is_empty() {
            check.push(Finding {
                kind: "malformed-utf8",
                source: start..start + invalid.len(),
                message: "These bytes are not valid UTF-8: a terminal may show replacement \
                          characters or act on them as controls.",
                detail: "malformed UTF-8",
                complete: None,
                rank: 7,
            });
            check.status = Status::Invalid;
        }
        base = start + invalid.len();
    }
    check
}

fn line_break(source: Range<usize>, last: bool) -> Finding {
    Finding {
        kind: "line-break",
        source,
        message: if last {
            "The text ends with a line break: pasted at a shell prompt, it runs the last line as \
             soon as it is pasted, before you can read or edit it; copy the text without it to \
             look first."
        } else {
            "A line break: pasted at a shell prompt, it runs the line before it."
        },
        detail: "LF or CR submits the line at an unbracketed prompt; an editor that recognizes \
                 the paste inserts it instead",
        complete: None,
        rank: 3,
    }
}

/// What one scalar outside an escape sequence can do.
fn scalar_finding(
    direction: Direction,
    edition: Edition,
    c: char,
    source: Range<usize>,
    last: bool,
) -> Option<Finding> {
    let paste = direction == Direction::Paste;
    let (kind, rank, message, detail) = match c {
        '\n' | '\r' if paste => return Some(line_break(source, last)),
        '\n' | '\t' if !paste => return None,
        '\r' => (
            "lone-cr",
            3,
            "Returns to the start of the line, so the text after it is printed over what came \
             before.",
            "CR without LF",
        ),
        '\x08' if !paste => (
            "backspace",
            3,
            "Moves back one character, so the next character is printed over the previous one.",
            "BS (backspace)",
        ),
        '\x03' if paste => (
            "interrupt",
            1,
            "Ctrl+C: interrupts the program reading the paste, and the lines after it can reach \
             the shell.",
            "If the byte reaches a tty with its usual VINTR assignment and ISIG enabled, the tty \
             sends SIGINT to the foreground process group. Unless NOFLSH is set, the tty can \
             flush queued input, including an unread opening paste marker.",
        ),
        '\x1c' if paste => (
            "quit",
            1,
            "Ctrl+\\: quits the program reading the paste, and the lines after it can reach the \
             shell.",
            "VQUIT with ISIG: the tty sends SIGQUIT to the foreground process group",
        ),
        '\x1a' if paste => (
            "suspend",
            1,
            "Ctrl+Z: suspends the program reading the paste, and the lines after it can reach \
             the shell.",
            "VSUSP with ISIG: the tty sends SIGTSTP to the foreground process group",
        ),
        '\x04' if paste => (
            "end-of-input",
            2,
            "Ctrl+D: can end the input of the program reading the paste.",
            "VEOF in canonical mode delivers pending input, or end of file on an empty line",
        ),
        '\x08' | '\x7f' | '\x15' | '\x17' if paste => (
            "erase",
            4,
            "Erases typed text in the program reading the paste, so what runs can differ from \
             what you see.",
            "VERASE, VKILL or VWERASE in a line-buffered tty, or an editor's erase binding",
        ),
        '\t' => (
            "tab",
            5,
            "A tab: a shell may complete a word here, inserting text you did not paste.",
            "TAB is bound to completion in most line editors",
        ),
        '\x11' | '\x13' if paste => (
            "flow-control",
            5,
            "Ctrl+S or Ctrl+Q: can freeze or resume the terminal's output.",
            "IXON software flow control: VSTOP and VSTART",
        ),
        '\x07' if !paste => ("bell", 5, "Rings the terminal bell.", "BEL"),
        '\0'..='\x1f' | '\x7f' => (
            "control",
            6,
            if paste {
                "A control character: the program reading the paste may act on it as a key."
            } else {
                "A control character a terminal or log viewer may act on or hide."
            },
            "C0 control",
        ),
        '\u{0080}'..='\u{009f}' => (
            "c1-control",
            if paste { 6 } else { 4 },
            "A C1 control character: a terminal can act on it like an escape sequence.",
            "C1 control U+0080..U+009F; a terminal in 8-bit control mode interprets it",
        ),
        _ if edition.classes(c).contains(Class::BidiControl) => (
            "bidi-control",
            6,
            "Can make the displayed order of the text differ from its stored order.",
            "Bidi_Control: a renderer with bidirectional text enabled reorders adjacent text",
        ),
        _ => return None,
    };
    Some(Finding {
        kind,
        source,
        message,
        detail,
        complete: None,
        rank,
    })
}

/// An escape sequence: its family, its length in bytes and whether it ended.
struct Sequence {
    family: Family,
    len: usize,
    complete: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Csi,
    /// CSI 201 ~, the end of a bracketed paste.
    PasteEnd,
    Title,
    Hyperlink,
    Clipboard,
    Osc,
    Other,
}

/// Read the escape sequence that starts `bytes` (with ESC), within [`SEQUENCE_BYTES`].
fn escape_sequence(bytes: &[u8]) -> Sequence {
    let window = bytes.get(..SEQUENCE_BYTES).unwrap_or(bytes);
    let unfinished = |family| Sequence {
        family,
        len: window.len(),
        complete: false,
    };
    let complete = |family, len| Sequence {
        family,
        len,
        complete: true,
    };
    match window.get(1) {
        None => unfinished(Family::Other),
        Some(b'[') => {
            // Parameters, then intermediates, then one final byte.
            let mut i = 2;
            while window.get(i).is_some_and(|b| (0x30..=0x3f).contains(b)) {
                i += 1;
            }
            while window.get(i).is_some_and(|b| (0x20..=0x2f).contains(b)) {
                i += 1;
            }
            match window.get(i) {
                Some(b) if (0x40..=0x7e).contains(b) => {
                    if window.get(..=i) == Some(b"\x1b[201~") {
                        complete(Family::PasteEnd, i + 1)
                    } else {
                        complete(Family::Csi, i + 1)
                    }
                }
                Some(_) => Sequence {
                    family: Family::Csi,
                    len: i,
                    complete: false,
                },
                None => unfinished(Family::Csi),
            }
        }
        Some(b']') => {
            let digits = window
                .get(2..)
                .unwrap_or_default()
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            let family = match window.get(2..2 + digits) {
                Some(b"0" | b"1" | b"2") => Family::Title,
                Some(b"8") => Family::Hyperlink,
                Some(b"52") => Family::Clipboard,
                _ => Family::Osc,
            };
            // Ended by BEL or by ST, ESC backslash.
            let end = (2..window.len()).find_map(|i| match window.get(i) {
                Some(0x07) => Some(i + 1),
                Some(0x1b) if window.get(i + 1) == Some(&b'\\') => Some(i + 2),
                _ => None,
            });
            end.map_or_else(|| unfinished(family), |len| complete(family, len))
        }
        Some(_) => {
            // ESC, intermediates, one final byte, as in ESC ( B or ESC c.
            let mut i = 1;
            while window.get(i).is_some_and(|b| (0x20..=0x2f).contains(b)) {
                i += 1;
            }
            match window.get(i) {
                Some(b) if (0x30..=0x7e).contains(b) => complete(Family::Other, i + 1),
                Some(_) => Sequence {
                    family: Family::Other,
                    len: i,
                    complete: false,
                },
                None => unfinished(Family::Other),
            }
        }
    }
}

fn escape_finding(direction: Direction, sequence: &Sequence, source: Range<usize>) -> Finding {
    let paste = direction == Direction::Paste;
    let (kind, rank, message, detail) = if !sequence.complete {
        (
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
        )
    } else {
        match sequence.family {
            Family::PasteEnd if paste => (
                "paste-end-marker",
                0,
                "Ends a bracketed paste early, so the shell treats the rest as typed input.",
                "CSI 201 ~, the bracketed-paste end marker",
            ),
            Family::Clipboard => (
                "clipboard",
                0,
                "Can set or read your clipboard when it reaches a terminal.",
                "OSC 52 clipboard access",
            ),
            Family::Title => (
                "title",
                1,
                "Changes the terminal window's title when it reaches a terminal.",
                "OSC 0, 1 or 2 window title",
            ),
            Family::Hyperlink => (
                "hyperlink",
                1,
                "Turns text into a link, which can point somewhere other than the text shows.",
                "OSC 8 hyperlink",
            ),
            Family::Osc => (
                "osc",
                1,
                "Sends a command to the terminal.",
                "OSC operating system command",
            ),
            Family::Csi | Family::PasteEnd => (
                "csi",
                2,
                if paste {
                    "An escape sequence: the program reading the paste may take it as a key \
                     press, such as an arrow key."
                } else {
                    "Moves the cursor, changes colours or erases part of the screen when printed \
                     to a terminal."
                },
                "CSI control sequence",
            ),
            Family::Other => (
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
        }
    };
    Finding {
        kind,
        source,
        message,
        detail,
        complete: Some(sequence.complete),
        rank,
    }
}
