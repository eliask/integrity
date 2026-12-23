//! What a policy check or a cleaning changed, in position order and plain words, and the
//! `clean` command that would remove what a policy refused.

use std::borrow::Cow;
use std::ops::Range;

use text_policy::changes::{Change, Changes};
use text_policy::transform::{Operation, Recipe, Selector};
use text_policy::{Edition, MatchKind, Reason, Refused, RuleId};

use super::{InputEncoding, names};

/// The longest stretch of escaped text a change line quotes before it shortens it.
const QUOTE_BYTES: usize = 60;

/// A change in words: `removed U+200B ZERO WIDTH SPACE`, `replaced U+00A0 NO-BREAK SPACE with
/// U+0020 SPACE`, or with quoted escaped text where a side holds more than one character.
pub(super) fn describe(edition: Edition, removed: &str, added: &str) -> String {
    let side = |text: &str| {
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => format!("U+{:04X} {}", u32::from(c), names::name(edition, c)),
            _ if text.bytes().all(|b| (b' '..=b'~').contains(&b)) && text.len() <= QUOTE_BYTES => {
                format!("\"{text}\"")
            }
            _ if text.chars().count() <= 4 => text
                .chars()
                .map(|c| format!("U+{:04X}", u32::from(c)))
                .collect::<Vec<_>>()
                .join(" "),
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

/// Who made a change: each recipe operation, as the recipe writes it, then each repair rule.
pub(super) fn makers(change: &Change<'_>, recipe: Option<&Recipe>) -> String {
    let mut ids: Vec<String> = change
        .operations()
        .filter_map(|index| recipe?.operations().get(index).map(ToString::to_string))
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

/// The arguments of a `clean` command that would remove or replace what `refused` names, where
/// a selector says it unambiguously, or `None` when nothing it names has one.
pub(super) fn suggested_operations(refused: &Refused) -> Option<Vec<String>> {
    let mut scalars: Vec<char> = Vec::new();
    let mut named: Vec<&'static str> = Vec::new();
    let (mut separators, mut collapse, mut fold, mut nfkc, mut breaks) =
        (Vec::new(), false, false, false, false);
    for violation in refused.violations() {
        let Reason::Rule { id, kind } = violation.reason() else {
            continue;
        };
        let scalar = kind.scalar();
        match *id {
            RuleId::CONTROLS_V1
            | RuleId::CONTROLS_EXCEPT_LF_V1
            | RuleId::CONTROLS_EXCEPT_TAB_LF_V1
            | RuleId::CONTROLS_EXCEPT_TAB_LF_CR_V1 => match scalar {
                // TAB and BEL separate columns and table cells: deleting them joins the words.
                Some(c @ ('\t' | '\u{0007}')) => separators.push((c, "SPACE")),
                // Word writes a manual line break as VT; NEL is a line break too.
                Some(c @ ('\u{000B}' | '\u{0085}')) => separators.push((c, "LF")),
                Some('\r' | '\n') | None => {}
                Some(c) => scalars.push(c),
            },
            RuleId::OBJECT_REPLACEMENTS_V1 | RuleId::BLANK_SUBSTITUTES_V1 => {
                scalars.extend(scalar);
            }
            RuleId::BIDI_CONTROLS_V1 => named.push("direction-controls"),
            RuleId::DIRECTION_MARKS_V1 => named.push("direction-marks"),
            RuleId::TAG_PAYLOADS_V1 => named.push("invalid-tags"),
            RuleId::INVISIBLES_V1 if matches!(kind, MatchKind::TagPayload) => {
                named.push("invalid-tags");
            }
            // A direction control is invisible too; the direction-control selector removes it.
            RuleId::INVISIBLES_V1
                if scalar.is_some_and(
                    |c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'),
                ) =>
            {
                named.push("direction-controls");
            }
            RuleId::INVISIBLES_V1 => named.push("unexpected-invisibles"),
            RuleId::NONSTANDARD_SEPARATORS_V1 => match scalar {
                Some(c @ ('\u{2028}' | '\u{2029}' | '\u{0085}')) => separators.push((c, "LF")),
                Some(c) => separators.push((c, "SPACE")),
                None => {}
            },
            RuleId::LINE_BREAKS_V1 => breaks = true,
            RuleId::REPEATED_SPACES_V1 => collapse = true,
            RuleId::WIDTH_FORMS_V1 => fold = true,
            RuleId::STYLED_ALPHANUMERICS_V1 => nfkc = true,
            _ => {}
        }
    }
    let mut args = Vec::new();
    scalars.sort_unstable();
    scalars.dedup();
    if !scalars.is_empty() {
        let list: Vec<String> = scalars
            .iter()
            .map(|c| format!("U+{:04X}", u32::from(*c)))
            .collect();
        args.extend(["--remove".to_owned(), list.join("+")]);
    }
    // Each selector once, in the order of the selector list.
    for name in Selector::names().filter(|name| named.contains(name)) {
        args.extend(["--remove".to_owned(), name.to_owned()]);
    }
    separators.sort_unstable();
    separators.dedup();
    for (c, with) in separators {
        args.extend([
            "--replace".to_owned(),
            format!("U+{:04X}={with}", u32::from(c)),
        ]);
    }
    if breaks {
        args.extend(["--replace".to_owned(), "U+000A=SPACE".to_owned()]);
        collapse = true;
    }
    for (wanted, flag) in [
        (fold, "--fold-width"),
        (nfkc, "--nfkc"),
        (collapse, "--collapse-spaces"),
    ] {
        if wanted {
            args.push(flag.to_owned());
        }
    }
    (!args.is_empty()).then_some(args)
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
            let replacement = match replacement {
                "LF" => "\n".to_owned(),
                "SPACE" => " ".to_owned(),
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
                .ok_or_else(|| "expected U+XXXX scalars, LF or SPACE".to_owned())
        })
        .collect()
}
