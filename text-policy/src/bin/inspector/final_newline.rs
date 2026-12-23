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
    Extra(usize),
    /// The last line ends with something other than LF or CRLF.
    Unusual(char),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Finding {
    pub(super) kind: Kind,
    /// Where in the file, in its bytes: an empty range at its end for a missing ending.
    pub(super) span: Range<usize>,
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
                "the last line ends with U+{:04X} {}, not LF or CRLF",
                u32::from(scalar),
                super::names::name(edition, scalar)
            ),
        }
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
    // The line endings that end the file, each with its range and scalar; CRLF is one.
    let mut run: Vec<(Range<usize>, char)> = Vec::new();
    let mut at = 0;
    for (scalar, len) in decode(encoding, input) {
        let range = at..at + len;
        at += len;
        let merges = scalar == Some('\n')
            && run
                .last()
                .is_some_and(|(last, c)| *c == '\r' && last.end == range.start);
        if merges {
            if let Some(last) = run.last_mut() {
                *last = (last.0.start..range.end, '\n');
            }
        } else if let Some(scalar) = scalar.filter(|&s| ending(s).is_some()) {
            run.push((range, scalar));
        } else {
            run.clear();
        }
    }
    if input.is_empty() {
        return None;
    }
    let first = run.first().map(|(range, _)| range.start);
    let finding = |kind, span| Some(Finding { kind, span });
    match (run.last(), first) {
        (Some((range, scalar)), _) if ending(*scalar) == Some(false) => {
            finding(Kind::Unusual(*scalar), range.clone())
        }
        (Some(_), Some(start)) if mode == Mode::None => {
            finding(Kind::Extra(run.len()), start..input.len())
        }
        (Some(_), _) if run.len() > 1 => {
            let start = run.get(1).map_or(input.len(), |(range, _)| range.start);
            finding(Kind::Extra(run.len() - 1), start..input.len())
        }
        (None, _) if mode == Mode::One => finding(Kind::Missing, input.len()..input.len()),
        _ => None,
    }
}

/// Each scalar of `input` and its length in bytes; `None` for a malformed sequence.
fn decode(encoding: InputEncoding, input: &[u8]) -> Vec<(Option<char>, usize)> {
    match encoding {
        InputEncoding::Utf8 => {
            let mut items = Vec::new();
            for chunk in input.utf8_chunks() {
                items.extend(chunk.valid().chars().map(|c| (Some(c), c.len_utf8())));
                items.extend(chunk.invalid().iter().map(|_| (None, 1)));
            }
            items
        }
        InputEncoding::Utf16Le | InputEncoding::Utf16Be => {
            let units = input.chunks(2).map(|pair| match (pair, encoding) {
                ([a, b], InputEncoding::Utf16Le) => u16::from_le_bytes([*a, *b]),
                ([a, b], _) => u16::from_be_bytes([*a, *b]),
                _ => 0xDC00,
            });
            char::decode_utf16(units)
                .map(|decoded| match decoded {
                    Ok(c) => (Some(c), c.len_utf16() * 2),
                    Err(_) => (None, 2),
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn kind(mode: Mode, input: &str) -> Option<(Kind, Range<usize>)> {
        check(mode, InputEncoding::Utf8, input.as_bytes()).map(|f| (f.kind, f.span))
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
}
