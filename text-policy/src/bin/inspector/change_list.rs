//! What a policy check or a cleaning changed, in position order and plain words, and the
//! `clean` command that would remove what a policy refused.

use std::borrow::Cow;
use std::ops::Range;

use text_policy::changes::{Change, Changes};
use text_policy::transform::{Operation, Selector};
use text_policy::{Edition, Location, MatchKind, Reason, Refused, RuleId};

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

/// Whether the control at `offset` of `text`, with any controls beside it, stands inside a line
/// and touches a character other than a space: there it often stood for a character, such as
/// U+0003 for a `]` in text copied from a PDF, so deleting it can glue words or lose a
/// character. The rule `Change::may_stand_for_character` applies to a removal.
fn inside_a_line(text: &[(usize, char)], offset: usize) -> bool {
    // General_Category Cc, which Unicode's stability policy fixes.
    let control = |c: char| matches!(c, '\0'..='\u{1F}' | '\u{7F}'..='\u{9F}');
    let line_break = |c: char| matches!(c, '\n' | '\r');
    let run = |c: char| control(c) && !line_break(c);
    let Ok(at) = text.binary_search_by_key(&offset, |&(start, _)| start) else {
        return false;
    };
    let mut first = at;
    while first > 0 && text.get(first - 1).is_some_and(|&(_, c)| run(c)) {
        first -= 1;
    }
    let mut last = at;
    while text.get(last + 1).is_some_and(|&(_, c)| run(c)) {
        last += 1;
    }
    let before = first
        .checked_sub(1)
        .and_then(|i| text.get(i))
        .map(|&(_, c)| c);
    let after = text.get(last + 1).map(|&(_, c)| c);
    let inside = |c: Option<char>| c.is_some_and(|c| !line_break(c));
    let visible = |c: Option<char>| c.is_some_and(|c| c != ' ' && !control(c));
    inside(before) && inside(after) && (visible(before) || visible(after))
}

/// The Latin ligatures NFKC spells as letters, with their letters, for a hint whose policy
/// refuses one. Compatibility decompositions never change, under Unicode's stability policy.
const LIGATURES: [(char, &str); 7] = [
    ('\u{FB00}', "U+0066+U+0066"),
    ('\u{FB01}', "U+0066+U+0069"),
    ('\u{FB02}', "U+0066+U+006C"),
    ('\u{FB03}', "U+0066+U+0066+U+0069"),
    ('\u{FB04}', "U+0066+U+0066+U+006C"),
    ('\u{FB05}', "U+0073+U+0074"),
    ('\u{FB06}', "U+0073+U+0074"),
];

/// What a refusal suggests doing: the `clean` operations that would remove or replace what it
/// names, where a selector says it unambiguously, and whether to read a leading U+FEFF as the
/// file's signature instead.
#[derive(Default)]
pub(super) struct Suggestion {
    /// `clean` options and their values.
    pub(super) operations: Vec<String>,
    /// `--bom strip-encoded-signature`: a rule refused U+FEFF at the very start, the byte-order
    /// mark that marks a file's encoding.
    pub(super) strip_signature: bool,
    /// Each control inside a line, which the operations replace with a space instead of deleting,
    /// with its place in the input.
    pub(super) in_line: Vec<(char, Range<usize>)>,
    /// Each ligature the policy refuses, which the operations spell as letters.
    pub(super) ligatures: Vec<char>,
}

/// What `refused` suggests for `text`, the input's characters, or `None` when nothing it names
/// has an operation. A control inside a line is replaced with a space, never deleted, since it
/// may have stood for a character; a tab or BELL, which separated cells, becomes a space, and a
/// Word line break (VT) or NEL a line feed. A ligature the policy refuses is spelled as letters;
/// the hint fixes what the policy refuses and nothing more.
pub(super) fn suggested_operations(
    refused: &Refused,
    text: &[(usize, char)],
) -> Option<Suggestion> {
    let mut suggestion = Suggestion::default();
    let mut scalars: Vec<char> = Vec::new();
    let mut named: Vec<&'static str> = Vec::new();
    let (mut separators, mut collapse, mut fold, mut nfkc, mut breaks) =
        (Vec::new(), false, false, false, false);
    for violation in refused.violations() {
        // A refused ligature, by a rule or the repertoire, is spelled as letters.
        if let Some(scalar) = violation.reason().kind().and_then(MatchKind::scalar)
            && LIGATURES.iter().any(|&(ligature, _)| ligature == scalar)
        {
            if !suggestion.ligatures.contains(&scalar) {
                suggestion.ligatures.push(scalar);
            }
            continue;
        }
        let Reason::Rule { id, kind } = violation.reason() else {
            continue;
        };
        let scalar = kind.scalar();
        let start = match violation.location() {
            Location::Exact(span) | Location::Covering(span) => Some(span.start),
            _ => None,
        };
        // Read as the file's signature, a byte-order mark is accepted, but before #! it stops a
        // script from running: what to do there is to save the file without it, which the
        // report says on its own line.
        if scalar == Some('\u{FEFF}') && start == Some(0) {
            suggestion.strip_signature = !before_shebang(text);
            continue;
        }
        match *id {
            RuleId::CONTROLS_V1
            | RuleId::CONTROLS_EXCEPT_LF_V1
            | RuleId::CONTROLS_EXCEPT_TAB_LF_V1
            | RuleId::SOURCE_CONTROLS_V1 => match scalar {
                // TAB and BEL separate columns and table cells: deleting them joins the words.
                Some(c @ ('\t' | '\u{0007}')) => separators.push((c, "SPACE")),
                // Word writes a manual line break as VT; NEL is a line break too.
                Some(c @ ('\u{000B}' | '\u{0085}')) => separators.push((c, "LF")),
                Some('\r' | '\n') | None => {}
                Some(c) if start.is_some_and(|start| inside_a_line(text, start)) => {
                    separators.push((c, "SPACE"));
                    if let Location::Exact(span) = violation.location() {
                        suggestion.in_line.push((c, span));
                    }
                }
                Some(c) => scalars.push(c),
            },
            RuleId::OBJECT_REPLACEMENTS_V1
            | RuleId::BLANK_SUBSTITUTES_V1
            | RuleId::WORD_JOINERS_V1 => {
                scalars.extend(scalar);
            }
            RuleId::BIDI_CONTROLS_V1 => named.push("direction-controls"),
            // A direction mark controls reading order, so no cleaning removes it in one
            // command: the report says to check the reading and to choose the repair on
            // purpose.
            RuleId::DIRECTION_MARKS_V1 => {}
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
    let args = &mut suggestion.operations;
    // A selector takes every occurrence of its scalars, so a control that stands inside a line
    // anywhere is replaced everywhere.
    scalars.retain(|c| !separators.iter().any(|(replaced, _)| replaced == c));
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
    // A CR the policy would repair into a line feed is replaced too, or the CR LF of a line
    // ending would leave a line break behind.
    if breaks {
        let selector = if text.iter().any(|&(_, c)| c == '\r') {
            "U+000D+U+000A=SPACE"
        } else {
            "U+000A=SPACE"
        };
        args.extend(["--replace".to_owned(), selector.to_owned()]);
        collapse = true;
    }
    // NFKC spells ligatures itself.
    if nfkc {
        suggestion.ligatures.clear();
    }
    suggestion.ligatures.sort_unstable();
    for (ligature, letters) in LIGATURES {
        if suggestion.ligatures.contains(&ligature) {
            args.extend([
                "--replace".to_owned(),
                format!("U+{:04X}={letters}", u32::from(ligature)),
            ]);
        }
    }
    if args.is_empty() && !suggestion.strip_signature && !fold && !nfkc && !collapse {
        return None;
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
    suggestion.in_line.sort_by_key(|(_, span)| span.start);
    Some(suggestion)
}

/// Whether `text`, the input's characters, starts with a byte-order mark directly before `#!`.
pub(super) fn before_shebang(text: &[(usize, char)]) -> bool {
    matches!(text, [(_, '\u{FEFF}'), (_, '#'), (_, '!'), ..])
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
