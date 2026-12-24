//! What a policy check or a cleaning changed, in position order and plain words, and the
//! `clean` options that ask for a suggested cleaning.

use std::borrow::Cow;
use std::ops::Range;

use text_policy::Edition;
use text_policy::changes::{Change, Changes};
use text_policy::transform::{Operation, Selector};

use super::InputEncoding;

/// The longest stretch of escaped text a change line quotes before it shortens it.
const QUOTE_BYTES: usize = 60;

/// A change in words: `removed U+200B ZERO WIDTH SPACE`, `replaced U+00A0 NO-BREAK SPACE with
/// U+0020 SPACE`, or with quoted escaped text where a side holds more than one character.
pub(super) fn describe(edition: Edition, removed: &str, added: &str) -> String {
    let side = |text: &str| {
        // Runs of one character, each named once: `2 x U+0020 SPACE`.
        let mut runs: Vec<(char, usize)> = Vec::new();
        for c in text.chars() {
            match runs.last_mut() {
                Some((last, count)) if *last == c => *count += 1,
                _ => runs.push((c, 1)),
            }
        }
        let named = |&(c, count): &(char, usize)| {
            let name = text_policy::describe::scalar_label(edition, c).to_string();
            if count == 1 {
                name
            } else {
                format!("{count} x {name}")
            }
        };
        // A word reads best quoted, but spaces alone or at its ends do not show in quotes.
        let word = text.bytes().all(|b| (b' '..=b'~').contains(&b))
            && text.len() <= QUOTE_BYTES
            && !text.starts_with(' ')
            && !text.ends_with(' ')
            && !text.contains("  ");
        match runs.as_slice() {
            [run] => named(run),
            _ if word => format!("\"{text}\""),
            _ if runs.len() <= 4 => runs.iter().map(named).collect::<Vec<_>>().join(", "),
            _ => {
                let count = text.chars().count();
                let mut quoted = text_policy::escape(text.as_bytes()).to_string();
                if quoted.len() > QUOTE_BYTES {
                    let mut end = QUOTE_BYTES;
                    while !quoted.is_char_boundary(end) {
                        end -= 1;
                    }
                    quoted.truncate(end);
                    quoted.push_str("...");
                }
                format!("{count} characters \"{quoted}\"")
            }
        }
    };
    match (removed.is_empty(), added.is_empty()) {
        (false, true) => format!("removed {}", side(removed)),
        (true, false) => format!("added {}", side(added)),
        _ => format!("replaced {} with {}", side(removed), side(added)),
    }
}

/// Who made a change: each transform, as the user typed it (`labels`, in recipe order), then
/// each repair rule.
pub(super) fn makers(change: &Change<'_>, labels: &[String]) -> String {
    let mut ids: Vec<String> = change
        .operations()
        .filter_map(|index| labels.get(index).cloned())
        .collect();
    ids.extend(change.rules().map(|rule| rule.as_str().to_owned()));
    ids.join(", ")
}

/// The decoded text a policy check started from: `input` in `encoding`, without the
/// byte-order mark ingress consumed. `None` when it does not decode.
pub(super) fn decode(
    encoding: InputEncoding,
    input: &[u8],
    signature: Option<Range<usize>>,
) -> Option<Cow<'_, str>> {
    let body = input.get(signature.map_or(0, |range| range.end)..)?;
    match encoding {
        InputEncoding::Utf8 => std::str::from_utf8(body).ok().map(Cow::Borrowed),
        InputEncoding::Utf16Le | InputEncoding::Utf16Be => {
            let units = body.chunks_exact(2).map(|pair| match (encoding, pair) {
                (InputEncoding::Utf16Le, [a, b]) => u16::from_le_bytes([*a, *b]),
                (_, [a, b]) => u16::from_be_bytes([*a, *b]),
                _ => 0,
            });
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()
                .map(Cow::Owned)
        }
    }
}

/// Where UTF-8 byte `offset` of `decoded` is in `input`, the bytes it was decoded from after a
/// `signature` of that many bytes.
pub(super) fn input_offset(
    encoding: InputEncoding,
    signature: usize,
    decoded: &str,
    offset: usize,
) -> usize {
    let before = decoded.get(..offset).unwrap_or(decoded);
    signature
        + match encoding {
            InputEncoding::Utf8 => before.len(),
            InputEncoding::Utf16Le | InputEncoding::Utf16Be => before.encode_utf16().count() * 2,
        }
}

/// Where byte `offset` of a result is in the original those `changes` were made from: the start
/// of the change that made it, or the same place in the text no change touched.
pub(super) fn to_original(changes: &Changes<'_>, offset: usize) -> usize {
    let (mut original_end, mut output_end) = (0, 0);
    for change in changes.iter() {
        let (original, output) = (change.original_range(), change.output_range());
        if offset < output.start {
            break;
        }
        if offset < output.end {
            return original.start;
        }
        (original_end, output_end) = (original.end, output.end);
    }
    original_end + (offset - output_end)
}

/// The characters of a decoded input, each with where it starts in the input's units.
pub(super) fn located_chars(encoding: InputEncoding, input: &[u8]) -> Vec<(usize, char)> {
    match encoding {
        InputEncoding::Utf8 => String::from_utf8_lossy(input).char_indices().collect(),
        InputEncoding::Utf16Le | InputEncoding::Utf16Be => {
            let units = input.chunks_exact(2).map(|pair| match (encoding, pair) {
                (InputEncoding::Utf16Le, [a, b]) => u16::from_le_bytes([*a, *b]),
                (_, [a, b]) => u16::from_be_bytes([*a, *b]),
                _ => 0,
            });
            let mut at = 0;
            char::decode_utf16(units)
                .map(|c| {
                    let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
                    let start = at;
                    at += 2 * c.len_utf16();
                    (start, c)
                })
                .collect()
        }
    }
}

/// `operation` as the `clean` options that ask for it, such as `--replace U+0003=SPACE`.
pub(super) fn options(operation: &Operation) -> Vec<String> {
    match operation {
        Operation::Remove(selector) => vec!["--remove".to_owned(), selector.to_string()],
        Operation::Replace(selector, replacement) => {
            let with = match replacement.as_str() {
                " " => "SPACE".to_owned(),
                "\n" => "LF".to_owned(),
                scalars => scalars
                    .chars()
                    .map(|c| format!("U+{:04X}", u32::from(c)))
                    .collect::<Vec<_>>()
                    .join("+"),
            };
            vec!["--replace".to_owned(), format!("{selector}={with}")]
        }
        Operation::CollapseSpaces => vec!["--collapse-spaces".to_owned()],
        Operation::FoldWidth => vec!["--fold-width".to_owned()],
        Operation::Nfkc => vec!["--nfkc".to_owned()],
        Operation::AsciiPunctuation => vec!["--ascii-punctuation".to_owned()],
        _ => Vec::new(),
    }
}

/// `words` as one shell command line that a terminal shows safely: each word bare when it is
/// plain, in single quotes when it holds only printable ASCII, and otherwise in ANSI-C quotes
/// (`$'...'`, which bash and zsh read), with every other byte or character as an escape.
pub(super) fn shell_line(words: &[&[u8]]) -> String {
    words
        .iter()
        .map(|&word| {
            let plain = !word.is_empty()
                && word.iter().all(|&b| {
                    b.is_ascii_alphanumeric()
                        || matches!(
                            b,
                            b'-' | b'_' | b'.' | b'/' | b'=' | b'@' | b'+' | b':' | b','
                        )
                });
            if plain {
                return String::from_utf8_lossy(word).into_owned();
            }
            if word.iter().all(|&b| (b' '..=b'~').contains(&b)) {
                return format!("'{}'", String::from_utf8_lossy(word).replace('\'', r"'\''"));
            }
            let mut quoted = String::from("$'");
            for chunk in word.utf8_chunks() {
                for c in chunk.valid().chars() {
                    match c {
                        '\'' | '\\' => {
                            quoted.push('\\');
                            quoted.push(c);
                        }
                        ' '..='~' => quoted.push(c),
                        c if u32::from(c) <= 0xFFFF => {
                            quoted.push_str(&format!("\\u{:04X}", u32::from(c)));
                        }
                        c => quoted.push_str(&format!("\\U{:08X}", u32::from(c))),
                    }
                }
                for byte in chunk.invalid() {
                    quoted.push_str(&format!("\\x{byte:02X}"));
                }
            }
            quoted.push('\'');
            quoted
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A recipe operation from a `clean` option and its value, or why the value is not one.
pub(super) fn operation(option: &str, value: &str) -> Result<Operation, String> {
    match option {
        "--remove" => Ok(Operation::Remove(selector(value)?)),
        "--replace" => {
            let (selected, replacement) = value.split_once('=').ok_or_else(|| {
                "expected SELECTOR=REPLACEMENT, such as U+2028=LF; to delete, use --remove"
                    .to_owned()
            })?;
            // LF and SPACE, like U+XXXX, are read in either case.
            let replacement = match replacement {
                _ if replacement.eq_ignore_ascii_case("LF") => "\n".to_owned(),
                _ if replacement.eq_ignore_ascii_case("SPACE") => " ".to_owned(),
                "" => return Err("an empty replacement deletes: use --remove".to_owned()),
                scalars => parse_scalars(scalars)?.into_iter().collect(),
            };
            Ok(Operation::Replace(selector(selected)?, replacement))
        }
        "--collapse-spaces" => Ok(Operation::CollapseSpaces),
        "--fold-width" => Ok(Operation::FoldWidth),
        "--nfkc" => Ok(Operation::Nfkc),
        _ => Ok(Operation::AsciiPunctuation),
    }
}

fn selector(value: &str) -> Result<Selector, String> {
    if let Some(selector) = Selector::from_name(value) {
        return Ok(selector);
    }
    // A named selector stands alone; + joins scalars only.
    if let Some(name) = value
        .split('+')
        .find(|piece| Selector::from_name(piece).is_some())
    {
        return Err(format!(
            "{name} is a named selector, which + cannot join to others; give each its own option, \
             as --remove {name} --remove U+0041"
        ));
    }
    let scalars = parse_scalars(value).map_err(|_| {
        format!(
            "expected U+XXXX scalars joined by + or a selector ({})",
            Selector::names().collect::<Vec<_>>().join(", ")
        )
    })?;
    Selector::scalars(scalars).ok_or_else(|| {
        format!(
            "a selector lists 1 to {} scalars",
            text_policy::transform::MAX_SCALARS
        )
    })
}

/// `U+XXXX` scalars joined by `+` or `,`, in either case.
fn parse_scalars(value: &str) -> Result<Vec<char>, String> {
    value
        .split([',', '+'])
        .filter(|piece| !piece.eq_ignore_ascii_case("U"))
        .map(|piece| {
            let hex = piece
                .strip_prefix("U+")
                .or_else(|| piece.strip_prefix("u+"))
                .unwrap_or(piece);
            u32::from_str_radix(hex, 16)
                .ok()
                .filter(|_| (4..=6).contains(&hex.len()))
                .and_then(char::from_u32)
                .ok_or_else(|| {
                    "expected LF, SPACE or U+XXXX scalars joined by +, as U+005D+U+0020".to_owned()
                })
        })
        .collect()
}
