//! Chunk-invariance differential tests for the fused dispatcher and every `RuleMachine`.
//!
//! Feeds UTF-8 inputs through [`StreamDecoder`] into [`FusedDispatcher::with_repertoire`] across
//! six chunking strategies:
//! 1. whole slice
//! 2. 1-byte chunks
//! 3. 7-byte chunks
//! 4. line-feed boundaries (split immediately after `0x0A`)
//! 5. grapheme-cluster boundaries
//! 6. 64 KiB chunks
//!
//! Asserts that all six strategies yield the exact same ordered events, and that the whole-slice
//! fused output matches running `matchers::run` per matcher (sorted by `(priority, span, kind)`).

#![allow(clippy::expect_used, clippy::panic)]

use std::ops::Range;
use std::path::Path;

use crate::accounting::Accounting;
use crate::policy::{PresetId, RuleTable};
use crate::profile::repertoire::{DelegatedClasses, PackId, PackSet, ScalarSet, ScalarSpan};
use crate::stream::{StreamDecoder, StreamEncoding};
use crate::{Action, BomMode, Edition, MatchKind, PolicyMatcher, Repertoire, RuleId};

use super::core::rule_bit;
use super::dispatcher::{FUSED_RULES_MASK, FusedDispatcher};
use super::{Event, InvisibleExemption, Matcher, Start};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RecordedEvent {
    Complete {
        matcher: PolicyMatcher,
        start: usize,
        end: usize,
        kind: MatchKind,
    },
    Exempt {
        matcher: PolicyMatcher,
        start: usize,
        end: usize,
        exemption: InvisibleExemption,
    },
}

impl RecordedEvent {
    fn from_event(matcher: PolicyMatcher, event: Event<'_>) -> Self {
        match event {
            Event::Complete { span, kind, .. } => Self::Complete {
                matcher,
                start: span.start,
                end: span.end,
                kind,
            },
            Event::Exempt { span, exemption } => Self::Exempt {
                matcher,
                start: span.start,
                end: span.end,
                exemption,
            },
        }
    }

    fn sort_key(&self) -> (usize, usize, usize, u8) {
        let (matcher, start, end, tag) = match *self {
            Self::Complete {
                matcher,
                start,
                end,
                ..
            } => (matcher, start, end, 0u8),
            Self::Exempt {
                matcher,
                start,
                end,
                ..
            } => (matcher, start, end, 1u8),
        };
        let prio = match matcher {
            PolicyMatcher::Rule(rule) => rule.index(),
            PolicyMatcher::Repertoire => usize::MAX,
        };
        (start, end, prio, tag)
    }
}

fn available_rules_mask(edition: Edition) -> u64 {
    let mut mask = FUSED_RULES_MASK;
    if !edition.unicode().has_emoji_data() {
        mask &= !rule_bit(RuleId::EMOJI_V1);
    }
    mask
}

fn rule_mask_from_table(edition: Edition, table: &RuleTable) -> u64 {
    let mut mask = 0u64;
    for &rule in RuleId::ALL {
        if !matches!(table.get(rule.index()), Some(Action::Permit) | None) {
            mask |= rule_bit(rule);
        }
    }
    mask & available_rules_mask(edition)
}

fn run_streamed(
    edition: Edition,
    text: &str,
    start: Start,
    rule_mask: u64,
    repertoire: Option<(&Repertoire, DelegatedClasses)>,
    splits: &[Range<usize>],
) -> Vec<RecordedEvent> {
    let bytes = text.as_bytes();
    let mut decoder = StreamDecoder::new(StreamEncoding::Utf8, BomMode::Text);
    let mut dispatcher = FusedDispatcher::with_repertoire(edition, start, rule_mask, repertoire);
    let mut acct = Accounting::new(None);
    let mut events = Vec::new();
    let mut feed_err = None;

    for range in splits {
        let Some(chunk) = bytes.get(range.clone()) else {
            panic!("invalid split range {range:?} for {} bytes", bytes.len());
        };
        let res = decoder.feed(chunk, |decoded| {
            if feed_err.is_none()
                && let Err(err) = dispatcher.feed_str(decoded, &mut acct, &mut |m, ev, _| {
                    events.push(RecordedEvent::from_event(m, ev));
                    Ok(())
                })
            {
                feed_err = Some(err);
            }
        });
        assert!(res.is_ok(), "StreamDecoder::feed failed: {res:?}");
        if let Some(err) = feed_err {
            panic!("FusedDispatcher::feed_str failed: {err:?}");
        }
    }

    let fin = decoder.finish(|decoded| {
        if feed_err.is_none()
            && let Err(err) = dispatcher.feed_str(decoded, &mut acct, &mut |m, ev, _| {
                events.push(RecordedEvent::from_event(m, ev));
                Ok(())
            })
        {
            feed_err = Some(err);
        }
    });
    assert!(fin.is_ok(), "StreamDecoder::finish failed: {fin:?}");
    if let Some(err) = feed_err {
        panic!("FusedDispatcher::feed_str (finish) failed: {err:?}");
    }

    dispatcher
        .finish(&mut acct, &mut |m, ev, _| {
            events.push(RecordedEvent::from_event(m, ev));
            Ok(())
        })
        .expect("FusedDispatcher::finish failed");

    events
}

fn run_per_matcher(
    edition: Edition,
    text: &str,
    start: Start,
    rule_mask: u64,
    repertoire: Option<(&Repertoire, DelegatedClasses)>,
) -> Vec<RecordedEvent> {
    let mut events = Vec::new();
    let mut acct = Accounting::new(None);
    for &rule in RuleId::ALL {
        if (rule_mask & rule_bit(rule)) != 0 {
            let matcher = PolicyMatcher::Rule(rule);
            super::run(
                edition,
                text,
                start,
                Matcher::Rule(rule),
                &mut acct,
                |ev, _| {
                    events.push(RecordedEvent::from_event(matcher, ev));
                    Ok(())
                },
            )
            .expect("matchers::run failed");
        }
    }
    if let Some((rep, delegated)) = repertoire {
        let matcher = PolicyMatcher::Repertoire;
        super::run(
            edition,
            text,
            start,
            Matcher::Repertoire(rep, delegated),
            &mut acct,
            |ev, _| {
                events.push(RecordedEvent::from_event(matcher, ev));
                Ok(())
            },
        )
        .expect("matchers::run repertoire failed");
    }
    events
}

fn splits_fixed(len: usize, step: usize) -> Vec<Range<usize>> {
    if len == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(len.div_ceil(step));
    let mut at = 0;
    while at < len {
        let end = at.saturating_add(step).min(len);
        out.push(at..end);
        at = end;
    }
    out
}

fn splits_after_lf(bytes: &[u8]) -> Vec<Range<usize>> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            out.push(start..idx + 1);
            start = idx + 1;
        }
    }
    if start < bytes.len() {
        out.push(start..bytes.len());
    }
    out
}

fn splits_grapheme(edition: Edition, text: &str) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut boundaries = edition.unicode().grapheme_boundaries();
    let mut out = Vec::new();
    let mut cluster_start = 0;
    let mut first = true;
    for (at, ch) in text.char_indices() {
        if boundaries.starts_cluster(ch) {
            if !first {
                out.push(cluster_start..at);
            }
            cluster_start = at;
            first = false;
        }
    }
    out.push(cluster_start..text.len());
    out
}

fn assert_chunk_invariant(
    label: &str,
    edition: Edition,
    text: &str,
    start: Start,
    rule_mask: u64,
    repertoire: Option<(&Repertoire, DelegatedClasses)>,
) {
    let bytes = text.as_bytes();
    let whole_range = 0..bytes.len();
    let whole_splits = if bytes.is_empty() {
        &[][..]
    } else {
        std::slice::from_ref(&whole_range)
    };
    let s1 = splits_fixed(bytes.len(), 1);
    let s7 = splits_fixed(bytes.len(), 7);
    let slf = splits_after_lf(bytes);
    let sgraph = splits_grapheme(edition, text);
    let s64k = splits_fixed(bytes.len(), 65_536);

    let baseline = run_streamed(edition, text, start, rule_mask, repertoire, whole_splits);

    for (strategy, splits) in [
        ("1-byte", &s1),
        ("7-byte", &s7),
        ("line-feed", &slf),
        ("grapheme", &sgraph),
        ("64KiB", &s64k),
    ] {
        let actual = run_streamed(edition, text, start, rule_mask, repertoire, splits);
        assert_eq!(
            actual,
            baseline,
            "chunk-invariance mismatch for {label} ({strategy}, start={start:?}, len={})",
            bytes.len()
        );
    }

    let mut fused_sorted = baseline;
    fused_sorted.sort_by_key(RecordedEvent::sort_key);
    let mut per_sorted = run_per_matcher(edition, text, start, rule_mask, repertoire);
    per_sorted.sort_by_key(RecordedEvent::sort_key);
    assert_eq!(
        fused_sorted,
        per_sorted,
        "fused vs per-matcher mismatch for {label} (start={start:?}, len={})",
        bytes.len()
    );
}

fn utf8_prefix(bytes: &[u8], max_bytes: usize) -> Option<String> {
    let take = bytes.len().min(max_bytes);
    let slice = bytes.get(..take)?;
    match std::str::from_utf8(slice) {
        Ok(s) => Some(s.to_owned()),
        Err(err) => {
            let valid = slice.get(..err.valid_up_to())?;
            std::str::from_utf8(valid).ok().map(str::to_owned)
        }
    }
}

/// Minimal JSON string literal unescaper for reading fixture/vector `"text"` fields without
/// adding any dependency. Skips strings containing unpaired surrogates.
fn unescape_json_string(src: &str, start_after_quote: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    let mut i = start_after_quote;
    let mut out = String::new();
    while let Some(&b) = bytes.get(i) {
        i += 1;
        if b == b'"' {
            return Some((out, i));
        }
        if b != b'\\' {
            let ch_len = match b {
                0..=0x7F => 1,
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => return None,
            };
            let s = src.get(i - 1..i - 1 + ch_len)?;
            out.push_str(s);
            i += ch_len - 1;
            continue;
        }
        let &esc = bytes.get(i)?;
        i += 1;
        match esc {
            b'"' => out.push('"'),
            b'\\' => out.push('\\'),
            b'/' => out.push('/'),
            b'b' => out.push('\u{0008}'),
            b'f' => out.push('\u{000C}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let hex = src.get(i..i + 4)?;
                let code = u32::from_str_radix(hex, 16).ok()?;
                i += 4;
                if (0xD800..=0xDBFF).contains(&code) {
                    if bytes.get(i) == Some(&b'\\') && bytes.get(i + 1) == Some(&b'u') {
                        let hex2 = src.get(i + 2..i + 6)?;
                        let low = u32::from_str_radix(hex2, 16).ok()?;
                        i += 6;
                        if (0xDC00..=0xDFFF).contains(&low) {
                            let combined = 0x1_0000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                            out.push(char::from_u32(combined)?);
                        } else {
                            return None;
                        }
                    } else {
                        return None;
                    }
                } else {
                    out.push(char::from_u32(code)?);
                }
            }
            _ => return None,
        }
    }
    None
}

fn extract_json_text_fields(json: &str, max_items: usize, max_total_bytes: usize) -> Vec<String> {
    let needle = "\"text\"";
    let mut out = Vec::new();
    let mut total = 0usize;
    let mut pos = 0usize;
    while out.len() < max_items && total < max_total_bytes {
        let Some(found) = json.get(pos..).and_then(|tail| tail.find(needle)) else {
            break;
        };
        let mut cursor = pos + found + needle.len();
        let bytes = json.as_bytes();
        while matches!(bytes.get(cursor), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b':') {
            pos = cursor;
            continue;
        }
        cursor += 1;
        while matches!(bytes.get(cursor), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'"') {
            pos = cursor;
            continue;
        }
        if let Some((val, next)) = unescape_json_string(json, cursor + 1) {
            if val.len() <= 2048 && total + val.len() <= max_total_bytes {
                total += val.len();
                out.push(val);
            }
            pos = next;
        } else {
            pos = cursor + 1;
        }
    }
    out
}

fn pathological_inputs() -> Vec<(&'static str, String)> {
    let mut cases = Vec::new();

    // Combining marks: <= 64 and > 80 scalars + out-of-order marks past 64 (NonNfcMachine).
    let mut marks_short = String::from("a");
    for _ in 0..40 {
        marks_short.push('\u{0301}');
    }
    cases.push(("marks-40", marks_short));

    let mut marks_long = String::from("e");
    for i in 0..85 {
        marks_long.push(if i % 3 == 0 { '\u{0323}' } else { '\u{0301}' });
    }
    // Trailing out-of-order CCC marks well past the 64-scalar window.
    marks_long.push('\u{0301}');
    marks_long.push('\u{0323}');
    marks_long.push('\u{0302}');
    marks_long.push('\u{0324}');
    cases.push(("marks-85-ooo", marks_long));

    // Detached and excessive marks across line breaks.
    let detached =
        "\u{0301}\u{0302}\n\u{0303}a\u{0300}\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\r\n\u{0323}";
    cases.push(("detached-excessive-marks", detached.to_owned()));

    // Blank substitutes: Egyptian, Braille, Music noteheads.
    let blanks = "\u{13440}a\u{13441}\u{2800}\u{2800}\u{1D159}\u{1D158}\u{1D15F}\u{13430}x\u{2801}\u{2800}\u{2802}";
    cases.push(("blank-substitutes", blanks.to_owned()));

    // Ideographic space with CJK & fullwidth ASCII, Ogham space with Ogham.
    let seps = "a\u{3000}b \u{FF21}\u{3000}\u{FF22} \u{4E2D}\u{3000}\u{6587} \u{1681}\u{1680}\u{1682} a\u{1680}b \u{3000}";
    cases.push(("cjk-ogham-separators", seps.to_owned()));

    // Word joiner + thin space / narrow NBSP brackets.
    let wj_thin = "a\u{2060}\u{2009}\u{2060}b \u{2060}\u{202F}\u{2060}c\u{202F}\u{2060}d \u{2009}\u{2060}\u{2009} \u{2060}";
    cases.push(("wj-thin-space", wj_thin.to_owned()));

    // BOM at offset 0 (Start::Input vs Start::Later) and mid-stream.
    let bom = "\u{FEFF}hello\u{FEFF}world\n\u{FEFF}\u{FEFF}end";
    cases.push(("bom-positions", bom.to_owned()));

    // Form feed with CRLF, LF, CR, NEL, LS, PS.
    let breaks = "a\r\n\u{000C}\r\nb\u{000C}\rc\nd\u{0085}e\u{2028}f\u{2029}g\r\r\n";
    cases.push(("line-breaks-ff", breaks.to_owned()));

    // Unit exponents U+00B2 / U+00B3 with marks and dots.
    let units = "m\u{00B2} m\u{00B3} m\u{00B2}\u{0301} m\u{00B2}.s\u{00B3} x\u{00B2} y\u{00B3}";
    cases.push(("unit-exponents", units.to_owned()));

    // Interleaved ZWSP, ZWNJ, ZWJ, WJ, marks, viramas, direction marks.
    let interleaved = "\u{200B}\u{200C}\u{200D}\u{2060}\u{0301}\u{094D}\u{200E}\u{200F}\
        \u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}\
        \u{0915}\u{094D}\u{200D}\u{0937}\u{0915}\u{094D}\u{200C}\
        a\u{200B}b \u{200B}\u{200B} \u{200C}\u{200D}\u{200C}";
    cases.push(("interleaved-invisibles", interleaved.to_owned()));

    // Word-final virama + ZWNJ and Arabic ligature control ZWJ+ZWNJ+ZWJ.
    let lig = "\u{0915}\u{094D}\u{200C} \u{0D15}\u{0D4D}\u{200C}\u{0D32} \
        \u{0628}\u{200D}\u{200C}\u{200D}\u{062A} \u{0628}\u{064E}\u{200C}\u{062A}";
    cases.push(("virama-zwnj-arabic-lig", lig.to_owned()));

    // Mongolian vowel separator U+180E with Hudum + FVS.
    let mong = "\u{1820}\u{180E}\u{1820} \u{1820}\u{180B}\u{180E}\u{1820} a\u{180E}b";
    cases.push(("mongolian-180e", mong.to_owned()));

    // RGI and non-RGI flag tag sequences.
    let flags = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}\
        \u{1F3F4}\u{E0067}\u{E0061}\u{E0031}\u{E007F}\
        \u{1F3F4}\u{E007A}\u{E007A}\u{E007A}\u{E007F}\
        hi\u{E0041}\u{E0042}\u{E007F}end";
    cases.push(("flag-tags", flags.to_owned()));

    // Emoji ZWJ chains and skin-tone modifiers mid-cluster.
    let emoji = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466} \
        \u{1F44B}\u{1F3FD} cp=\"\u{1F3FB}\" \u{2764}\u{FE0F} \u{2764}\u{FE0E} \
        \u{1F1FA}\u{1F1F8} \u{0031}\u{FE0F}\u{20E3}";
    cases.push(("emoji-zwj-chains", emoji.to_owned()));

    // Mixed-script words with unspaced-script insertions and joins_word transparent chars.
    let mixed = "abc\u{0430}def \u{0E01}\u{0E02}a\u{0E03} \u{4E2D}a\u{03B1}\u{6587} \
        foo\u{200C}\u{043E}bar test\u{0301}\u{0441}end \u{0645}a\u{062A}";
    cases.push(("mixed-script-words", mixed.to_owned()));

    // Hangul L+V, L+V+T, LV+T, uncomposed L + mark, and halfwidth voicing.
    let hangul = "\u{1100}\u{1161} \u{1100}\u{1161}\u{11A8} \u{AC00}\u{11A8} \
        \u{1100}\u{0301} \u{1100}a\u{0301} \u{FF76}\u{FF9E} \u{FF8A}\u{FF9F} a\u{FF9E} \u{FF9F}";
    cases.push(("hangul-halfwidth-voicing", hangul.to_owned()));

    // Arabic & Latin marked prefixes + controls + outer/repeated/line-end whitespace.
    let misc = "   \t  a   b   \n\u{0628}\u{064E}\u{0651}\u{0670} e\u{0301}\u{0302}\u{0303} \
        \u{0000}\u{0007}\u{000B}\u{001B}[31mhi\u{001B}[0m\u{007F}\u{0085}   ";
    cases.push(("arabic-latin-controls-ws", misc.to_owned()));

    // Source controls, bidi controls, styled alphanumerics, width variants, soft hyphens.
    let stateless = "a\u{00AD}b \u{202E}rtl\u{202C} \u{2066}iso\u{2069} \u{200E}x\u{200F} \
        \u{1D400}\u{1D41A} \u{FF41}\u{FF42} \u{FB01} \u{E000} \u{0378} \u{0001}\u{0008}";
    cases.push(("stateless-mix", stateless.to_owned()));

    // Verify every pathological generator respects the 2 KiB cap.
    for (name, s) in &cases {
        assert!(
            s.len() <= 2048,
            "pathological generator {name} exceeded 2 KiB ({} bytes)",
            s.len()
        );
    }
    cases
}

fn corpus_samples() -> Vec<(String, String)> {
    let mut out = Vec::new();

    // Conformance vectors (bounded).
    let vec_path = Path::new("spec/vectors/semantic-core-1.json");
    if let Ok(json) = std::fs::read_to_string(vec_path) {
        for (idx, s) in extract_json_text_fields(&json, 192, 24_576)
            .into_iter()
            .enumerate()
        {
            out.push((format!("semantic-vec-{idx}"), s));
        }
    }

    // attention-1.jsonl (first 128 lines).
    let attn_path = Path::new("tools/corpus/fixtures/attention-1.jsonl");
    if let Ok(content) = std::fs::read_to_string(attn_path) {
        for (idx, line) in content.lines().take(128).enumerate() {
            if let Some(s) = extract_json_text_fields(line, 1, 2048).into_iter().next() {
                out.push((format!("attention-{idx}"), s));
            }
        }
    }

    // Small text fixtures (<= 4 KiB UTF-8 prefix each).
    for name in [
        "arabic-script@1.txt",
        "cyrillic-text@1.txt",
        "east-asian-text@1.txt",
        "greek-text@1.txt",
        "latin-text@1.txt",
        "preset-matrix.txt",
        "residual-choices.txt",
    ] {
        let p = Path::new("tests/fixtures").join(name);
        if let Ok(bytes) = std::fs::read(p)
            && let Some(s) = utf8_prefix(&bytes, 4096)
        {
            out.push((format!("fixture-{name}"), s));
        }
    }

    // FLORES-200 samples if present (up to 10 diverse script files, <= 4 KiB prefix each).
    let flores_dir = Path::new("/corpora/flores-200/flores200_dataset/dev");
    for file in [
        "eng_Latn.dev",
        "arb_Arab.dev",
        "hin_Deva.dev",
        "zho_Hans.dev",
        "jpn_Jpan.dev",
        "kor_Hang.dev",
        "rus_Cyrl.dev",
        "ell_Grek.dev",
        "tha_Thai.dev",
        "mya_Mymr.dev",
    ] {
        let p = flores_dir.join(file);
        if let Ok(bytes) = std::fs::read(p)
            && let Some(s) = utf8_prefix(&bytes, 4096)
        {
            out.push((format!("flores-{file}"), s));
        }
    }

    // Repo-corpus samples if present (up to 4 files, <= 4 KiB prefix each).
    for rel in [
        "/corpora/repo-corpus/members.txt",
        "/corpora/repo-corpus/pool/candidates.toml",
        "/corpora/repo-corpus/pool/coverage.psv",
        "/corpora/repo-corpus/pool/run-pool.sh",
    ] {
        let p = Path::new(rel);
        if let Ok(bytes) = std::fs::read(p)
            && let Some(s) = utf8_prefix(&bytes, 4096)
        {
            out.push((format!("repo-{rel}"), s));
        }
    }

    out
}

fn build_restricted_repertoire() -> Option<Repertoire> {
    let mut packs: Option<PackSet> = None;
    let mut add_pack = |pack: PackId| match &mut packs {
        None => packs = Some(PackSet::single(pack)),
        Some(set) => set.insert(pack),
    };
    if cfg!(feature = "pack-arabic-script") {
        add_pack(PackId::ARABIC_SCRIPT_V1);
    }
    if cfg!(feature = "pack-east-asian-text") {
        add_pack(PackId::EAST_ASIAN_TEXT_V1);
    }
    if cfg!(feature = "pack-latin-text") {
        add_pack(PackId::LATIN_TEXT_V1);
    }
    let mut scalars = ScalarSet::empty();
    scalars
        .insert(ScalarSpan::single('\u{1F3F4}'))
        .expect("valid scalar");
    scalars
        .insert(ScalarSpan::single('\u{2603}'))
        .expect("valid scalar");
    if let Some(p) = packs {
        Some(Repertoire::packs_and_scalars(p, scalars))
    } else {
        Repertoire::scalars(scalars).ok()
    }
}

#[test]
fn chunk_invariance_pathological_all_rules_and_presets() {
    let edition = Edition::U18_0_2026;
    let inputs = pathological_inputs();

    // Every single available core@1 rule individually under both Start::Input and Start::Later.
    let available = available_rules_mask(edition);
    for (name, text) in &inputs {
        for &rule in RuleId::ALL {
            let mask = rule_bit(rule);
            if (available & mask) == 0 {
                continue;
            }
            for start in [Start::Input, Start::Later] {
                assert_chunk_invariant(
                    &format!("{name}/{}", rule.as_str()),
                    edition,
                    text,
                    start,
                    mask,
                    None,
                );
            }
        }
    }

    // Presets (source@1, prose@1, label@1).
    for (name, text) in &inputs {
        for preset in [PresetId::SOURCE_V1, PresetId::PROSE_V1, PresetId::LABEL_V1] {
            let mask = rule_mask_from_table(edition, &preset.table());
            for start in [Start::Input, Start::Later] {
                assert_chunk_invariant(
                    &format!("{name}/{}", preset.as_str()),
                    edition,
                    text,
                    start,
                    mask,
                    None,
                );
            }
        }
    }

    // All available rules + restricted repertoire (delegated & non-delegated).
    if let Some(rep) = build_restricted_repertoire() {
        let all_table = PresetId::LABEL_V1.table();
        for (del_name, delegated) in [
            ("delegated-label", DelegatedClasses::from_rules(&all_table)),
            ("delegated-none", DelegatedClasses::NONE),
        ] {
            for (name, text) in &inputs {
                for start in [Start::Input, Start::Later] {
                    assert_chunk_invariant(
                        &format!("{name}/all33+{del_name}"),
                        edition,
                        text,
                        start,
                        available,
                        Some((&rep, delegated)),
                    );
                }
            }
        }
    }
}

#[test]
fn chunk_invariance_vectors_fixtures_and_corpora() {
    let edition = Edition::U18_0_2026;
    let samples = corpus_samples();
    assert!(!samples.is_empty(), "expected at least one corpus sample");

    let available = available_rules_mask(edition);
    let rep = build_restricted_repertoire();
    let label_table = PresetId::LABEL_V1.table();
    let delegated_label = DelegatedClasses::from_rules(&label_table);

    for (name, text) in &samples {
        for preset in [PresetId::SOURCE_V1, PresetId::PROSE_V1, PresetId::LABEL_V1] {
            let mask = rule_mask_from_table(edition, &preset.table());
            assert_chunk_invariant(
                &format!("{name}/{}", preset.as_str()),
                edition,
                text,
                Start::Input,
                mask,
                None,
            );
        }
        if let Some(ref r) = rep {
            assert_chunk_invariant(
                &format!("{name}/all33+rep"),
                edition,
                text,
                Start::Input,
                available,
                Some((r, delegated_label)),
            );
        }
    }
}

#[test]
fn chunk_invariance_crosses_64kib_boundary() {
    let edition = Edition::U18_0_2026;
    let available = available_rules_mask(edition);
    // Mixed multi-byte/stateful block repeated past 64 KiB (bounded at ~70 KiB).
    let block = "alpha\u{00E9} \u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645} \
        \u{0915}\u{094D}\u{200D}\u{0937} \u{1F44B}\u{1F3FD} \u{4E2D}\u{3000}\u{6587} \
        a\u{2060}\u{2009}\u{2060}b e\u{0301}\u{0323} \u{1100}\u{1161}\u{11A8} \
        foo\u{0430}bar\r\n";
    let mut big = String::with_capacity(72_000);
    while big.len() + block.len() <= 70_000 {
        big.push_str(block);
    }
    assert!(big.len() > 65_536 && big.len() <= 70_000);

    let bytes = big.as_bytes();
    let whole_range = 0..bytes.len();
    let whole = std::slice::from_ref(&whole_range);
    let s64k = splits_fixed(bytes.len(), 65_536);
    let slf = splits_after_lf(bytes);
    let s7 = splits_fixed(bytes.len(), 7);
    let s1 = splits_fixed(bytes.len(), 1);
    let sgraph = splits_grapheme(edition, &big);
    assert!(s64k.len() >= 2, "expected at least two 64 KiB chunks");

    let rep = build_restricted_repertoire();
    let label_table = PresetId::LABEL_V1.table();
    let delegated_label = DelegatedClasses::from_rules(&label_table);
    let rep_arg = rep.as_ref().map(|r| (r, delegated_label));

    let baseline = run_streamed(edition, &big, Start::Input, available, rep_arg, whole);
    for (strategy, splits) in [
        ("64KiB", &s64k),
        ("line-feed", &slf),
        ("7-byte", &s7),
        ("grapheme", &sgraph),
        ("1-byte", &s1),
    ] {
        let actual = run_streamed(edition, &big, Start::Input, available, rep_arg, splits);
        assert_eq!(
            actual,
            baseline,
            "64 KiB cross-boundary mismatch ({strategy}, len={})",
            bytes.len()
        );
    }

    let mut fused_sorted = baseline;
    fused_sorted.sort_by_key(RecordedEvent::sort_key);
    let mut per_sorted = run_per_matcher(edition, &big, Start::Input, available, rep_arg);
    per_sorted.sort_by_key(RecordedEvent::sort_key);
    assert_eq!(fused_sorted, per_sorted, "64 KiB fused vs per-matcher");
}
