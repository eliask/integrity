//! Every admission surface gives every short text the same record.
//!
//! [`Policy::admit`], with and without its fast paths, [`Policy::admit_many`] and
//! [`AdmitStream`] must agree on the verdict, the stage, the total, the count per subject, each
//! witness's reason and the bounds of its location, the accepted text, its counts, the repairs
//! per rule and the consumed signature. The texts are every string of up to three scalars from
//! an alphabet of scalars that rules treat specially, and every string of four from a smaller
//! one; corpus lines and conformance vectors have almost no short texts made only of such
//! scalars, and a fuzzer, not they, found that two vertical tabs lost `blank` in the stream.
//! The full path skims runs of clean ASCII of 16 bytes or more past the rules, so the texts also
//! put such runs between those scalars, where the skim starts and ends.
//!
//! The stream gets every chunk split of texts of up to two scalars, longer texts whole and a
//! byte at a time, and texts with a run also cut where the run starts, in its middle and where
//! it ends. Each text also goes in as UTF-16LE, whole and a byte at a time, where the stream
//! must locate every witness in the original's bytes as `admit` does. Locations are compared by
//! their bounds because the stream reports a location around deleted text as one range where
//! `admit` lists the pieces.
//!
//! The skim also passes every scalar its policy's table marks boring, which the alphabet cannot
//! cover: under `blank` without `blank-substitutes` it passed U+2800 BRAILLE PATTERN BLANK
//! alone. So each scalar a table marks boring is also checked in every state the skim can meet
//! it in, under the presets, the policies above and each rule alone, where no other rule's
//! exclusions hide a gap. Each build checks the policies it can make; the table covers the Basic
//! Multilingual Plane only, so the skim must take no other scalar.

#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use std::ops::Range;

use super::{Admission, Modes, admit_with_modes};
use crate::compiled_skim::{
    SG_ARAB_JOIN, SG_ARAB_OTHER, SG_ARMN, SG_BENG, SG_CYRILLIC, SG_DEVA, SG_ETHI, SG_GEOR,
    SG_GREEK, SG_GUJR, SG_GURU, SG_HAN, SG_HANG, SG_HEBR, SG_KANA, SG_KHMR, SG_KNDA, SG_LAOO,
    SG_MLYM, SG_MYMR, SG_ORYA, SG_SINH, SG_TAML, SG_TELU, SG_THAI, SG_TIBT, SKIM_COLD,
    SKIM_GREEK_DUAL, SKIM_HANGUL_SYL, SKIM_LETTER_BASE, SKIM_NEUTRAL_MARK,
};
use crate::policy::check_rule_feature;
use crate::stream::{AdmitStream, StreamAdmission, StreamEncoding, StreamLocation, StreamOptions};
use crate::{
    Action, Attribution, CheckPoint, Edition, Input, Location, OperationError, Options, Policy,
    PolicyBuilder, Reason, Repertoire, RuleId, Subject,
};

/// C0 and C1 controls with tab, LF, VT, FF, CR and NEL; line and paragraph separators and
/// spaces; invisibles, a soft hyphen, a bidi control, a combining mark, a variation selector and
/// a tag character; ASCII, a Latin letter with a diacritic, Cyrillic, CJK and an emoji.
#[rustfmt::skip]
const ALPHABET: [char; 34] = [
    '\u{0}', '\u{3}', '\t', '\n', '\u{B}', '\u{C}', '\r', '\u{1B}', '\u{7F}', '\u{85}', '\u{9B}',
    '\u{2028}', '\u{2029}', ' ', '\u{A0}', '\u{3000}',
    '\u{FEFF}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{AD}', '\u{202E}', '\u{301}', '\u{FE0F}',
    '\u{E0061}',
    'a', 'Z', '1', '#', '!', '\u{E9}', '\u{430}', '\u{4E00}', '\u{1F600}',
];

/// The scalars whose neighbours change most rules' result, for strings of four.
const SMALL_ALPHABET: [char; 10] = [
    '\n', '\u{B}', '\r', ' ', '\u{FEFF}', '\u{200B}', '\u{200D}', '\u{301}', 'a', '\u{430}',
];

/// Runs of clean ASCII long enough to skim: one word, words with single spaces and punctuation,
/// lines, digits and keycap bases, and words that end in a space.
const RUNS: [&str; 5] = [
    "abcdefghijklmnopqrstuvwxyz",
    "Ab cd. Ef-gh, ij_kl (mn) op",
    "ab\ncd ef\ngh ij\nkl mn\nop",
    "1#2*3 x9 #0 *4 56 7#8*9",
    "ab cd ef gh ij kl mn op ",
];

/// Scalars beside a run besides the alphabet's: Greek letters with and without a Latin
/// lookalike, a prepended concatenation mark, a combining keycap, a superscript digit, a Latin
/// ligature and a hyphen variant.
const RUN_NEIGHBOURS: [char; 7] = [
    '\u{3BC}', '\u{3BF}', '\u{600}', '\u{20E3}', '\u{B2}', '\u{FB01}', '\u{2010}',
];

#[derive(Debug, PartialEq, Eq)]
enum Record {
    Pass {
        output: Vec<u8>,
        /// Bytes, scalars, UTF-16 units and graphemes.
        counts: [u64; 4],
        repairs: Vec<(RuleId, u64)>,
        /// Each repair's rule, replaced range in its pass's input, and source bounds.
        sources: Vec<(RuleId, Range<u64>, Range<u64>)>,
        signature: Option<Range<usize>>,
    },
    Refuse {
        at: CheckPoint,
        total: u64,
        counts: Vec<(Subject, u64)>,
        /// Each witness's reason and location bounds, none for the whole field.
        witnesses: Vec<(Reason, Option<Range<u64>>)>,
        signature: Option<Range<usize>>,
    },
}

fn whole_record(admission: &Admission<'_>) -> Record {
    match admission {
        Admission::Pass(accepted) => {
            let counts = accepted.counts();
            let mut repairs: Vec<(RuleId, u64)> = Vec::new();
            for repair in accepted.repairs() {
                match repairs.last_mut() {
                    Some((rule, total)) if *rule == repair.rule() => *total += 1,
                    _ => repairs.push((repair.rule(), 1)),
                }
            }
            let wide = |range: Range<usize>| range.start as u64..range.end as u64;
            let sources = accepted.repairs().iter().map(|repair| {
                let source = match repair.source() {
                    Attribution::Exact(range) | Attribution::Covering(range) => range,
                    Attribution::Disjoint(spans) => spans.covering(),
                };
                (repair.rule(), wide(repair.before()), wide(source))
            });
            Record::Pass {
                output: accepted.as_str().as_bytes().to_vec(),
                counts: [
                    counts.bytes as u64,
                    counts.scalars as u64,
                    counts.utf16_units as u64,
                    counts.graphemes as u64,
                ],
                repairs,
                sources: sources.collect(),
                signature: accepted.ingress().consumed_signature(),
            }
        }
        Admission::Refuse(refused) => {
            let wide = |range: Range<usize>| range.start as u64..range.end as u64;
            let witnesses = refused.violations().iter().map(|violation| {
                let bounds = match violation.location() {
                    Location::Exact(range) | Location::Covering(range) => Some(wide(range)),
                    Location::Disjoint(spans) => {
                        let spans: Vec<Range<usize>> = spans.iter().collect();
                        let ends = spans.first().zip(spans.last());
                        ends.map(|(first, last)| wide(first.start..last.end))
                    }
                    Location::WholeField => None,
                };
                (*violation.reason(), bounds)
            });
            Record::Refuse {
                at: refused.at(),
                total: refused.total(),
                counts: refused.counts().collect(),
                witnesses: witnesses.collect(),
                signature: refused.ingress().consumed_signature(),
            }
        }
    }
}

fn stream_record(admission: &StreamAdmission, output: Vec<u8>) -> Record {
    match admission {
        StreamAdmission::Pass(accepted) => {
            let counts = accepted.counts();
            assert_eq!(accepted.output_bytes(), output.len() as u64);
            Record::Pass {
                output,
                counts: [
                    counts.bytes,
                    counts.scalars,
                    counts.utf16_units,
                    counts.graphemes,
                ],
                repairs: accepted
                    .repairs()
                    .iter()
                    .map(|pass| (pass.rule, pass.total))
                    .collect(),
                sources: accepted
                    .repairs()
                    .iter()
                    .flat_map(|pass| {
                        pass.kept.iter().map(|repair| {
                            let source = match &repair.source {
                                StreamLocation::Exact(range) | StreamLocation::Covering(range) => {
                                    range.clone()
                                }
                                StreamLocation::Disjoint(ranges) => {
                                    ranges.first().map_or(0, |r| r.start)
                                        ..ranges.last().map_or(0, |r| r.end)
                                }
                                StreamLocation::WholeField => 0..0,
                            };
                            (pass.rule, repair.before.clone(), source)
                        })
                    })
                    .collect(),
                signature: accepted.ingress().consumed_signature(),
            }
        }
        StreamAdmission::Refuse(refused) => {
            let witnesses = refused.violations().iter().map(|violation| {
                let bounds = match &violation.location {
                    StreamLocation::Exact(range) | StreamLocation::Covering(range) => {
                        Some(range.clone())
                    }
                    StreamLocation::Disjoint(ranges) => ranges
                        .first()
                        .zip(ranges.last())
                        .map(|(first, last)| first.start..last.end),
                    StreamLocation::WholeField => None,
                };
                (violation.reason, bounds)
            });
            Record::Refuse {
                at: refused.at(),
                total: refused.total(),
                counts: refused.counts().collect(),
                witnesses: witnesses.collect(),
                signature: refused.ingress().consumed_signature(),
            }
        }
    }
}

/// The stream's record for `bytes` in `encoding`, fed as the chunks that end at each of the
/// ascending offsets `cuts` and at the end.
fn stream_at(policy: &Policy, encoding: StreamEncoding, bytes: &[u8], cuts: &[usize]) -> Record {
    let mut output = Vec::new();
    let mut sink = |chunk: &str| -> Result<(), OperationError> {
        output.extend_from_slice(chunk.as_bytes());
        Ok(())
    };
    let mut stream = AdmitStream::new(policy, encoding, StreamOptions::new(), &mut sink);
    let mut start = 0;
    for &end in cuts {
        stream.feed(&bytes[start..end]).unwrap();
        start = end;
    }
    stream.feed(&bytes[start..]).unwrap();
    let admission = stream.finish().unwrap();
    stream_record(&admission, output)
}

/// The stream's record for UTF-8 `bytes` fed as the chunks that end at each set bit of `cuts`
/// (bit `i` cuts after byte `i + 1`) and at the end.
fn stream(policy: &Policy, bytes: &[u8], cuts: u64) -> Record {
    let at: Vec<usize> = (1..bytes.len())
        .filter(|&end| cuts & (1 << (end - 1)) != 0)
        .collect();
    stream_at(policy, StreamEncoding::Utf8, bytes, &at)
}

/// Every string of `len` scalars from `alphabet`.
fn strings(alphabet: &[char], len: u32) -> impl Iterator<Item = String> + '_ {
    let n = alphabet.len();
    (0..n.pow(len)).map(move |mut index| {
        let mut text = String::new();
        for _ in 0..len {
            text.push(alphabet[index % n]);
            index /= n;
        }
        text
    })
}

/// The stream's chunk cuts of a text of `len` bytes: none, after every byte, and after each byte
/// count in `at` inside the text.
fn cuts(len: usize, at: &[usize]) -> Vec<u64> {
    let mut cuts = vec![0, (1 << (len - 1)) - 1];
    cuts.extend(
        at.iter()
            .filter(|&&k| 0 < k && k < len)
            .map(|&k| 1 << (k - 1)),
    );
    cuts.sort_unstable();
    cuts.dedup();
    cuts
}

/// Each run between two scalars or short strings of them, and two runs around one, with their
/// chunk cuts.
fn run_texts() -> Vec<(String, Vec<u64>)> {
    let one = |c: &char| c.to_string();
    let singles: Vec<String> = std::iter::once(String::new())
        .chain(ALPHABET.iter().chain(&RUN_NEIGHBOURS).map(one))
        .collect();
    let small: Vec<String> = std::iter::once(String::new())
        .chain(SMALL_ALPHABET.iter().map(one))
        .collect();
    let pairs: Vec<String> = strings(&SMALL_ALPHABET, 2).collect();
    let mut sides: Vec<(&str, &str)> = Vec::new();
    for before in &singles {
        sides.extend(
            singles
                .iter()
                .map(|after| (before.as_str(), after.as_str())),
        );
    }
    for pair in &pairs {
        for other in &small {
            sides.push((pair, other));
            sides.push((other, pair));
        }
    }
    let mut texts = Vec::new();
    for run in RUNS {
        for &(before, after) in &sides {
            let text = format!("{before}{run}{after}");
            let at = [
                before.len(),
                before.len() + run.len() / 2,
                before.len() + run.len(),
            ];
            texts.push((cuts(text.len(), &at), text));
        }
    }
    for (first, second) in [(RUNS[0], RUNS[1]), (RUNS[4], RUNS[2]), (RUNS[3], RUNS[0])] {
        for between in &singles {
            let text = format!("{first}{between}{second}");
            let at = [first.len(), first.len() + between.len()];
            texts.push((cuts(text.len(), &at), text));
        }
    }
    texts.into_iter().map(|(cuts, text)| (text, cuts)).collect()
}

fn escaped(text: &str) -> String {
    text.chars()
        .map(|ch| format!("U+{:04X}", u32::from(ch)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Check every surface under `policy` on every text, and list the texts whose records differ.
fn check(policy: &Policy) {
    let options = Options::for_max_input(64);
    let utf16_options = Options::for_max_input(256);
    let mut differ: Vec<String> = Vec::new();
    let mut check_text = |text: &str, splits: &mut dyn Iterator<Item = u64>| {
        let input = Input::utf8_bytes(text.as_bytes());
        let admitted = policy.admit(input, &options).unwrap();
        let full = admit_with_modes(policy, input, &options, Modes { fast_path: false });
        assert_eq!(
            Ok(&admitted),
            full.as_ref(),
            "[{}]: fast paths",
            escaped(text)
        );
        let expected = whole_record(&admitted);
        for cuts in splits {
            let got = stream(policy, text.as_bytes(), cuts);
            if got != expected {
                differ.push(format!(
                    "[{}] in chunks cut at {cuts:#b}:\n  admit:  {expected:?}\n  stream: {got:?}",
                    escaped(text)
                ));
                return;
            }
        }
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let input = Input::utf16_le_bytes(&utf16);
        let expected = whole_record(&policy.admit(input, &utf16_options).unwrap());
        let every_unit: Vec<usize> = (1..utf16.len()).collect();
        for cuts in [&[][..], &every_unit] {
            let got = stream_at(policy, StreamEncoding::Utf16Le, &utf16, cuts);
            if got != expected {
                differ.push(format!(
                    "[{}] as UTF-16LE in {} chunks:\n  admit:  {expected:?}\n  stream: {got:?}",
                    escaped(text),
                    cuts.len() + 1
                ));
                return;
            }
        }
    };
    let short: Vec<String> = (0..=2).flat_map(|len| strings(&ALPHABET, len)).collect();
    for text in &short {
        check_text(text, &mut (0..1 << text.len().saturating_sub(1)));
    }
    let longer = strings(&ALPHABET, 3).chain(strings(&SMALL_ALPHABET, 4));
    for text in longer {
        check_text(&text, &mut [0, (1 << (text.len() - 1)) - 1].into_iter());
    }
    for (text, cuts) in run_texts() {
        check_text(&text, &mut cuts.into_iter());
    }
    let inputs = short.iter().map(|text| Input::utf8_bytes(text.as_bytes()));
    for (text, batched) in short.iter().zip(policy.admit_many(inputs, &options)) {
        let alone = policy.admit(Input::utf8_bytes(text.as_bytes()), &options);
        assert_eq!(batched, alone, "[{}]: admit_many", escaped(text));
    }
    let shown = differ
        .iter()
        .take(8)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(differ.is_empty(), "{} texts differ:\n{shown}", differ.len());
}

#[cfg(any(
    all(feature = "emoji-data", feature = "ivd-data"),
    feature = "pack-latin-text",
    feature = "pack-cyrillic-text"
))]
fn preset(short: &str) -> Policy {
    Policy::parse_or_expand(short, Edition::U18).unwrap()
}

/// A policy that gives `action` to every rule that allows it.
fn every_rule(action: Action) -> Policy {
    every_rule_but(action, &[])
}

/// A policy that gives `action` to every rule that allows it and this build can run, but the
/// `permitted` ones.
fn every_rule_but(action: Action, permitted: &[RuleId]) -> Policy {
    let mut builder = PolicyBuilder::new(Edition::U18).repertoire(Repertoire::unrestricted());
    for &rule in RuleId::ALL {
        if (action != Action::Repair || rule.repair_impact().is_some())
            && !permitted.contains(&rule)
            && check_rule_feature(rule).is_ok()
        {
            builder = builder.action(rule, action);
        }
    }
    builder.build().unwrap()
}

/// The rules a run with line feeds and repeated spaces may meet when they are permitted.
const PROSE_RUN_RULES: [RuleId; 3] = [
    RuleId::LINE_BREAKS,
    RuleId::CONTROLS,
    RuleId::REPEATED_SPACES,
];

/// A policy with only `actions`, over every scalar.
fn only(actions: &[(RuleId, Action)]) -> Policy {
    let builder = PolicyBuilder::new(Edition::U18).repertoire(Repertoire::unrestricted());
    actions
        .iter()
        .fold(builder, |builder, &(rule, action)| {
            builder.action(rule, action)
        })
        .build()
        .unwrap()
}

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn source() {
    check(&preset("source"));
}

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn prose() {
    check(&preset("prose"));
}

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn label() {
    check(&preset("label"));
}

#[cfg(feature = "pack-latin-text")]
#[test]
fn source_latin() {
    check(&preset("source:latin-text"));
}

#[cfg(feature = "pack-latin-text")]
#[test]
fn prose_latin() {
    check(&preset("prose:latin-text"));
}

#[cfg(feature = "pack-latin-text")]
#[test]
fn label_latin() {
    check(&preset("label:latin-text"));
}

/// Without Latin, ASCII letters are outside the repertoire and the stream's fast path is off.
#[cfg(feature = "pack-cyrillic-text")]
#[test]
fn label_cyrillic() {
    check(&preset("label:cyrillic-text"));
}

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn label_with_length_limits() {
    check(&preset("label:graphemes=2..3"));
}

#[test]
fn every_rule_rejects() {
    check(&every_rule(Action::Reject));
}

#[test]
fn every_repair_repairs() {
    check(&every_rule(Action::Repair));
}

#[cfg(all(feature = "pack-latin-text", feature = "pack-greek-text"))]
#[test]
fn prose_latin_greek() {
    check(&preset("prose:latin-text+greek-text"));
}

#[cfg(all(feature = "pack-latin-text", feature = "pack-cyrillic-text"))]
#[test]
fn label_latin_cyrillic() {
    check(&preset("label:latin-text+cyrillic-text"));
}

#[cfg(all(feature = "pack-latin-text", feature = "pack-east-asian-text"))]
#[test]
fn source_latin_east_asian() {
    check(&preset("source:latin-text+east-asian-text"));
}

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn prose_with_length_limits() {
    check(&preset("prose:graphemes=20..30"));
}

/// Runs may hold line feeds and repeated spaces, and every other rule rejects.
#[test]
fn every_rule_rejects_but_line_breaks() {
    check(&every_rule_but(Action::Reject, &PROSE_RUN_RULES));
}

#[test]
fn every_repair_repairs_but_line_breaks() {
    check(&every_rule_but(Action::Repair, &PROSE_RUN_RULES));
}

/// The word a run continues or ends, read by the candidate guards and, after `non-nfc`'s
/// repair, by the output guards too.
#[test]
fn mixed_script_words_after_nfc() {
    check(&only(&[
        (RuleId::MIXED_SCRIPT_WORDS, Action::Reject),
        (RuleId::NON_NFC, Action::Repair),
    ]));
}

/// The rules a run of spaces, tabs and line feeds meets, each permitted by the blank sweep.
const WHITESPACE_RULES: [RuleId; 6] = [
    RuleId::LINE_BREAKS,
    RuleId::CONTROLS,
    RuleId::CONTROLS_EXCEPT_LF,
    RuleId::LINE_END_WHITESPACE,
    RuleId::OUTER_WHITESPACE,
    RuleId::REPEATED_SPACES,
];

/// Runs of U+0020, U+000A and U+0009, alone and mixed, at lengths on each side of the ASCII span
/// scanner's 8-, 16- and 32-byte steps, alone and with a letter before or after. A scanner that
/// took a clean chunk for a non-blank one let 32 spaces pass `blank`. Whatever a chunk size
/// does, every surface must give each text the unskimmed path's record, and a field made only of
/// such a run must refuse under `blank`, also when the text would not fit the output cap.
#[test]
fn blank_runs_across_scanner_widths() {
    const LENGTHS: [usize; 14] = [1, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65, 128];
    const PATTERNS: [&str; 10] = [
        " ", "\n", "\t", " \n", "\t ", " \t\n", "\n\n\t ", "\t\t", "\n\t\t", " \t",
    ];
    let whitespace_repairs = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::BLANK, Action::Reject)
        .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
        .build()
        .unwrap();
    #[allow(unused_mut)]
    let mut policies = vec![
        only(&[(RuleId::BLANK, Action::Reject)]),
        every_rule_but(Action::Reject, &WHITESPACE_RULES),
        whitespace_repairs,
    ];
    #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
    policies.push(preset("label"));

    let mut texts: Vec<(String, bool)> = Vec::new();
    for len in LENGTHS {
        for pattern in PATTERNS {
            let run: String = pattern.chars().cycle().take(len).collect();
            texts.push((format!("a{run}"), false));
            texts.push((format!("{run}a"), false));
            texts.push((run, true));
        }
    }
    let options = Options::for_max_input(256);
    for policy in &policies {
        for (text, blank) in &texts {
            let label = format!("{} [{}]", policy.as_str(), escaped(text));
            for input in [Input::Str(text), Input::utf8_bytes(text.as_bytes())] {
                let admitted = policy.admit(input, &options).unwrap();
                let full = admit_with_modes(policy, input, &options, Modes { fast_path: false });
                assert_eq!(Ok(&admitted), full.as_ref(), "{label}: fast paths");
            }
            let admitted = policy.admit(Input::Str(text), &options).unwrap();
            let expected = whole_record(&admitted);
            if *blank {
                let tight = options.with_output_bytes(text.len() as u64 - 1);
                for outcome in [Ok(admitted), policy.admit(Input::Str(text), &tight)] {
                    match outcome {
                        Ok(Admission::Refuse(refused)) => assert!(
                            refused
                                .counts()
                                .any(|(subject, _)| subject == Subject::Rule(RuleId::BLANK)),
                            "{label}: refused without blank: {refused:?}"
                        ),
                        // A repair can trim the run to nothing, which is not blank.
                        Ok(Admission::Pass(accepted)) if accepted.as_str().is_empty() => {}
                        // A pass that writes a space for each tab must fit its output in the cap
                        // before a later pass trims it.
                        Err(OperationError::Capacity {
                            resource: crate::Resource::Output,
                            ..
                        }) if text.contains('\t')
                            && policy.action(RuleId::CONTROLS_EXCEPT_LF) == Action::Repair => {}
                        other => panic!("{label}: expected a blank refusal, got {other:?}"),
                    }
                }
            }
            let bytes = text.as_bytes();
            let mut splits: Vec<Vec<usize>> = vec![Vec::new(), (1..bytes.len()).collect()];
            splits.extend(
                [1, 8, 16, 31, 32, 33, 64]
                    .into_iter()
                    .filter(|&at| at < bytes.len())
                    .map(|at| vec![at]),
            );
            for cuts in splits {
                assert_eq!(
                    stream_at(policy, StreamEncoding::Utf8, bytes, &cuts),
                    expected,
                    "{label}: stream cut at {:?}",
                    &cuts[..cuts.len().min(8)]
                );
            }
        }
        let inputs = texts.iter().map(|(text, _)| Input::Str(text));
        for ((text, _), batched) in texts.iter().zip(policy.admit_many(inputs, &options)) {
            let alone = policy.admit(Input::Str(text), &options);
            assert_eq!(
                batched,
                alone,
                "{} [{}]: admit_many",
                policy.as_str(),
                escaped(text)
            );
        }
    }
}

/// Multilingual boring runs (Cyrillic, Arabic/Persian, CJK Han+Kana+U+30FC, Hangul + Jamo,
/// Devanagari, Khmer, precomposed U+00E9/U+0419) with mid-run findings across chunk boundaries.
#[cfg(all(
    feature = "emoji-data",
    feature = "ivd-data",
    feature = "pack-latin-text",
    feature = "pack-cyrillic-text",
    feature = "pack-arabic-script",
    feature = "pack-east-asian-text"
))]
#[test]
fn multilingual_runs_and_chunk_boundaries() {
    let cases: &[&str] = &[
        "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442} \u{043C}\u{0438}\u{0440}. \u{0419}\u{0451}\u{0401}",
        "\u{0633}\u{0644}\u{0627}\u{0645} \u{067E}\u{0698}\u{06AF}\u{06CC} \u{0627}\u{0622}\u{0623}",
        "\u{4E2D}\u{6587}\u{3042}\u{3044}\u{30A2}\u{30FC}\u{4E00} \u{65E5}\u{672C}\u{8A9E}",
        "\u{AC00}\u{AC01}\u{D7A3} \u{AC00}\u{11A8} \u{AC00}\u{1161}",
        "\u{0915}\u{093E}\u{0916}\u{093F}\u{0917} \u{0915}\u{094D}\u{0915}",
        "\u{1780}\u{17B6}\u{1781}\u{17B7} \u{1780}\u{17D2}\u{1780}",
        "caf\u{00E9} na\u{00EF}ve \u{0419}\u{043E} \u{00E9}\u{0301}",
        "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}\u{0410}\u{0411}\u{0412} \u{202E} \u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}",
        "\u{0633}\u{0644}\u{0627}\u{0645}\u{067E}\u{0698}\u{06AF}\u{06CC}\u{200C}\u{0627}\u{06CC}\u{0631}\u{0627}\u{0646}",
        "\u{4E2D}\u{6587}\u{65E5}\u{672C}\u{8A9E}\t\u{4E2D}\u{6587}\u{65E5}\u{672C}\u{8A9E}",
        "\u{AC00}\u{AC01}\u{AC02}\u{AC03}\u{200B}\u{AC04}\u{AC05}\u{AC06}\u{AC07}",
        "abc\u{0301}def\u{0301}ghi\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}xyz",
        "\u{4E00}\u{3042}\u{30A2}\u{AC00}",
        "\u{4E00}\u{AC00}",
        "a\u{0430}b",
        "a\r\nb\r\nc",
        "\r\n\r\r\n",
        "\u{FEFF}\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}",
        "\u{0915}\u{093E}\u{093E}\u{093E}\u{093E}\u{093E}\u{093E}\u{093E}\u{0916}",
        "\u{0622}\u{064E}\u{0623}\u{0627}",
        "0\u{FE0F}1\u{20E3}#\u{FE0F}*\u{20E3}9",
        "\u{0985}\u{09CD}\u{09AF}\u{09BE}\u{09B2}\u{09C7}\u{0995}\u{09CD}\u{09B8}",
        "\u{0926}\u{0941}\u{0938}\u{0931}\u{094D}\u{092F}\u{093E}",
        "\u{0D21}\u{0D4D}, 48 \u{0D35}",
    ];
    let policies = [
        preset("prose"),
        preset("label"),
        preset("source"),
        preset("prose:latin-text+cyrillic-text"),
        preset("prose:arabic-script"),
        preset("prose:east-asian-text"),
        every_rule(Action::Reject),
        every_rule(Action::Repair),
    ];
    let options = Options::for_max_input(1024);
    for policy in &policies {
        for &text in cases {
            let input = Input::utf8_bytes(text.as_bytes());
            let admitted = policy.admit(input, &options).unwrap();
            let full = admit_with_modes(policy, input, &options, Modes { fast_path: false });
            assert_eq!(
                Ok(&admitted),
                full.as_ref(),
                "policy={} text=[{}]",
                policy.as_str(),
                escaped(text)
            );
            let expected = whole_record(&admitted);
            let bytes = text.as_bytes();
            let all_cuts: u64 = if bytes.len() <= 1 {
                0
            } else {
                (1u64 << (bytes.len() - 1).min(63)) - 1
            };
            let mut test_cuts = vec![0u64, all_cuts];
            for cut in 1..bytes.len().min(63) {
                test_cuts.push(1u64 << (cut - 1));
            }
            for cuts in test_cuts {
                let got = stream(policy, bytes, cuts);
                assert_eq!(
                    got,
                    expected,
                    "stream mismatch policy={} text=[{}] cuts={cuts:#b}",
                    policy.as_str(),
                    escaped(text)
                );
            }
        }
    }
}

/// The texts a boring scalar `s` is checked in, each with a byte offset where the stream also
/// cuts it. Together they put `s` in each state the skim can enter, pass or leave behind:
///
/// - alone and twice, which `skim_whole_clean` decides whole: `blank`,
///   `outer-whitespace`, `repeated-spaces` and a mark with no base;
/// - after a CR, which the source scan passes before a line feed;
/// - inside a Latin and after a Cyrillic word, also cut before `s` so the skim resumes inside
///   the word: `mixed-script-words`, marks on a letter and composition with it;
/// - twice between two letters of `base`, of the script the skim table gives `s`, because
///   under `mixed-script-words` the skim continues a word only with a letter or mark of the
///   word's script;
/// - after a space and before a line feed, and after a line feed and before the last space:
///   `repeated-spaces`, `line-end-whitespace`, `outer-whitespace` and a mark after a
///   space;
/// - first and before a combining acute, then after a mark of class 232 and before U+FE0F: a
///   mark on `s`, composition, canonical order, emoji presentation and keycaps;
/// - seven times after a letter: `excessive-marks`;
/// - after a leading and before a trailing Hangul jamo, after a prepended concatenation mark,
///   and after a virama and before a zero width joiner: the clusters that join scalars around
///   `s` and Hangul composition.
pub(crate) fn boring_texts(s: char, base: char) -> [(String, Option<usize>); 10] {
    let mut seven = String::from("a");
    seven.extend([s; 7]);
    [
        (format!("{s}"), None),
        (format!("{s}{s}"), None),
        (format!("\r{s}"), None),
        (format!("abc{s}def"), Some(3)),
        (format!("\u{430}\u{431}{s}\u{4E00}"), Some(4)),
        (format!("{base}{s}{s}{base}"), None),
        (format!("a {s}\n{s} "), None),
        (format!("{s}\u{301}.a\u{315}{s}\u{FE0F}"), None),
        (seven, None),
        (
            format!("\u{1100}{s}\u{11A8}\u{600}{s}\u{915}\u{94D}{s}\u{200D}"),
            None,
        ),
    ]
}

/// A letter of the script that the skim table's `class` gives a letter or mark, or `a`.
pub(crate) fn script_base(class: u8) -> char {
    let group = match class {
        SKIM_NEUTRAL_MARK => SG_MYMR,
        SKIM_HANGUL_SYL => SG_HANG,
        SKIM_GREEK_DUAL => SG_GREEK,
        SKIM_LETTER_BASE.. => class & 31,
        _ => return 'a',
    };
    match group {
        SG_CYRILLIC => '\u{430}',
        SG_GREEK => '\u{3B3}',
        SG_ARAB_JOIN | SG_ARAB_OTHER => '\u{628}',
        SG_HAN => '\u{4E00}',
        SG_KANA => '\u{3042}',
        SG_DEVA => '\u{915}',
        SG_BENG => '\u{995}',
        SG_THAI => '\u{E01}',
        SG_KHMR => '\u{1780}',
        SG_HEBR => '\u{5D0}',
        SG_TIBT => '\u{F40}',
        SG_ETHI => '\u{1200}',
        SG_MYMR => '\u{1000}',
        SG_HANG => '\u{AC00}',
        SG_TAML => '\u{B95}',
        SG_MLYM => '\u{D15}',
        SG_KNDA => '\u{C95}',
        SG_TELU => '\u{C15}',
        SG_SINH => '\u{D9A}',
        SG_GUJR => '\u{A95}',
        SG_GURU => '\u{A15}',
        SG_ORYA => '\u{B15}',
        SG_GEOR => '\u{10D0}',
        SG_ARMN => '\u{561}',
        SG_LAOO => '\u{E81}',
        _ => 'a',
    }
}

/// Check that no scalar the skim table of `policy` marks boring changes the record of any text
/// of [`boring_texts`]: whole with and without the fast paths, and in the stream whole and cut.
/// The table covers the Basic Multilingual Plane only, so the skim must take no other scalar.
fn check_boring(policy: &Policy) {
    let options = Options::for_max_input(64);
    let skim = &policy.plan().skim;
    let mut differ: Vec<String> = Vec::new();
    let mut boring = 0usize;
    for scalar in (0..=0x10_FFFF).filter_map(char::from_u32) {
        let mut buf = [0; 4];
        if scalar > '\u{FFFF}' {
            let bytes = scalar.encode_utf8(&mut buf).as_bytes();
            let run = skim.skim_boring_run(policy.edition(), bytes, true, 0, None, None, true);
            assert_eq!(run.consumed, 0, "{}: skimmed", escaped(&scalar.to_string()));
            continue;
        }
        let class = skim.lookup_bmp(u32::from(scalar));
        if class == SKIM_COLD {
            continue;
        }
        boring += 1;
        for (text, cut) in boring_texts(scalar, script_base(class)) {
            let input = Input::utf8_bytes(text.as_bytes());
            let fast = admit_with_modes(policy, input, &options, Modes::ALL).unwrap();
            let full = admit_with_modes(policy, input, &options, Modes { fast_path: false });
            let full = full.unwrap();
            if fast != full {
                differ.push(format!(
                    "[{}] whole:\n  fast: {fast:?}\n  full: {full:?}",
                    escaped(&text)
                ));
                continue;
            }
            let expected = whole_record(&full);
            for cuts in std::iter::once(0).chain(cut.map(|at| 1 << (at - 1))) {
                let got = stream(policy, text.as_bytes(), cuts);
                if got != expected {
                    differ.push(format!(
                        "[{}] in chunks cut at {cuts:#b}:\n  admit:  {expected:?}\n  stream: {got:?}",
                        escaped(&text)
                    ));
                    break;
                }
            }
        }
    }
    assert!(boring > 0, "{}: no boring scalar", policy.as_str());
    let shown = differ
        .iter()
        .take(8)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        differ.is_empty(),
        "{}: {} texts differ:\n{shown}",
        policy.as_str(),
        differ.len()
    );
}

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn boring_scalars_in_presets() {
    for short in ["prose", "label", "source"] {
        check_boring(&preset(short));
    }
}

#[cfg(feature = "pack-latin-text")]
#[test]
fn boring_scalars_in_latin_fields() {
    for short in ["prose:latin-text", "label:latin-text", "source:latin-text"] {
        check_boring(&preset(short));
    }
}

#[cfg(all(
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-arabic-script"
))]
#[test]
fn boring_scalars_in_other_pack_fields() {
    for short in [
        "label:cyrillic-text",
        "prose:cyrillic-text",
        "prose:latin-text+greek-text",
        "label:latin-text+cyrillic-text",
        "prose:arabic-script",
    ] {
        check_boring(&preset(short));
    }
}

#[cfg(all(feature = "pack-latin-text", feature = "pack-east-asian-text"))]
#[test]
fn boring_scalars_in_east_asian_fields() {
    for short in ["source:latin-text+east-asian-text", "prose:east-asian-text"] {
        check_boring(&preset(short));
    }
}

#[test]
fn boring_scalars_when_every_rule_rejects() {
    check_boring(&every_rule(Action::Reject));
    check_boring(&every_rule_but(Action::Reject, &PROSE_RUN_RULES));
}

#[test]
fn boring_scalars_when_every_repair_repairs() {
    check_boring(&every_rule(Action::Repair));
    check_boring(&every_rule_but(Action::Repair, &PROSE_RUN_RULES));
}

#[test]
fn boring_scalars_in_words_after_nfc() {
    check_boring(&only(&[
        (RuleId::MIXED_SCRIPT_WORDS, Action::Reject),
        (RuleId::NON_NFC, Action::Repair),
    ]));
    let lowercase = PolicyBuilder::new(Edition::U18)
        .repertoire_scalar_range('a', 'z')
        .action(RuleId::NON_NFC, Action::Repair)
        .build()
        .unwrap();
    check_boring(&lowercase);
}

/// The policies the `feature_flags` tests of the minimal edition build. The first has `blank`
/// without `blank-substitutes`, which let U+2800 pass alone.
#[test]
fn boring_scalars_under_the_minimal_edition_policies() {
    check_boring(&only(&[
        (RuleId::PASTE_DEBRIS, Action::Repair),
        (RuleId::CONTROLS_EXCEPT_LF, Action::Reject),
        (RuleId::NONSTANDARD_SEPARATORS, Action::Reject),
        (RuleId::DETACHED_MARKS, Action::Reject),
        (RuleId::EXCESSIVE_MARKS, Action::Reject),
        (RuleId::BLANK, Action::Reject),
    ]));
    check_boring(&only(&[
        (RuleId::CR, Action::Repair),
        (RuleId::NON_NFC, Action::Repair),
        (RuleId::CONTROLS, Action::Reject),
        (RuleId::DIRECTION_OVERRIDES, Action::Reject),
        (RuleId::TAG_PAYLOADS, Action::Reject),
    ]));
}

#[cfg(feature = "emoji-data")]
#[test]
fn boring_scalars_under_emoji_and_hidden_deletions() {
    check_boring(&only(&[
        (RuleId::EMOJI, Action::Reject),
        (RuleId::WIDTH_FORMS, Action::Reject),
    ]));
    #[cfg(feature = "ivd-data")]
    check_boring(
        &PolicyBuilder::new(Edition::U18)
            .preset(crate::PresetId::PROSE)
            .refuse_hidden_deletions()
            .build()
            .unwrap(),
    );
}

/// The shards the policies with one rule are checked in, so the test threads share them.
const ALONE_SHARDS: usize = 6;

/// Check each policy in which one rule this build can run rejects, whose place among them is
/// `shard` modulo [`ALONE_SHARDS`]. A rule builds the same skim table whether it rejects or
/// repairs; the repair stages the skim passes are checked under the policies that repair above.
fn check_rules_alone(shard: usize) {
    let rules = RuleId::ALL
        .iter()
        .filter(|&&rule| check_rule_feature(rule).is_ok());
    for &rule in rules.skip(shard).step_by(ALONE_SHARDS) {
        check_boring(&only(&[(rule, Action::Reject)]));
    }
}

#[test]
fn boring_scalars_with_each_rule_alone_0() {
    check_rules_alone(0);
}

#[test]
fn boring_scalars_with_each_rule_alone_1() {
    check_rules_alone(1);
}

#[test]
fn boring_scalars_with_each_rule_alone_2() {
    check_rules_alone(2);
}

#[test]
fn boring_scalars_with_each_rule_alone_3() {
    check_rules_alone(3);
}

#[test]
fn boring_scalars_with_each_rule_alone_4() {
    check_rules_alone(4);
}

#[test]
fn boring_scalars_with_each_rule_alone_5() {
    check_rules_alone(5);
}

// The presets' invisibles needs both data features.
#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn span_executor_boundaries_and_latin1_c3_parity() {
    let presets = ["prose", "label", "source"];
    let mut texts: Vec<String> = Vec::new();
    for pad in [
        0usize, 5, 6, 7, 8, 9, 14, 15, 16, 30, 31, 32, 33, 63, 64, 65,
    ] {
        let p = "a".repeat(pad);
        texts.push(format!("{p}\u{00E4}bcdefgh\u{00F6}ij"));
        texts.push(format!("{p}\u{00E4}\u{0301}x"));
        texts.push(format!("{p}\u{00E4}\nnext"));
        texts.push(format!("{p}\u{00E4}\rnext"));
        texts.push(format!("{p}\u{00E4}\u{0430}x"));
        texts.push(format!("{p}\u{00E4}\u{200B}x"));
        texts.push(format!("{p}\u{00D7}\u{00F7}x"));
        texts.push(format!("{p}   "));
    }
    // Non-Latin + ASCII punctuation followed by Latin / same-script / other-script.
    for sep in [".", ",", "\"", ")", "]", " "] {
        texts.push(format!(
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}{sep}hello"
        ));
        texts.push(format!(
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}{sep}\u{043C}\u{0438}\u{0440}"
        ));
        texts.push(format!("\u{4E2D}\u{6587}{sep}hello"));
        texts.push(format!("\u{AC00}\u{AC01}{sep}\u{0430}b"));
    }
    let opts = Options::for_max_input(4096).with_output_bytes(4096);
    for preset in presets {
        let policy = Policy::parse_or_expand(preset, Edition::U18).unwrap();
        for text in &texts {
            let expected = whole_record(
                &admit_with_modes(
                    &policy,
                    Input::from(text.as_str()),
                    &opts,
                    Modes { fast_path: false },
                )
                .unwrap(),
            );
            let fast = whole_record(
                &admit_with_modes(&policy, Input::from(text.as_str()), &opts, Modes::ALL).unwrap(),
            );
            assert_eq!(
                fast,
                expected,
                "whole mismatch preset={preset} len={}",
                text.len()
            );
            let b = text.as_bytes();
            let feed_chunks = |split_at: &[usize]| -> Record {
                let mut output = Vec::new();
                let mut sink = |chunk: &str| -> Result<(), OperationError> {
                    output.extend_from_slice(chunk.as_bytes());
                    Ok(())
                };
                let mut s = AdmitStream::new(
                    &policy,
                    StreamEncoding::Utf8,
                    StreamOptions::new(),
                    &mut sink,
                );
                let mut start = 0usize;
                for &at in split_at {
                    if at > start && at < b.len() {
                        s.feed(&b[start..at]).unwrap();
                        start = at;
                    }
                }
                if start < b.len() {
                    s.feed(&b[start..]).unwrap();
                }
                let admission = s.finish().unwrap();
                stream_record(&admission, output)
            };
            let chunk_pats: &[&[usize]] = &[
                &[],
                &[1],
                &[7],
                &[8],
                &[9],
                &[15],
                &[16],
                &[31],
                &[32],
                &[64],
            ];
            for &pat in chunk_pats {
                assert_eq!(
                    feed_chunks(pat),
                    expected,
                    "stream mismatch preset={preset} pat={pat:?} len={}",
                    b.len()
                );
            }
        }
    }
}

// label's invisibles needs both data features.
#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn label_saturated_bulk_matches_unskimmed() {
    use std::fmt::Write as _;
    let mut clean_lines = String::new();
    let mut json_like = String::new();
    let mut tabs_and_latin1 = String::new();
    for i in 0..80 {
        let _ = writeln!(clean_lines, "line number {i} with plain ascii words");
        let _ = writeln!(
            json_like,
            "  {{\n    \"key_{i}\": \"val {i}\",\n      \"n\": {i}\n  }},"
        );
        let _ = writeln!(
            tabs_and_latin1,
            "\titem\t\t{i} \u{00E4}\u{00F6} \u{00D7}\u{00F7} tail  "
        );
    }
    let mut nbsp_and_dash = String::new();
    for i in 0..80 {
        let _ = writeln!(
            nbsp_and_dash,
            "  row {i} \u{00A0} word \u{2013} next \u{00E4}nd tail"
        );
    }
    let with_bom = format!("\u{FEFF}{json_like}");
    let with_trailing = format!("{clean_lines}   \n\n");
    let texts = [
        ("clean_lines", clean_lines.as_str()),
        ("json_like", json_like.as_str()),
        ("tabs_and_latin1", tabs_and_latin1.as_str()),
        ("nbsp_and_dash", nbsp_and_dash.as_str()),
        ("with_bom", with_bom.as_str()),
        ("with_trailing", with_trailing.as_str()),
    ];

    let ed = Edition::U18;
    let label = Policy::parse_or_expand("label", ed).unwrap();
    let custom_policies = [
        ("label", label.clone()),
        (
            "label+controls_all",
            PolicyBuilder::new(ed)
                .action(RuleId::LINE_BREAKS, Action::Reject)
                .action(RuleId::CONTROLS, Action::Reject)
                .action(RuleId::REPEATED_SPACES, Action::Reject)
                .build()
                .unwrap(),
        ),
        (
            "label_rs_permit",
            label
                .clone()
                .into_builder()
                .action(RuleId::REPEATED_SPACES, Action::Permit)
                .build()
                .unwrap(),
        ),
        (
            "label_ctrl_permit",
            label
                .clone()
                .into_builder()
                .action(RuleId::CONTROLS_EXCEPT_LF, Action::Permit)
                .build()
                .unwrap(),
        ),
        (
            "label+line_end_ws_repair",
            label
                .clone()
                .into_builder()
                .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
                .build()
                .unwrap(),
        ),
        (
            "label+line_end_ws",
            label
                .clone()
                .into_builder()
                .action(RuleId::LINE_END_WHITESPACE, Action::Reject)
                .build()
                .unwrap(),
        ),
    ];

    let opts = Options::for_max_input(16384)
        .with_output_bytes(16384)
        .with_diagnostic(true);
    let opts_nodiag = Options::for_max_input(16384).with_output_bytes(16384);

    for (pname, policy) in &custom_policies {
        for (tname, text) in &texts {
            for (dname, o) in [("diag", &opts), ("nodiag", &opts_nodiag)] {
                let exp_res =
                    admit_with_modes(policy, Input::from(*text), o, Modes { fast_path: false })
                        .unwrap();
                let fast_res = admit_with_modes(policy, Input::from(*text), o, Modes::ALL).unwrap();
                assert_eq!(
                    whole_record(&fast_res),
                    whole_record(&exp_res),
                    "whole mismatch policy={pname} text={tname} {dname}"
                );
                let exp_diag = match &exp_res {
                    Admission::Refuse(r) => r.diagnostic().map(|d| d.text().to_owned()),
                    Admission::Pass(_) => None,
                };
                let fast_diag = match &fast_res {
                    Admission::Refuse(r) => r.diagnostic().map(|d| d.text().to_owned()),
                    Admission::Pass(_) => None,
                };
                assert_eq!(
                    fast_diag, exp_diag,
                    "diagnostic mismatch policy={pname} text={tname} {dname}"
                );
            }

            let exp_nodiag = whole_record(
                &admit_with_modes(
                    policy,
                    Input::from(*text),
                    &opts_nodiag,
                    Modes { fast_path: false },
                )
                .unwrap(),
            );
            let b = text.as_bytes();
            for chunk_size in [1usize, 7, 13, 64, 257] {
                let mut output = Vec::new();
                let mut sink = |chunk: &str| -> Result<(), OperationError> {
                    output.extend_from_slice(chunk.as_bytes());
                    Ok(())
                };
                let mut s = AdmitStream::new(
                    policy,
                    StreamEncoding::Utf8,
                    StreamOptions::new(),
                    &mut sink,
                );
                for chunk in b.chunks(chunk_size) {
                    s.feed(chunk).unwrap();
                }
                let admission = s.finish().unwrap();
                assert_eq!(
                    stream_record(&admission, output),
                    exp_nodiag,
                    "stream mismatch policy={pname} text={tname} chunk={chunk_size}"
                );
            }
        }
    }
}

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn mixed_script_alternating_and_failed_word_matches_unskimmed() {
    let alt = "a\u{0430}".repeat(128);
    let alt2 = "aa\u{0430}\u{0430}".repeat(64);
    let alt_dig = "a\u{0430}11111".repeat(64);
    let alt_nb = format!(
        "a\u{0430}{}{}",
        "\u{0430}\u{0301}".repeat(64),
        "\u{0431}".repeat(64)
    );
    let long_mid = format!("{}\u{0430}{}", "a".repeat(256), "b".repeat(256));
    let long_zwsp = format!("{}\u{200B}{}", "a".repeat(256), "b".repeat(256));
    let texts = [
        ("alt", alt.as_str()),
        ("alt2", alt2.as_str()),
        ("alt_dig", alt_dig.as_str()),
        ("alt_nb", alt_nb.as_str()),
        ("long_mid", long_mid.as_str()),
        ("long_zwsp", long_zwsp.as_str()),
    ];
    let ed = Edition::U18;
    let opts = Options::for_max_input(16384).with_output_bytes(16384);
    for pname in ["prose", "label", "source"] {
        let policy = Policy::parse_or_expand(pname, ed).unwrap();
        for (tname, text) in &texts {
            let exp = whole_record(
                &admit_with_modes(
                    &policy,
                    Input::from(*text),
                    &opts,
                    Modes { fast_path: false },
                )
                .unwrap(),
            );
            let got = whole_record(
                &admit_with_modes(&policy, Input::from(*text), &opts, Modes::ALL).unwrap(),
            );
            assert_eq!(got, exp, "whole mismatch policy={pname} text={tname}");
            let b = text.as_bytes();
            for chunk_size in [1usize, 7, 13, 64] {
                let mut output = Vec::new();
                let mut sink = |chunk: &str| -> Result<(), OperationError> {
                    output.extend_from_slice(chunk.as_bytes());
                    Ok(())
                };
                let mut s = AdmitStream::new(
                    &policy,
                    StreamEncoding::Utf8,
                    StreamOptions::new(),
                    &mut sink,
                );
                for chunk in b.chunks(chunk_size) {
                    s.feed(chunk).unwrap();
                }
                let admission = s.finish().unwrap();
                assert_eq!(
                    stream_record(&admission, output),
                    exp,
                    "stream mismatch policy={pname} text={tname} chunk={chunk_size}"
                );
            }
        }
    }
}
