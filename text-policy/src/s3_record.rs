//! The S3 baseline: what the deciding-refusal engine decides and reports for every probe and
//! policy, written as listings that the S3 engine is later compared with. A decision listing holds
//! only what must not change: the outcome, the accepted text and the complete ledger. A refusal
//! listing holds what S3 replaces: the stage that decided, the deciding refusal and every finding
//! at that stage, uncapped.
//!
//! Run it in release; it takes a few minutes:
//!
//! ```sh
//! TEXT_POLICY_S3_RECORD_DIR=target/step6/baseline \
//!   cargo test --release -p text-policy --lib s3_record -- --ignored --nocapture
//! ```
//!
//! # Probe groups
//!
//! - `scalars`: every scalar value alone.
//! - `alphabet`: every string of one to three scalars from [`ALPHABET`], then every string of four
//!   scalars from [`SHORT_ALPHABET`].
//! - `texts`: catalogue examples, corpus fixtures, the inputs of the `core@1` vectors, the
//!   single-check counterexamples, the inspection samples and every marked spelling of each pack,
//!   alone and between letters.
//! - `explicit`: what the old findings never show: structural conflicts, several in one pass;
//!   output matches together with limits, a maximum and a minimum at once; malformed ingress in
//!   each input form. Its policies add limits and BOM stripping.
//!
//! The first three groups run the 65 policies of [`policies`]; `explicit` runs its own.
//!
//! # Listings
//!
//! A probe is escaped: U+0021..U+007E other than `\` stand for themselves, every other scalar is
//! `\u{X}`, and a byte or UTF-16 input is written `bytes:HEX`, `utf16le:HEX`, `utf16be:HEX` or
//! `units:HEX,...`. Locations are `E[S,E)` exact, `D[S,E)[S,E)...` disjoint, `C[S,E)` covering,
//! `I<OFFSET><L|R>` inserted and `U` unavailable, in original units.
//!
//! - `decisions.GROUP.txt`: one line per probe with anything but unchanged passes:
//!   ` | POLICY pass ACCEPTED RECORD...` with `RULE S..E>REPLACEMENT LOCATION FINAL`, or
//!   ` | POLICY refuse`. A consumed signature adds ` sig=[S,E)`.
//! - `refusals.GROUP.txt`: one line per refusal, tab-separated: probe, policy, the deciding
//!   stage (`ingress`, `repair:RULE`, `candidate`, `output`), the deciding refusal, the findings
//!   at that stage in the order reported, the limits as `UNIT:MIN:MAX:ACTUAL`, and the diagnostic
//!   candidate. A violation is `M:MATCHER:KIND@LOCATION` for a rule or repertoire match,
//!   `S:RULE@LOCATION` for a repaired rule that still matches, `X:RULE:CAUSE@LOCATION` for a
//!   structural conflict, `L:UNIT:max|min:BOUND:ACTUAL` for a limit and `E:KIND@LOCATION` for
//!   malformed input.
#![allow(
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::too_many_lines,
    clippy::unwrap_used
)]

use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

use crate::evaluation::{DECIDING_STAGE, RecordedStage};
use crate::json::{JcsValue, ParseLimits};
use crate::{
    Action, Attribution, BomMode, Edition, FindingKind, Input, LimitBounds, Options, Outcome,
    PackId, PackSet, Policy, PolicyBuilder, PolicyMatcher, PresetId, RefusalReason,
    RepairConflictCause, Repertoire, ReportOptions, RuleId, Unit,
};

const EDITION: Edition = Edition::U18_0_2026;
const OPTIONS: Options = Options::for_max_input(1 << 16);

/// The 56 scalars of the single-check probe.
const ALPHABET: [char; 56] = [
    '\u{AD}', '\u{200B}', '\u{2060}', '\u{FEFF}', '\u{200C}', '\u{200D}', ' ', '\u{A0}',
    '\u{2000}', '\u{2009}', '\u{3000}', '\u{1680}', '\t', '\n', '\u{C}', '\r', '\u{85}',
    '\u{2028}', '\u{2029}', '\u{301}', '\u{316}', '\u{345}', '\u{303}', '\u{308}', '\u{344}',
    '\u{94D}', '\u{334}', '\u{E48}', '\u{37E}', '\u{1FEF}', '\u{212B}', '\u{2126}', '\u{212A}',
    '\u{2329}', '\u{387}', 'a', 'e', '\u{E9}', '\u{C5}', '\u{3B1}', '\u{3AC}', '\u{430}',
    '\u{E01}', '\u{628}', '\u{915}', '\u{4E00}', '\u{1100}', '\u{1161}', '\u{11A8}', '\u{AC00}',
    '\u{2764}', '\u{FE0F}', '\u{202E}', '-', ';', '\u{2010}',
];

/// Scalars whose context the exemptions and repairs read, for every string of four.
const SHORT_ALPHABET: [char; 20] = [
    'a', '\u{E01}', '\u{E48}', '\u{628}', '\u{915}', '\u{94D}', '\u{200D}', '\u{200C}', '\u{200B}',
    '\u{AD}', '\u{FEFF}', ' ', '\n', '\r', '\u{301}', '\u{303}', '\u{FE0F}', '\u{2764}',
    '\u{3000}', '\u{4E00}',
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Scalars,
    Alphabet,
    Texts,
    Explicit,
}

impl Group {
    pub(crate) const ALL: [Self; 4] = [Self::Scalars, Self::Alphabet, Self::Texts, Self::Explicit];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Scalars => "scalars",
            Self::Alphabet => "alphabet",
            Self::Texts => "texts",
            Self::Explicit => "explicit",
        }
    }
}

/// Write `text` escaped: U+0021..U+007E other than `\` stand for themselves, every other scalar
/// is `\u{X}`.
pub(crate) fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        if ('\u{21}'..='\u{7E}').contains(&c) && c != '\\' {
            out.push(c);
        } else {
            let _ = write!(out, "\\u{{{:04X}}}", u32::from(c));
        }
    }
}

/// `Debug` output with every scalar outside printable ASCII written `\u{X}`, and tabs, spaces and
/// `@` replaced so the token stays one field.
pub(crate) fn debug(out: &mut String, value: &impl std::fmt::Debug) {
    for c in format!("{value:?}").chars() {
        match c {
            ' ' => {}
            '@' => out.push_str("\\u{40}"),
            '!'..='~' => out.push(c),
            _ => {
                let _ = write!(out, "\\u{{{:04X}}}", u32::from(c));
            }
        }
    }
}

fn hex(out: &mut String, bytes: &[u8]) {
    for byte in bytes {
        let _ = write!(out, "{byte:02X}");
    }
}

/// A probe: valid text, or input in another form for the explicit group.
#[derive(Clone)]
pub(crate) enum Probe {
    Text(String),
    Utf8(Vec<u8>),
    Utf16Le(Vec<u8>),
    Utf16Be(Vec<u8>),
    Units(Vec<u16>),
}

impl Probe {
    pub(crate) fn input(&self) -> Input<'_> {
        match self {
            Self::Text(text) => Input::Str(text),
            Self::Utf8(bytes) => Input::Utf8Bytes(bytes),
            Self::Utf16Le(bytes) => Input::Utf16LeBytes(bytes),
            Self::Utf16Be(bytes) => Input::Utf16BeBytes(bytes),
            Self::Units(units) => Input::Utf16Units(units),
        }
    }

    pub(crate) fn write(&self, out: &mut String) {
        match self {
            Self::Text(text) => escape(out, text),
            Self::Utf8(bytes) => {
                out.push_str("bytes:");
                hex(out, bytes);
            }
            Self::Utf16Le(bytes) => {
                out.push_str("utf16le:");
                hex(out, bytes);
            }
            Self::Utf16Be(bytes) => {
                out.push_str("utf16be:");
                hex(out, bytes);
            }
            Self::Units(units) => {
                out.push_str("units:");
                for (i, unit) in units.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    let _ = write!(out, "{unit:04X}");
                }
            }
        }
    }
}

pub(crate) fn location(out: &mut String, attribution: &Attribution) {
    match attribution {
        Attribution::Exact(span) => {
            let _ = write!(out, "E[{},{})", span.start(), span.end());
        }
        Attribution::Covering(span) => {
            let _ = write!(out, "C[{},{})", span.start(), span.end());
        }
        Attribution::Disjoint(set) => {
            out.push('D');
            for span in set.spans() {
                let _ = write!(out, "[{},{})", span.start(), span.end());
            }
        }
        Attribution::Inserted(anchor) => {
            let side = match anchor.affinity() {
                crate::Affinity::Left => 'L',
                crate::Affinity::Right => 'R',
            };
            let _ = write!(out, "I{}{side}", anchor.offset());
        }
        Attribution::Unavailable => out.push('U'),
    }
}

const fn pack_selections() -> [(&'static str, PackSet); 5] {
    [
        ("cjk-limited@1", PackSet::single(PackId::CJK_LIMITED_V1)),
        (
            "cyrillic-limited@1",
            PackSet::single(PackId::CYRILLIC_LIMITED_V1),
        ),
        ("greek-limited@1", PackSet::single(PackId::GREEK_LIMITED_V1)),
        ("latin@1", PackSet::single(PackId::LATIN_V1)),
        ("all", PackSet::MULTILINGUAL_LIMITED),
    ]
}

fn repairable() -> impl Iterator<Item = RuleId> {
    RuleId::ALL
        .iter()
        .copied()
        .filter(|rule| rule.descriptor().is_repairable())
}

fn any() -> PolicyBuilder {
    PolicyBuilder::new(EDITION).repertoire(Repertoire::unrestricted())
}

fn with(builder: PolicyBuilder, rules: &[(RuleId, Action)]) -> PolicyBuilder {
    rules.iter().fold(builder, |builder, &(rule, action)| {
        builder.action(rule, action)
    })
}

fn all_repairs() -> Vec<(RuleId, Action)> {
    repairable().map(|r| (r, Action::Repair)).collect()
}

/// The 65 policies of the step 5 matcher record.
pub(crate) fn policies() -> Vec<(String, Policy)> {
    let all_repairs = all_repairs();
    let mut policies = Vec::new();
    for &rule in RuleId::ALL {
        policies.push((
            format!("reject:{rule}"),
            with(any(), &[(rule, Action::Reject)]),
        ));
    }
    for (name, packs) in pack_selections() {
        policies.push((
            format!("pack:{name}"),
            PolicyBuilder::new(EDITION).repertoire(Repertoire::packs(packs)),
        ));
    }
    for rule in repairable() {
        policies.push((
            format!("repair:{rule}"),
            with(any(), &[(rule, Action::Repair)]),
        ));
    }
    policies.push(("repair:all".to_owned(), with(any(), &all_repairs)));
    for &rule in RuleId::ALL {
        if !rule.descriptor().is_repairable() {
            policies.push((
                format!("repair:all+reject:{rule}"),
                with(with(any(), &all_repairs), &[(rule, Action::Reject)]),
            ));
        }
    }
    for (name, packs) in pack_selections() {
        policies.push((
            format!("repair:all+pack:{name}"),
            with(
                PolicyBuilder::new(EDITION).repertoire(Repertoire::packs(packs)),
                &all_repairs,
            ),
        ));
    }
    policies.push((
        "repair:non-nfc@1+reject:invisibles@1".to_owned(),
        with(
            any(),
            &[
                (RuleId::NON_NFC_V1, Action::Repair),
                (RuleId::INVISIBLES_V1, Action::Reject),
            ],
        ),
    ));
    policies.push((
        "repair:paste-debris@1+non-nfc@1".to_owned(),
        with(
            any(),
            &[
                (RuleId::PASTE_DEBRIS_V1, Action::Repair),
                (RuleId::NON_NFC_V1, Action::Repair),
            ],
        ),
    ));
    for preset in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
        for (name, repertoire) in [
            ("any", Repertoire::unrestricted()),
            (
                "latin@1",
                Repertoire::packs(PackSet::single(PackId::LATIN_V1)),
            ),
        ] {
            policies.push((
                format!("{preset}:{name}"),
                PolicyBuilder::new(EDITION)
                    .preset(preset)
                    .repertoire(repertoire),
            ));
        }
    }
    assert_eq!(policies.len(), 65);
    policies
        .into_iter()
        .map(|(name, builder)| (name, builder.build().unwrap()))
        .collect()
}

fn limit(builder: PolicyBuilder, unit: Unit, min: Option<u64>, max: Option<u64>) -> PolicyBuilder {
    builder.limit(unit, LimitBounds { min, max })
}

/// Policies of the explicit group: limits, alone and with output checks, and BOM stripping.
pub(crate) fn explicit_policies() -> Vec<(String, Policy)> {
    let all_repairs = all_repairs();
    let mut reject_all = with(any(), &all_repairs);
    for &rule in RuleId::ALL {
        if !rule.descriptor().is_repairable() {
            reject_all = reject_all.action(rule, Action::Reject);
        }
    }
    let prose = |repertoire| {
        PolicyBuilder::new(EDITION)
            .preset(PresetId::PROSE_V1)
            .repertoire(repertoire)
    };
    let label = |repertoire| {
        PolicyBuilder::new(EDITION)
            .preset(PresetId::LABEL_V1)
            .repertoire(repertoire)
    };
    let latin = || Repertoire::packs(PackSet::single(PackId::LATIN_V1));
    let policies = vec![
        (
            "limits:every-max",
            limit(
                limit(
                    limit(
                        limit(any(), Unit::Bytes, None, Some(2)),
                        Unit::Scalars,
                        None,
                        Some(1),
                    ),
                    Unit::Utf16Units,
                    None,
                    Some(1),
                ),
                Unit::Graphemes,
                None,
                Some(1),
            ),
        ),
        (
            "limits:max+min",
            limit(
                limit(
                    limit(any(), Unit::Scalars, None, Some(1)),
                    Unit::Graphemes,
                    Some(2),
                    None,
                ),
                Unit::Bytes,
                Some(3),
                None,
            ),
        ),
        (
            "limits:every-min",
            limit(
                limit(
                    limit(
                        limit(any(), Unit::Bytes, Some(9), None),
                        Unit::Scalars,
                        Some(4),
                        None,
                    ),
                    Unit::Utf16Units,
                    Some(5),
                    None,
                ),
                Unit::Graphemes,
                Some(3),
                None,
            ),
        ),
        (
            "invisibles+non-nfc+limits",
            limit(
                limit(
                    with(
                        any(),
                        &[
                            (RuleId::NON_NFC_V1, Action::Repair),
                            (RuleId::INVISIBLES_V1, Action::Reject),
                        ],
                    ),
                    Unit::Bytes,
                    None,
                    Some(3),
                ),
                Unit::Graphemes,
                Some(3),
                None,
            ),
        ),
        (
            "prose:latin@1+limits",
            limit(
                limit(prose(latin()), Unit::Graphemes, None, Some(2)),
                Unit::Bytes,
                Some(4),
                None,
            ),
        ),
        (
            "label:any+limits",
            limit(
                limit(
                    label(Repertoire::unrestricted()),
                    Unit::Utf16Units,
                    None,
                    Some(1),
                ),
                Unit::Scalars,
                Some(3),
                None,
            ),
        ),
        (
            "repair:all+reject:all+limits",
            limit(
                limit(reject_all.clone(), Unit::Bytes, None, Some(1)),
                Unit::Scalars,
                Some(2),
                None,
            ),
        ),
        (
            "repair:all+limits",
            limit(
                limit(with(any(), &all_repairs), Unit::Scalars, None, Some(1)),
                Unit::Utf16Units,
                Some(3),
                None,
            ),
        ),
        ("repair:all", with(any(), &all_repairs)),
        (
            "repair:line-end-whitespace@1",
            with(any(), &[(RuleId::LINE_END_WHITESPACE_V1, Action::Repair)]),
        ),
        (
            "repair:paste-debris@1",
            with(any(), &[(RuleId::PASTE_DEBRIS_V1, Action::Repair)]),
        ),
        (
            "repair:outer-whitespace@1",
            with(any(), &[(RuleId::OUTER_WHITESPACE_V1, Action::Repair)]),
        ),
        ("prose:any", prose(Repertoire::unrestricted())),
        ("label:latin@1", label(latin())),
        (
            "reject:controls@1+bytes=..0",
            limit(
                with(any(), &[(RuleId::CONTROLS_V1, Action::Reject)]),
                Unit::Bytes,
                None,
                Some(0),
            ),
        ),
        (
            "prose:any+bom=strip",
            prose(Repertoire::unrestricted()).bom(BomMode::StripEncodedSignature),
        ),
    ];
    policies
        .into_iter()
        .map(|(name, builder)| (name.to_owned(), builder.build().unwrap()))
        .collect()
}

/// Inputs of the explicit group.
fn explicit_probes(texts: &[String]) -> Vec<Probe> {
    let mut probes: Vec<Probe> = [
        // Structural conflicts, several in one pass.
        "a \u{301}\nb \u{301}\n",
        "x \u{301}\ny \u{301}",
        "a \u{301}\r\nb\t\u{301}\r\nc \u{301}",
        "a \u{301} \n",
        "a\u{200B}\u{301}b\u{200B}\u{301}",
        "\u{202E}a\u{200B}\u{301}",
        "a\u{200B}\u{301}b\u{200B}\u{301} x \u{301}\n",
        "\u{200B}\u{301}\u{200C}\u{301}\u{AD}\u{301}",
        " \u{301}a \u{301}\n",
        "\u{3000}\u{301}x\u{3000}",
        "a \u{0E33}\u{3000}",
        "a \u{0EB3} \nb \u{FF9E} \n",
        "\u{00A0}\u{1F3FB}\u{2009}",
        // Output matches with limits, and limits alone.
        "\u{0915}\u{0301}\u{094D}\u{200D}",
        "\u{0915}\u{094D}\u{0334}\u{200D}",
        "e\u{301}",
        "ab",
        "a",
        "",
        "\u{1F600}",
        "\u{00E9}",
        "ab\r",
        "p\u{0430}ypal",
        "\u{212A}",
        "a\u{200B}\r \n",
        "\u{3000} a\u{200B}\u{301}",
        "x\u{200C} \u{0301}",
        "\u{0915}\u{0301}\u{094D}\u{200D} \u{0915}\u{0301}\u{094D}\u{200D}",
    ]
    .iter()
    .map(|&text| Probe::Text(text.to_owned()))
    .collect();
    // Every text probe and every alphabet string of one or two scalars, under the limit policies.
    probes.extend(texts.iter().cloned().map(Probe::Text));
    for &a in &ALPHABET {
        probes.push(Probe::Text(a.to_string()));
        for &b in &ALPHABET {
            probes.push(Probe::Text([a, b].iter().collect()));
        }
    }
    // Malformed ingress in each input form, and valid UTF-16 with a signature.
    probes.extend([
        Probe::Utf8(b"a\xffb\xfe".to_vec()),
        Probe::Utf8(b"a\xe2\x82".to_vec()),
        Probe::Utf8(b"\x03\xff\xfe".to_vec()),
        Probe::Utf8(b"\xef\xbb\xbfa\xff".to_vec()),
        Probe::Utf8(b"\xef\xbb\xbf\xef\xbb\xbfa\r\n".to_vec()),
        Probe::Utf8(b"\xc0\x80 \xed\xa0\x80".to_vec()),
        Probe::Units(vec![0x61, 0xD800, 0x62, 0xDC00]),
        Probe::Units(vec![0xDC00]),
        Probe::Units(vec![0xFEFF, 0x61, 0x0D, 0x0A, 0x200B, 0xD83D]),
        Probe::Units(vec![0xFEFF, 0x0915, 0x0301, 0x094D, 0x200D]),
        Probe::Utf16Le(vec![0xFF, 0xFE, 0x61, 0x00, 0x62]),
        Probe::Utf16Le(vec![0xFF, 0xFE, 0x61, 0x00, 0x0D, 0x00, 0x0A, 0x00]),
        Probe::Utf16Le(vec![0x00, 0xD8, 0x61, 0x00]),
        Probe::Utf16Be(vec![0xFE, 0xFF, 0xD8, 0x00, 0xDC]),
        Probe::Utf16Be(vec![0xFE, 0xFF, 0x00, 0x61, 0x20, 0x0B, 0x00, 0x0D]),
        Probe::Utf16Be(vec![0x00, 0x61, 0xDC, 0x00]),
    ]);
    probes
}

// ---------------------------------------------------------------------------------------------
// Probes
// ---------------------------------------------------------------------------------------------

fn toml_basic_string(body: &str) -> String {
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let hex = |chars: &mut std::str::Chars<'_>, digits: usize| {
            let code: String = chars.take(digits).collect();
            char::from_u32(u32::from_str_radix(&code, 16).unwrap()).unwrap()
        };
        out.push(match chars.next().unwrap() {
            'b' => '\u{8}',
            't' => '\t',
            'n' => '\n',
            'f' => '\u{C}',
            'r' => '\r',
            '"' => '"',
            '\\' => '\\',
            'e' => '\u{1B}',
            'u' => hex(&mut chars, 4),
            'U' => hex(&mut chars, 8),
            other => panic!("unknown TOML escape \\{other}"),
        });
    }
    out
}

fn parse_json(bytes: &[u8]) -> JcsValue {
    let limits = ParseLimits::new(bytes.len(), 32, 1 << 20, 1 << 20);
    JcsValue::parse_with_limits(bytes, limits).unwrap()
}

/// Every input text of a vector file: hex, byte and UTF-16 inputs that decode, and texts.
fn vector_inputs(value: &JcsValue, kind: Option<&str>, texts: &mut Vec<String>) {
    match value {
        JcsValue::Object(object) => {
            let kind = object.get("kind").and_then(JcsValue::as_str).or(kind);
            for (key, value) in object.iter() {
                match (key.as_str(), value) {
                    (key, JcsValue::String(hex)) if key.ends_with("_hex") => {
                        let bytes: Vec<u8> = (0..hex.len())
                            .step_by(2)
                            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                            .collect();
                        if let Ok(text) = String::from_utf8(bytes) {
                            texts.push(text);
                        }
                    }
                    ("text", JcsValue::String(text)) => texts.push(text.clone()),
                    ("bytes" | "units", JcsValue::Array(items)) => {
                        let values: Vec<u64> = items
                            .iter()
                            .map(|item| match item {
                                JcsValue::Integer(int) => int.value(),
                                other => panic!("{other:?}"),
                            })
                            .collect();
                        let decoded = match kind {
                            Some("utf8_bytes") => {
                                let bytes = values.iter().map(|&v| v as u8).collect();
                                String::from_utf8(bytes).ok()
                            }
                            Some("utf16_units") => {
                                let units: Vec<u16> = values.iter().map(|&v| v as u16).collect();
                                String::from_utf16(&units).ok()
                            }
                            Some("utf16le_bytes" | "utf16be_bytes") => {
                                let bytes: Vec<u8> = values.iter().map(|&v| v as u8).collect();
                                let units: Vec<u16> = bytes
                                    .chunks_exact(2)
                                    .map(|pair| {
                                        if kind == Some("utf16le_bytes") {
                                            u16::from_le_bytes([pair[0], pair[1]])
                                        } else {
                                            u16::from_be_bytes([pair[0], pair[1]])
                                        }
                                    })
                                    .collect();
                                String::from_utf16(&units).ok()
                            }
                            _ => None,
                        };
                        texts.extend(decoded);
                    }
                    (_, value) => vector_inputs(value, kind, texts),
                }
            }
        }
        JcsValue::Array(items) => {
            for item in items {
                vector_inputs(item, kind, texts);
            }
        }
        _ => {}
    }
}

/// The inputs of the 34 single-check counterexamples in `tests/core_rules.rs`.
const SINGLE_CHECK: [&str; 21] = [
    "\u{0301}\u{094D}\u{200D}",
    "\u{0303}\u{094D}\u{200D}",
    "\u{0308}\u{094D}\u{200D}",
    "\u{0316}\u{094D}\u{200D}",
    "\u{0344}\u{094D}\u{200D}",
    "\u{0345}\u{094D}\u{200D}",
    "\u{0E48}\u{094D}\u{200D}",
    "\u{0DD9}\u{0DCA}\u{200D}",
    "a\u{0303}\u{200B}\u{0E01}",
    "e\u{0303}\u{200B}\u{0E01}",
    "\u{0301}\u{0E48}\u{200B}\u{0E01}",
    "\u{0308}\u{0E48}\u{200B}\u{0E01}",
    "\u{0316}\u{0E48}\u{200B}\u{0E01}",
    "\u{0344}\u{0E48}\u{200B}\u{0E01}",
    "\u{0345}\u{0E48}\u{200B}\u{0E01}",
    "\u{0345}\u{0303}\u{200B}\u{0E01}",
    "\u{0915}\u{0301}\u{094D}\u{200D}",
    "\u{0915}\u{0301}\u{094D}\u{200C}\u{0915}",
    "\u{0D9A}\u{0DD9}\u{0DCA}\u{200D}",
    "\u{0E01}\u{0300}\u{0E48}\u{200B}\u{0E01}",
    "a\u{0303}\u{200B}\u{0E01}",
];

/// Texts that exercise context in inspection, from `tests/inspection.rs`.
const SAMPLES: &[&str] = &[
    "",
    "plain ASCII text.",
    "a\u{200B}b",
    "\u{0E20}\u{0E32}\u{0E29}\u{0E32}\u{200B}\u{0E44}\u{0E17}\u{0E22}",
    "\u{0E01}\u{200B}\u{200B}\u{0E02}",
    "\u{0E01}\u{00AD}\u{200B}\u{0E02}",
    "0\u{FE00} a\u{FE00} \u{FE00}",
    "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645} \u{200C}a",
    "\u{0915}\u{094D}\u{200D}\u{0937} \u{200D}",
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
    "tag \u{E0041}\u{E0042} run",
    "\u{E0001}\u{E0065}\u{E006E}\u{E002D}\u{E0075}\u{E0073} legacy",
    "5 m\u{00B2} and \u{1D400}\u{2460}",
    "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}b",
    "e\u{0301} caf\u{00E9} \u{0301}x",
    "word \u{00A0}\t",
    " leading\r\nCRLF\rCR\nLF\u{2028}LS\u{0085}",
    "  \u{3000}\n \n\t ",
    "a  b\u{2003}\u{2003}c \u{0301} d",
    "\u{FDD0}\u{0378}\u{E000}",
    "pay p\u{0430}ypal \u{30C6}\u{30B9}\u{30C8}test \u{0442}\u{0435}\u{0441}\u{0442}",
    "\u{0644}\u{0640}a \u{0E01}\u{1000}\u{0E02} a\u{1000}b",
    "\u{3000}\u{65E5}\u{672C} a\u{3000}b \u{1680}\u{169B}",
    "co\u{2010}op 10\u{00A0}000 \u{202E}evil\u{202C}",
    "\u{FEFF}bom \u{2060}joiner \u{00AD}soft",
    "\u{2800}\u{2800}",
    "\u{3164}",
    "\u{00C0}\u{0300}\u{0323} y\u{0323}\u{0301} \u{1EB9}\u{0301}",
    "\u{7A7A}\u{3000}\u{3000}\u{6D77} \u{3000}\u{3000}",
    "\u{AC00}\u{11A8} \u{1100}\u{1161}",
    "1\u{FE0F}\u{20E3} #\u{20E3} *\u{FE0E}\u{20E3} 1\u{0301}",
    "\u{2764}\u{FE0F}\u{200C} \u{2764}\u{FE0F}",
    "a \u{200D} \na\u{0020}\u{200D}\u{0020}",
];

pub(crate) fn texts() -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalogue = std::fs::read_to_string(root.join("catalogue.toml")).unwrap();
    let mut texts = Vec::new();
    for line in catalogue.lines() {
        if let Some(value) = line.strip_prefix("text = ") {
            let body = value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .unwrap();
            texts.push(toml_basic_string(body));
        }
    }
    let fixtures = root.join("tools/corpus/fixtures/attention-1.jsonl");
    for line in std::fs::read_to_string(fixtures).unwrap().lines() {
        let record = parse_json(line.as_bytes());
        let JcsValue::Object(object) = record else {
            panic!("{line}");
        };
        texts.push(object.get("text").unwrap().as_str().unwrap().to_owned());
    }
    for vectors in ["core-1-baseline.json", "semantic-core-1.json"] {
        let path = root.join("spec/vectors").join(vectors);
        vector_inputs(&parse_json(&std::fs::read(path).unwrap()), None, &mut texts);
    }
    texts.extend(SINGLE_CHECK.iter().map(|&text| text.to_owned()));
    texts.extend(SAMPLES.iter().map(|&text| text.to_owned()));
    for &pack in PackId::ALL {
        for spelling in pack.marked_spellings(EDITION) {
            texts.push(spelling.clone());
            texts.push(format!("a{spelling} {spelling}\u{0301}"));
        }
    }
    texts
}

pub(crate) fn for_each_probe(group: Group, texts: &[String], visit: &mut dyn FnMut(&Probe)) {
    match group {
        Group::Scalars => {
            for scalar in (0..=0x10_FFFFu32).filter_map(char::from_u32) {
                visit(&Probe::Text(scalar.to_string()));
            }
        }
        Group::Alphabet => {
            for &a in &ALPHABET {
                visit(&Probe::Text(a.to_string()));
            }
            for &a in &ALPHABET {
                for &b in &ALPHABET {
                    visit(&Probe::Text([a, b].iter().collect()));
                }
            }
            for &a in &ALPHABET {
                for &b in &ALPHABET {
                    for &c in &ALPHABET {
                        visit(&Probe::Text([a, b, c].iter().collect()));
                    }
                }
            }
            for &a in &SHORT_ALPHABET {
                for &b in &SHORT_ALPHABET {
                    for &c in &SHORT_ALPHABET {
                        for &d in &SHORT_ALPHABET {
                            visit(&Probe::Text([a, b, c, d].iter().collect()));
                        }
                    }
                }
            }
        }
        Group::Texts => {
            for text in texts {
                visit(&Probe::Text(text.clone()));
            }
        }
        Group::Explicit => {
            for probe in explicit_probes(texts) {
                visit(&probe);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The record
// ---------------------------------------------------------------------------------------------

fn stage(out: &mut String, stage: RecordedStage) {
    match stage {
        RecordedStage::Ingress => out.push_str("ingress"),
        RecordedStage::Repair(rule) => {
            let _ = write!(out, "repair:{rule}");
        }
        RecordedStage::Candidate => out.push_str("candidate"),
        RecordedStage::Output => out.push_str("output"),
    }
}

fn matcher_name(matcher: PolicyMatcher) -> String {
    match matcher {
        PolicyMatcher::Rule(rule) => rule.as_str().to_owned(),
        PolicyMatcher::Repertoire => "repertoire".to_owned(),
    }
}

fn cause(cause: RepairConflictCause) -> &'static str {
    match cause {
        RepairConflictCause::StillMatches => "still-matches",
        RepairConflictCause::SplitsGrapheme => "splits-grapheme",
        RepairConflictCause::ChangesGraphemeSegmentation => "changes-grapheme-segmentation",
    }
}

fn match_token(out: &mut String, policy: &Policy, matcher: PolicyMatcher, kind: FindingKind) {
    if let PolicyMatcher::Rule(rule) = matcher
        && policy.action(rule) == Action::Repair
    {
        let _ = write!(out, "S:{rule}");
        return;
    }
    let _ = write!(out, "M:{}:", matcher_name(matcher));
    debug(out, &kind);
}

fn record(
    policies: &[(String, Policy)],
    probe: &Probe,
    decisions: &mut String,
    refusals: &mut Vec<String>,
) {
    let report = ReportOptions::new()
        .counts(true)
        .findings(usize::MAX)
        .refused_candidate(true);
    for (name, policy) in policies {
        let evaluation = policy
            .evaluate_with_options(probe.input(), OPTIONS, &report)
            .unwrap();
        match evaluation.outcome() {
            Outcome::Pass(accepted) => {
                let unchanged = accepted.ledger().is_empty()
                    && matches!(probe, Probe::Text(text) if text == accepted.as_str());
                if unchanged && accepted.consumed_signature().is_none() {
                    continue;
                }
                let _ = write!(decisions, " | {name} pass ");
                escape(decisions, accepted.as_str());
                for record in accepted.ledger().records() {
                    let range = record.pass_input_range();
                    let _ = write!(
                        decisions,
                        " {} {}..{}>",
                        record.rule(),
                        range.start,
                        range.end
                    );
                    escape(decisions, record.replacement());
                    decisions.push(' ');
                    location(decisions, record.attribution());
                    match record.final_span() {
                        Some(span) => {
                            let _ = write!(decisions, " [{},{})", span.start(), span.end());
                        }
                        None => decisions.push_str(" -"),
                    }
                }
                if let Some(sig) = accepted.consumed_signature() {
                    let _ = write!(decisions, " sig=[{},{})", sig.start(), sig.end());
                }
            }
            Outcome::Refuse(refused) => {
                let _ = write!(decisions, " | {name} refuse");
                if let Some(sig) = refused.consumed_signature() {
                    let _ = write!(decisions, " sig=[{},{})", sig.start(), sig.end());
                }
                let mut line = String::new();
                probe.write(&mut line);
                let _ = write!(line, "\t{name}\t");
                stage(
                    &mut line,
                    DECIDING_STAGE.with(std::cell::Cell::get).unwrap(),
                );
                line.push('\t');
                match refused.reason() {
                    RefusalReason::Rule { matcher, kind } => {
                        match_token(&mut line, policy, *matcher, *kind);
                    }
                    RefusalReason::RepairConflict {
                        rule,
                        cause: RepairConflictCause::StillMatches,
                    } => {
                        let _ = write!(line, "S:{rule}");
                    }
                    RefusalReason::RepairConflict { rule, cause: c } => {
                        let _ = write!(line, "X:{rule}:{}", cause(*c));
                    }
                    RefusalReason::MaxLimitExceeded(v) => {
                        let _ = write!(
                            line,
                            "L:{}:max:{}:{}",
                            v.unit().id(),
                            v.max(),
                            v.max() + v.over_by()
                        );
                    }
                    RefusalReason::MinLimitNotMet(v) => {
                        let _ = write!(line, "L:{}:min:{}:{}", v.unit().id(), v.min(), v.actual());
                    }
                    RefusalReason::InvalidEncoding(failure) => {
                        let _ = write!(line, "E:{:?}", failure.kind());
                    }
                }
                if !matches!(
                    refused.reason(),
                    RefusalReason::MaxLimitExceeded(_) | RefusalReason::MinLimitNotMet(_)
                ) {
                    line.push('@');
                    location(&mut line, refused.attribution());
                }
                line.push('\t');
                let report = evaluation.report();
                assert_eq!(report.omitted_findings(), 0);
                for (i, finding) in report.findings().iter().enumerate() {
                    if i > 0 {
                        line.push(' ');
                    }
                    match_token(&mut line, policy, finding.matcher(), finding.kind());
                    line.push('@');
                    location(&mut line, finding.attribution());
                }
                line.push('\t');
                for (i, limit) in report.limits().iter().enumerate() {
                    if i > 0 {
                        line.push(' ');
                    }
                    let bound =
                        |value: Option<u64>| value.map_or("-".to_owned(), |v| v.to_string());
                    let _ = write!(
                        line,
                        "{}:{}:{}:{}",
                        limit.unit().id(),
                        bound(limit.min()),
                        bound(limit.max()),
                        bound(limit.actual())
                    );
                }
                line.push('\t');
                match refused.diagnostic_candidate() {
                    Some(candidate) => escape(&mut line, candidate),
                    None => line.push('-'),
                }
                refusals.push(line);
            }
        }
    }
}

pub(crate) struct Writer {
    pub(crate) out: BufWriter<File>,
    pub(crate) lines: u64,
}

impl Writer {
    pub(crate) fn new(dir: &Path, name: &str) -> Self {
        Self {
            out: BufWriter::new(File::create(dir.join(name)).unwrap()),
            lines: 0,
        }
    }

    pub(crate) fn line(&mut self, line: &str) {
        writeln!(self.out, "{line}").unwrap();
        self.lines += 1;
    }
}

pub(crate) fn record_dir() -> PathBuf {
    std::env::var_os("TEXT_POLICY_S3_RECORD_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/step6/baseline"),
        PathBuf::from,
    )
}

#[test]
#[ignore = "takes minutes in release; run with --ignored"]
fn s3_record() {
    let dir = record_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let texts = texts();
    let policies = policies();
    let explicit = explicit_policies();
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        let only = std::env::var("TEXT_POLICY_S3_GROUPS").ok();
        for group in Group::ALL {
            if only
                .as_deref()
                .is_some_and(|only| !only.split(',').any(|name| name == group.name()))
            {
                continue;
            }
            let (texts, dir) = (&texts, &dir);
            let policies = if group == Group::Explicit {
                &explicit
            } else {
                &policies
            };
            handles.push(scope.spawn(move || {
                let started = std::time::Instant::now();
                let mut decisions = Writer::new(dir, &format!("decisions.{}.txt", group.name()));
                let mut refusals = Writer::new(dir, &format!("refusals.{}.txt", group.name()));
                let mut line = String::new();
                let mut refused = Vec::new();
                for_each_probe(group, texts, &mut |probe| {
                    line.clear();
                    refused.clear();
                    probe.write(&mut line);
                    let empty = line.len();
                    record(policies, probe, &mut line, &mut refused);
                    if line.len() > empty {
                        decisions.line(&line);
                    }
                    for refusal in &refused {
                        refusals.line(refusal);
                    }
                });
                decisions.out.flush().unwrap();
                refusals.out.flush().unwrap();
                eprintln!(
                    "{}: {} decision lines, {} refusals in {:.1?}",
                    group.name(),
                    decisions.lines,
                    refusals.lines,
                    started.elapsed()
                );
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
    });
}
