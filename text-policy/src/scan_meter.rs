//! Bytes the scanning loops examine, counted in tests and fuzzing only.
//!
//! Every quadratic found in the engine had one shape: a scan that dropped its progress and
//! restarted from an earlier point. Each scanning loop adds the bytes it reads here, so a test can
//! hold the total to a small multiple of the input whatever the input's shape, and a restart of any
//! loop shows as growth. Without `cfg(test)` or the `unstable-fuzz-oracle` feature, the count
//! is not compiled.

#[cfg(any(test, feature = "unstable-fuzz-oracle"))]
thread_local! {
    static EXAMINED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Count `bytes` more bytes read by a scanning loop on this thread.
#[cfg(any(test, feature = "unstable-fuzz-oracle"))]
#[inline]
pub(crate) fn add(bytes: usize) {
    EXAMINED.with(|c| {
        c.set(
            c.get()
                .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX)),
        )
    });
}

/// Count the bytes a scanning loop read. Outside tests and fuzzing the statement is not compiled
/// at all, so release code is the same as without it.
macro_rules! examined {
    ($bytes:expr) => {
        #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
        $crate::scan_meter::add($bytes);
    };
}
pub(crate) use examined;

/// The bytes counted on this thread since the last call, resetting the count. Test builds without
/// the data features have no reader.
#[cfg(any(test, feature = "unstable-fuzz-oracle"))]
#[cfg_attr(not(feature = "unstable-fuzz-oracle"), allow(dead_code))]
pub fn take() -> u64 {
    EXAMINED.with(|c| c.replace(0))
}

// Review and the presets need the anatomy tables and both data features.
#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "anatomy",
    feature = "emoji-data",
    feature = "ivd-data"
))]
#[allow(clippy::unwrap_used, clippy::panic, clippy::cast_precision_loss)]
mod tests {
    use super::take;
    use crate::inspection::review::{Medium, ReviewRequest, ReviewStream, review};
    use crate::stream::{AdmitStream, StreamEncoding, StreamOptions};
    use crate::{Edition, Input, OperationError, Options, Policy, PolicyBuilder, PresetId};

    const EDITION: Edition = Edition::U18_0_2026;
    /// Bytes the loops may examine per input byte. The worst shapes read about 23 (a long
    /// mixed-script word under prose@1, U+200B every other byte under label@1, tab indentation in
    /// review); a cold path that re-validated a 64-byte probe per scalar read 65.
    const PER_BYTE: f64 = 32.0;
    /// Growth allowed when the input grows 4x: linear is 4, a restart that re-reads what came
    /// before is about 16.
    const GROWTH: f64 = 5.0;
    const SMALL: usize = 16 << 10;

    /// `unit` repeated to `size` bytes after `prefix`, then `suffix`.
    fn shape(prefix: &str, unit: &str, suffix: &str, size: usize) -> Vec<u8> {
        let mut out = String::from(prefix);
        while out.len() + unit.len() + suffix.len() <= size {
            out.push_str(unit);
        }
        out.push_str(suffix);
        out.into_bytes()
    }

    /// One word: `a` to half of `size`, then `separator`, then `b`, as the open-word cliff took.
    fn halves(separator: &str, size: usize) -> Vec<u8> {
        let half = (size - separator.len()) / 2;
        format!("{}{separator}{}", "a".repeat(half), "b".repeat(half)).into_bytes()
    }

    /// The shapes the week's quadratics took, and the growth suite's skim classes.
    fn shapes(size: usize) -> Vec<(&'static str, Vec<u8>)> {
        let zwsp = "\u{200B}";
        vec![
            (
                "clean lines",
                shape(
                    "",
                    "The quick brown fox jumps over the lazy dog.\n",
                    "",
                    size,
                ),
            ),
            ("spaces then exception", shape("a", " ", zwsp, size)),
            ("Cyrillic then exception", shape("", "\u{0430}", zwsp, size)),
            ("Arabic then exception", shape("", "\u{0628}", zwsp, size)),
            ("CJK then exception", shape("", "\u{4E2D}", zwsp, size)),
            ("Hangul then exception", shape("", "\u{AC00}", zwsp, size)),
            (
                "Devanagari then exception",
                shape("", "\u{0915}\u{093E}", zwsp, size),
            ),
            ("alternating U+200B", shape("", "a\u{200B}b\n", "", size)),
            (
                "finding-dense",
                shape("", "a\u{200B}\u{00A0}\r\n", "", size),
            ),
            (
                "Latin-1 every few bytes",
                shape("", "p\u{00E4}iv\u{00E4} ", "", size),
            ),
            ("one long word", shape("", "d", "u", size)),
            ("long word split by a", halves("a", size)),
            ("long word split by U+200B", halves("\u{200B}", size)),
            ("long word turning Cyrillic", halves("\u{0430}", size)),
            (
                "long word with U+200B",
                shape("", "dddddddd\u{200B}", "", size),
            ),
            ("long mixed-script word", shape("", "a\u{0430}", "", size)),
            (
                "mixed-script pairs",
                shape("", "aa\u{0430}\u{0430}", "", size),
            ),
            ("mixed-script digits", shape("", "a\u{0430}11111", "", size)),
            (
                "failed word non-boring",
                shape("a\u{0430}", "\u{0430}\u{0301}", "\u{0431}", size),
            ),
            (
                "word turning mixed at its end",
                shape("", "a", "\u{0430}", size),
            ),
            ("trailing spaces", shape("x", " ", "", size)),
            (
                "indented JSON",
                shape("{\n", "    \"key\": \"value\",\n", "}\n", size),
            ),
            ("one leading run", shape("x\n", " ", "x\n", size)),
            ("blank indented lines", shape("", "        \n", "", size)),
            ("tab indentation", shape("", "\t\tx = 1;\n", "", size)),
            (
                "tab-indented HTML",
                shape(
                    "<html>\n",
                    "\t\t<div>\n\t\t\t<p>Teksti\u{00E4} rivill\u{00E4}.</p>\n\t\t</div>\n",
                    "</html>\n",
                    size,
                ),
            ),
            (
                "mixed tab/space indent",
                shape("a\n", "\t  x = 1;\n  \ty = 2;\n", "", size),
            ),
            ("blank tab lines", shape("", "\t\t\n", "", size)),
            ("interior tab runs", shape("", "a\t\t\tb\n", "", size)),
            ("combining marks", shape("e", "\u{0301}", "", size)),
        ]
    }

    #[derive(Clone, Copy, Debug)]
    enum Entry {
        Review,
        ReviewBytes,
        ReviewUtf16,
        ReviewChunks(usize),
        Admit(PresetId),
        AdmitBytes(PresetId),
        AdmitChunks(PresetId, usize),
    }

    fn entries() -> Vec<Entry> {
        let mut out = vec![
            Entry::Review,
            Entry::ReviewBytes,
            Entry::ReviewUtf16,
            Entry::ReviewChunks(1 << 10),
            Entry::ReviewChunks(7),
            Entry::ReviewChunks(1),
        ];
        for preset in [PresetId::PROSE_V1, PresetId::LABEL_V1, PresetId::SOURCE_V1] {
            out.push(Entry::Admit(preset));
            out.push(Entry::AdmitBytes(preset));
            out.push(Entry::AdmitChunks(preset, 1 << 10));
            out.push(Entry::AdmitChunks(preset, 7));
        }
        out
    }

    fn options(len: usize) -> Options {
        Options::for_max_input(4 * len as u64 + 64).with_storage_bytes(64 << 20)
    }

    /// Bytes examined running `entry` on `bytes`; the outcome does not matter, only the work.
    fn examined_by(entry: Entry, bytes: &[u8]) -> u64 {
        let request = ReviewRequest::new(EDITION, Medium::File).unwrap();
        let text = std::str::from_utf8(bytes).unwrap();
        let policy = |preset: PresetId| -> Policy {
            PolicyBuilder::new(EDITION).preset(preset).build().unwrap()
        };
        let built = match entry {
            Entry::Admit(p) | Entry::AdmitBytes(p) | Entry::AdmitChunks(p, _) => Some(policy(p)),
            _ => None,
        };
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = take();
        match entry {
            Entry::Review => drop(review(Input::Str(text), &request, &options(bytes.len()))),
            Entry::ReviewBytes => {
                drop(review(
                    Input::Utf8Bytes(bytes),
                    &request,
                    &options(bytes.len()),
                ));
            }
            Entry::ReviewUtf16 => {
                drop(review(
                    Input::Utf16LeBytes(&utf16),
                    &request,
                    &options(utf16.len()),
                ));
            }
            Entry::ReviewChunks(size) => {
                let mut stream =
                    ReviewStream::new(request, StreamEncoding::Utf8, options(bytes.len()));
                for chunk in bytes.chunks(size) {
                    stream.feed(chunk).unwrap();
                }
                drop(stream.finish());
            }
            Entry::Admit(_) => {
                let policy = built.as_ref().unwrap();
                drop(policy.admit(Input::Str(text), &options(bytes.len())));
            }
            Entry::AdmitBytes(_) => {
                let policy = built.as_ref().unwrap();
                drop(policy.admit(Input::Utf8Bytes(bytes), &options(bytes.len())));
            }
            Entry::AdmitChunks(_, size) => {
                let policy = built.as_ref().unwrap();
                let mut sink = |_: &str| -> Result<(), OperationError> { Ok(()) };
                let opts = StreamOptions::new().with_storage_bytes(64 << 20);
                let mut stream = AdmitStream::new(policy, StreamEncoding::Utf8, opts, &mut sink);
                for chunk in bytes.chunks(size) {
                    if stream.feed(chunk).is_err() {
                        break;
                    }
                }
                drop(stream.finish());
            }
        }
        take()
    }

    /// The bound: at the larger size at most `PER_BYTE` bytes examined per input byte, and growth
    /// from the smaller size no more than linear.
    fn check(small_len: usize, small: u64, large_len: usize, large: u64) -> Result<(), String> {
        let per_byte = large as f64 / large_len as f64;
        let growth = large as f64 / small.max(1) as f64;
        let len_growth = large_len as f64 / small_len as f64;
        if per_byte > PER_BYTE {
            return Err(format!("{per_byte:.1} bytes examined per input byte"));
        }
        if growth > GROWTH * len_growth / 4.0 {
            return Err(format!(
                "{growth:.2}x bytes examined for {len_growth:.2}x input"
            ));
        }
        Ok(())
    }

    #[test]
    fn scans_examine_each_input_byte_a_bounded_number_of_times() {
        let small = shapes(SMALL);
        let large = shapes(4 * SMALL);
        let mut failures = Vec::new();
        for ((name, s), (_, l)) in small.iter().zip(&large) {
            let mut worst = (0.0f64, Entry::Review);
            for entry in entries() {
                let (es, el) = (examined_by(entry, s), examined_by(entry, l));
                let per_byte = el as f64 / l.len() as f64;
                if per_byte > worst.0 {
                    worst = (per_byte, entry);
                }
                if let Err(why) = check(s.len(), es, l.len(), el) {
                    failures.push(format!("{name}, {entry:?}: {why} ({es} then {el})"));
                }
            }
            eprintln!(
                "{name:26} at most {:5.2} bytes examined per byte ({:?})",
                worst.0, worst.1
            );
        }
        assert!(
            failures.is_empty(),
            "scans restart:\n{}",
            failures.join("\n")
        );
    }

    /// The check must reject a scan that restarts: here the real span scanner, run again from
    /// the start of the input at every line, as a restart would.
    #[test]
    fn a_restarting_scan_fails_the_bound() {
        let run = |bytes: &[u8]| -> u64 {
            let _ = take();
            for (end, _) in bytes.iter().enumerate().filter(|&(_, &b)| b == b'\n') {
                let prefix = bytes.get(..end).unwrap_or_default();
                let _ = crate::simd::scan_ascii_span(prefix, true, false, true, true, true, false);
            }
            take()
        };
        let line = "The quick brown fox jumps over the lazy dog.\n";
        let (s, l) = (shape("", line, "", SMALL), shape("", line, "", 4 * SMALL));
        let (es, el) = (run(&s), run(&l));
        assert!(
            check(s.len(), es, l.len(), el).is_err(),
            "a restart from the start passed the bound ({es} then {el})"
        );
        // The same scanner run once passes.
        let once = |bytes: &[u8]| -> u64 {
            let _ = take();
            let _ = crate::simd::scan_ascii_span(bytes, true, false, true, true, true, false);
            take()
        };
        let (es, el) = (once(&s), once(&l));
        assert_eq!(check(s.len(), es, l.len(), el), Ok(()));
    }
}
