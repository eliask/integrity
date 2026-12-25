//! Blocked-SIMD ASCII and paged singleton clean-text fast paths for `prose@1` and `label@1`.
//!
//! These fast paths certify clean `Pass` outcomes only (zero repairs, zero refusals).
//! On any miss, repair, contextual trigger, or limit risk, they fall back cleanly
//! and deterministically to the full admission run. The tables come from the
//! policy's edition.

use crate::accounting::require_output_bytes;
use crate::editions::PolicyTables;
use crate::matchers::joins_word;
use crate::profile::CompiledPlan;
use crate::{Counts, Edition, Exhaustion, PackId, PackSet, PresetId, Repertoire, Unit};

const BLOCK: usize = 256;
const LATIN_FAMILY_MASK: u8 = 0b11_1001;

pub(crate) struct CleanCert {
    pub(crate) counts: Counts,
}

enum AsciiScan {
    CleanAscii,
    Fallback(usize),
    DirectRunCore,
}

pub(crate) fn try_clean_fast_path(
    plan: &CompiledPlan,
    repertoire: &Repertoire,
    decoded: &str,
    output_limit: u64,
) -> Result<Option<CleanCert>, Exhaustion> {
    let Some(field) = plan.clean_field_kind else {
        return Ok(None);
    };
    // Bare scalar-list repertoires do not include shared symbols or Latin letters, so skip the
    // clean fast path. Packs+scalars remain sound by monotonicity.
    if !repertoire.is_unrestricted() && repertoire.pack_set().is_none() {
        return Ok(None);
    }
    let packs = repertoire.pack_set();

    let total_bytes = u64::try_from(decoded.len()).unwrap_or(u64::MAX);
    if plan
        .max_limits
        .get(Unit::Bytes as usize)
        .copied()
        .flatten()
        .is_some_and(|max| total_bytes > max)
    {
        return Ok(None);
    }

    if decoded.is_empty() {
        if plan.min_limits.iter().flatten().any(|&min| min > 0) {
            return Ok(None);
        }
        require_output_bytes(0, output_limit)?;
        return Ok(Some(CleanCert {
            counts: Counts {
                bytes: 0,
                scalars: 0,
                utf16_units: 0,
                graphemes: 0,
                unicode_version: plan.edition.unicode_version(),
            },
        }));
    }

    let is_source = field == PresetId::SOURCE_V1;
    let is_label = field == PresetId::LABEL_V1;
    let ascii_admits_latin = packs.is_none_or(|p| p.contains(PackId::LATIN_TEXT_V1));
    let (scalars, utf16_units, graphemes) = if is_source {
        if !ascii_admits_latin {
            return Ok(None);
        }
        let Some(crlf_count) = scan_ascii_source(decoded.as_bytes())? else {
            return Ok(None);
        };
        let len = decoded.len();
        (len, len, len.saturating_sub(crlf_count))
    } else if ascii_admits_latin {
        match scan_ascii_blocked(decoded.as_bytes(), is_label)? {
            AsciiScan::CleanAscii => (decoded.len(), decoded.len(), decoded.len()),
            AsciiScan::DirectRunCore => return Ok(None),
            AsciiScan::Fallback(clean_end) => {
                let Some((s, u)) =
                    scan_singleton_from(plan.edition, decoded, clean_end, is_label, packs)?
                else {
                    return Ok(None);
                };
                (s, u, s)
            }
        }
    } else {
        let Some((s, u)) = scan_singleton_from(plan.edition, decoded, 0, is_label, packs)? else {
            return Ok(None);
        };
        (s, u, s)
    };

    let scalars_u64 = u64::try_from(scalars).unwrap_or(u64::MAX);
    let utf16_u64 = u64::try_from(utf16_units).unwrap_or(u64::MAX);
    let graphemes_u64 = u64::try_from(graphemes).unwrap_or(u64::MAX);
    let vals = [total_bytes, scalars_u64, utf16_u64, graphemes_u64];
    for (i, &val) in vals.iter().enumerate() {
        if plan
            .max_limits
            .get(i)
            .copied()
            .flatten()
            .is_some_and(|max| val > max)
        {
            return Ok(None);
        }
        if plan
            .min_limits
            .get(i)
            .copied()
            .flatten()
            .is_some_and(|min| val < min)
        {
            return Ok(None);
        }
    }

    require_output_bytes(total_bytes, output_limit)?;

    Ok(Some(CleanCert {
        counts: Counts {
            bytes: decoded.len(),
            scalars,
            utf16_units,
            graphemes,
            unicode_version: plan.edition.unicode_version(),
        },
    }))
}

pub(crate) fn reduce_pairs_source(prev: &[u8], curr: &[u8]) -> (bool, usize) {
    let mut acc = [0u8; 32];
    let mut cr_acc = [0u8; 32];
    let (p_chunks, p_rem) = prev.as_chunks::<32>();
    let (c_chunks, c_rem) = curr.as_chunks::<32>();
    // BLOCK is 256 (8 chunks of 32), so each lane holds at most 8 and wrapping_add never wraps.
    // Using wrapping_add avoids per-byte overflow-check branches under release overflow-checks.
    for (p_arr, c_arr) in p_chunks.iter().zip(c_chunks.iter()) {
        for (((dst, cr_dst), &p), &x) in acc
            .iter_mut()
            .zip(cr_acc.iter_mut())
            .zip(p_arr.iter())
            .zip(c_arr.iter())
        {
            let outside = u8::from(x.wrapping_sub(32) > 94)
                & u8::from(x != b'\n')
                & u8::from(x != b'\t')
                & u8::from(x != b'\r');
            let is_cr = u8::from(p == b'\r');
            let bad_cr = is_cr & u8::from(x != b'\n');
            *dst |= outside | bad_cr;
            *cr_dst = cr_dst.wrapping_add(is_cr);
        }
    }
    let mut bad = 0u8;
    let mut cr_total = 0usize;
    for (&v, &cr) in acc.iter().zip(cr_acc.iter()) {
        bad |= v;
        cr_total = cr_total.wrapping_add(usize::from(cr));
    }
    for (&p, &x) in p_rem.iter().zip(c_rem.iter()) {
        let outside = u8::from(x.wrapping_sub(32) > 94)
            & u8::from(x != b'\n')
            & u8::from(x != b'\t')
            & u8::from(x != b'\r');
        let is_cr = u8::from(p == b'\r');
        let bad_cr = is_cr & u8::from(x != b'\n');
        bad |= outside | bad_cr;
        cr_total = cr_total.wrapping_add(usize::from(is_cr));
    }
    (bad != 0, cr_total)
}

/// Certify `bytes` for `source@1`: printable ASCII `0x20..=0x7E`, `U+000A`, `U+0009`, and
/// `U+000D U+000A` pairs. Returns the count of `CR LF` pairs on success.
fn scan_ascii_source(bytes: &[u8]) -> Result<Option<usize>, Exhaustion> {
    let n = bytes.len();
    let Some(&b0) = bytes.first() else {
        return Ok(Some(0));
    };
    if b0.wrapping_sub(32) > 94 && b0 != b'\n' && b0 != b'\t' && b0 != b'\r' {
        return Ok(None);
    }
    if bytes.last() == Some(&b'\r') {
        return Ok(None);
    }

    let mut crlf_count = 0usize;
    let mut i = 1usize;
    while n - i >= BLOCK {
        let end = i + BLOCK;
        let (Some(prev), Some(curr)) = (bytes.get(i - 1..end - 1), bytes.get(i..end)) else {
            return Err(Exhaustion::Internal);
        };
        let (bad, cr) = reduce_pairs_source(prev, curr);
        if bad {
            return Ok(None);
        }
        crlf_count += cr;
        i = end;
    }
    if i < n {
        let (Some(prev), Some(curr)) = (bytes.get(i - 1..n - 1), bytes.get(i..n)) else {
            return Err(Exhaustion::Internal);
        };
        let (bad, cr) = reduce_pairs_source(prev, curr);
        if bad {
            return Ok(None);
        }
        crlf_count += cr;
    }
    Ok(Some(crlf_count))
}

pub(crate) fn reduce_pairs_prose(prev: &[u8], curr: &[u8]) -> bool {
    let mut acc = [0u8; 32];
    let (p_chunks, p_rem) = prev.as_chunks::<32>();
    let (c_chunks, c_rem) = curr.as_chunks::<32>();
    for (p_arr, c_arr) in p_chunks.iter().zip(c_chunks.iter()) {
        for ((dst, &p), &x) in acc.iter_mut().zip(p_arr.iter()).zip(c_arr.iter()) {
            let outside = u8::from(x.wrapping_sub(32) > 94);
            let prev_space = u8::from(p == b' ');
            let not_lf = u8::from(x != b'\n');
            *dst |= outside & (prev_space | not_lf);
        }
    }
    let mut bad = 0u8;
    for &v in &acc {
        bad |= v;
    }
    for (&p, &x) in p_rem.iter().zip(c_rem.iter()) {
        let outside = u8::from(x.wrapping_sub(32) > 94);
        let prev_space = u8::from(p == b' ');
        let not_lf = u8::from(x != b'\n');
        bad |= outside & (prev_space | not_lf);
    }
    bad != 0
}

pub(crate) fn reduce_pairs_label(prev: &[u8], curr: &[u8]) -> bool {
    let mut acc = [0u8; 32];
    let (p_chunks, p_rem) = prev.as_chunks::<32>();
    let (c_chunks, c_rem) = curr.as_chunks::<32>();
    for (p_arr, c_arr) in p_chunks.iter().zip(c_chunks.iter()) {
        for ((dst, &p), &x) in acc.iter_mut().zip(p_arr.iter()).zip(c_arr.iter()) {
            let outside = u8::from(x.wrapping_sub(32) > 94);
            let prev_space = u8::from(p == b' ');
            let is_space = u8::from(x == b' ');
            *dst |= outside | (prev_space & is_space);
        }
    }
    let mut bad = 0u8;
    for &v in &acc {
        bad |= v;
    }
    for (&p, &x) in p_rem.iter().zip(c_rem.iter()) {
        let outside = u8::from(x.wrapping_sub(32) > 94);
        let prev_space = u8::from(p == b' ');
        let is_space = u8::from(x == b' ');
        bad |= outside | (prev_space & is_space);
    }
    bad != 0
}

#[inline]
fn reduce_pairs_bad(prev: &[u8], curr: &[u8], is_label: bool) -> bool {
    if is_label {
        reduce_pairs_label(prev, curr)
    } else {
        reduce_pairs_prose(prev, curr)
    }
}

fn scan_ascii_blocked(bytes: &[u8], is_label: bool) -> Result<AsciiScan, Exhaustion> {
    let n = bytes.len();
    let Some(&b0) = bytes.first() else {
        return Ok(AsciiScan::CleanAscii);
    };
    if is_label {
        if b0 == b' ' {
            return Ok(AsciiScan::DirectRunCore);
        }
        if b0.wrapping_sub(33) > 93 {
            return Ok(if b0 < 128 {
                AsciiScan::DirectRunCore
            } else {
                AsciiScan::Fallback(0)
            });
        }
    } else if b0 != b'\n' && b0.wrapping_sub(32) > 94 {
        return Ok(if b0 < 128 {
            AsciiScan::DirectRunCore
        } else {
            AsciiScan::Fallback(0)
        });
    }

    let mut i = 1usize;
    while n - i >= BLOCK {
        let end = i + BLOCK;
        let (Some(prev), Some(curr)) = (bytes.get(i - 1..end - 1), bytes.get(i..end)) else {
            return Err(Exhaustion::Internal);
        };
        if reduce_pairs_bad(prev, curr, is_label) {
            return Ok(AsciiScan::Fallback(i));
        }
        i = end;
    }
    if i < n {
        let (Some(prev), Some(curr)) = (bytes.get(i - 1..n - 1), bytes.get(i..n)) else {
            return Err(Exhaustion::Internal);
        };
        if reduce_pairs_bad(prev, curr, is_label) {
            return Ok(AsciiScan::Fallback(i));
        }
    }

    if bytes.last() == Some(&b' ') {
        return Ok(AsciiScan::DirectRunCore);
    }
    Ok(AsciiScan::CleanAscii)
}

#[cfg(feature = "pack-latin-text")]
#[inline]
pub(crate) fn latin_clean_contains(tables: &PolicyTables, scalar: char) -> bool {
    let cp = u32::from(scalar);
    let Some(&id) = tables.latin_clean_index.get((cp >> 9) as usize) else {
        return false;
    };
    let Some(page) = tables.latin_clean_pages.get(usize::from(id)) else {
        return false;
    };
    let Some(&byte) = page.get(((cp >> 3) & 63) as usize) else {
        return false;
    };
    (byte & (1u8 << (cp & 7))) != 0
}

/// The packs whose clean singletons a row marks, by bit (the row layout of
/// tools/generate_policy.py).
const ROW_PACKS: [PackId; 4] = [
    PackId::EAST_ASIAN_TEXT_V1,
    PackId::CYRILLIC_TEXT_V1,
    PackId::GREEK_TEXT_V1,
    PackId::LATIN_TEXT_V1,
];

#[inline]
pub(crate) fn singleton_clean_row(tables: &PolicyTables, scalar: char) -> u16 {
    let cp = u32::from(scalar);
    let Some(&top) = tables.singleton_clean_top.get((cp >> 9) as usize) else {
        return 0;
    };
    let mid_idx = (usize::from(top) << 5) | (((cp >> 4) & 31) as usize);
    let Some(&page) = tables.singleton_clean_mid.get(mid_idx) else {
        return 0;
    };
    let page_idx = (usize::from(page) << 4) | ((cp & 15) as usize);
    let Some(&row_id) = tables.singleton_clean_pages.get(page_idx) else {
        return 0;
    };
    tables
        .singleton_clean_values
        .get(usize::from(row_id))
        .copied()
        .unwrap_or(0)
}

/// Whether `label@1` repairs `ch` with `latin-ligatures@1`. The singleton tables serve both
/// presets, and `prose@1` keeps ligatures, so `label@1` leaves the fast path at one here.
pub(crate) fn is_latin_ligature(tables: &PolicyTables, ch: char) -> bool {
    tables
        .latin_ligatures
        .iter()
        .any(|&(ligature, _)| ligature == u32::from(ch))
}

fn scan_singleton_from(
    edition: Edition,
    text: &str,
    clean_end: usize,
    is_label: bool,
    packs: Option<&PackSet>,
) -> Result<Option<(usize, usize)>, Exhaustion> {
    let tables = edition.tables();
    let Some(tail) = text.get(clean_end..) else {
        return Err(Exhaustion::Internal);
    };
    let mut scalars = clean_end;
    let mut utf16_units = clean_end;
    let prev_byte = clean_end
        .checked_sub(1)
        .and_then(|idx| text.as_bytes().get(idx).copied());
    let mut prev_char = prev_byte.map(char::from);

    #[cfg(feature = "pack-latin-text")]
    if packs.is_some_and(|p| p.is_latin_only()) {
        for ch in tail.chars() {
            if !latin_clean_contains(tables, ch) {
                return Ok(None);
            }
            if is_label {
                if ch == '\n'
                    || (ch == ' ' && matches!(prev_char, None | Some(' ')))
                    || is_latin_ligature(tables, ch)
                {
                    return Ok(None);
                }
            } else if ch == '\n' && prev_char == Some(' ') {
                return Ok(None);
            }
            prev_char = Some(ch);
            scalars += 1;
            utf16_units += ch.len_utf16();
        }
        if prev_char == Some(' ') {
            return Ok(None);
        }
        return Ok(Some((scalars, utf16_units)));
    }

    // Letters of a selected pack the rows do not mark leave the fast path.
    let mut selected_mask = 0u16;
    for (bit, pack) in ROW_PACKS.into_iter().enumerate() {
        if packs.is_none_or(|p| p.contains(pack)) {
            selected_mask |= 1 << bit;
        }
    }
    // Digits and underscores stay inside a word (`mixed-script-words@1`), so the clean prefix
    // continues a Latin word when its last byte before them is a letter.
    let word_byte = text
        .as_bytes()
        .get(..clean_end)
        .and_then(|prefix| {
            prefix
                .iter()
                .rev()
                .find(|b| !(b.is_ascii_digit() || **b == b'_'))
        })
        .copied();
    let mut family_mask = if word_byte.is_some_and(|b| b.is_ascii_alphabetic()) {
        LATIN_FAMILY_MASK
    } else {
        0x3F
    };
    for ch in tail.chars() {
        let row = singleton_clean_row(tables, ch);
        if (row & selected_mask) == 0 {
            return Ok(None);
        }
        if is_label {
            if ch == '\n'
                || (ch == ' ' && matches!(prev_char, None | Some(' ')))
                || is_latin_ligature(tables, ch)
            {
                return Ok(None);
            }
        } else if ch == '\n' && prev_char == Some(' ') {
            return Ok(None);
        }
        if (row & (1 << 10)) != 0 {
            family_mask &= ((row >> 4) & 0x3F) as u8;
            if family_mask == 0 {
                return Ok(None);
            }
        } else if !joins_word(edition, ch) {
            family_mask = 0x3F;
        }
        prev_char = Some(ch);
        scalars += 1;
        utf16_units += ch.len_utf16();
    }

    if prev_char == Some(' ') {
        return Ok(None);
    }
    Ok(Some((scalars, utf16_units)))
}

#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-arabic-script",
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
))]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use crate::admission::{Modes, admit_with_modes};
    use crate::{
        BomMode, Edition, Input, LimitBounds, Options, PackId, PolicyBuilder, PresetId, Repertoire,
        Unit,
    };

    fn check_source_diff(bytes: &[u8], repertoires: &[Repertoire], bom: BomMode) {
        let opts = Options::for_max_input(1_000_000);
        for rep in repertoires {
            let policy = PolicyBuilder::new(Edition::U18_0_2026)
                .preset(PresetId::SOURCE_V1)
                .bom(bom)
                .repertoire(rep.clone())
                .build()
                .unwrap();
            let fast = admit_with_modes(
                &policy,
                Input::utf8_bytes(bytes),
                &opts,
                Modes {
                    fast_path: true,
                    nfc_closure_skip: true,
                },
            );
            let full = admit_with_modes(
                &policy,
                Input::utf8_bytes(bytes),
                &opts,
                Modes {
                    fast_path: false,
                    nfc_closure_skip: true,
                },
            );
            assert_eq!(fast, full, "mismatch for rep={rep:?} bom={bom:?}");
        }
    }

    #[test]
    fn source_v1_fast_path_matches_full_path_on_edges_and_limits() {
        let repertoires = [
            Repertoire::unrestricted(),
            Repertoire::packs(PackId::LATIN_TEXT_V1.into()),
            Repertoire::packs(PackId::CYRILLIC_TEXT_V1.into()),
        ];
        let edge_255_cr = format!("{}\r\n", "a".repeat(255));
        let edge_256_cr = format!("{}\r\n", "a".repeat(256));
        let edge_257_cr = format!("{}\r\n", "a".repeat(257));
        let edge_512_mix = format!("{}\t{}\r\n{}\n", "x".repeat(254), "y".repeat(255), "z");
        let edge_late_nul = format!("{}\0{}", "a".repeat(300), "b".repeat(10));
        let edge_late_nonascii = format!("{}\u{00E9}{}", "a".repeat(300), "b".repeat(10));
        let edge_late_cr = format!("{}\r{}", "a".repeat(300), "b");
        let edges: &[&[u8]] = &[
            b"",
            b" ",
            b"  ",
            b"a ",
            b" a",
            b"\n",
            b"\t",
            b"\r",
            b"\r\n",
            b"\r\r\n",
            b"\r\n\r",
            b"\x0C",
            b"\x0C\n",
            b"\n\x0C\r\n",
            b" \x0C\n",
            b"a\r\nb\r\n",
            b"a\tb\nc\r\nd ",
            b"\xEF\xBB\xBFa\tb\r\n",
            b"\xEF\xBB\xBF#!a\tb\r\n",
            b"\xFF",
            edge_255_cr.as_bytes(),
            edge_256_cr.as_bytes(),
            edge_257_cr.as_bytes(),
            edge_512_mix.as_bytes(),
            edge_late_nul.as_bytes(),
            edge_late_nonascii.as_bytes(),
            edge_late_cr.as_bytes(),
        ];
        for &bytes in edges {
            check_source_diff(bytes, &repertoires, BomMode::Text);
            check_source_diff(bytes, &repertoires, BomMode::StripEncodedSignature);
        }

        // Limits around graphemes != scalars when CRLF is present.
        let crlf_text = "a\r\nb\r\nc";
        let opts = Options::for_max_input(1024);
        for unit in Unit::ALL {
            for bound in 0..=8u64 {
                for limits in [
                    LimitBounds {
                        min: None,
                        max: Some(bound),
                    },
                    LimitBounds {
                        min: Some(bound),
                        max: None,
                    },
                ] {
                    let policy = PolicyBuilder::new(Edition::U18_0_2026)
                        .preset(PresetId::SOURCE_V1)
                        .repertoire(Repertoire::unrestricted())
                        .limit(unit, limits)
                        .build()
                        .unwrap();
                    let fast = admit_with_modes(
                        &policy,
                        Input::str(crlf_text),
                        &opts,
                        Modes {
                            fast_path: true,
                            nfc_closure_skip: true,
                        },
                    );
                    let full = admit_with_modes(
                        &policy,
                        Input::str(crlf_text),
                        &opts,
                        Modes {
                            fast_path: false,
                            nfc_closure_skip: true,
                        },
                    );
                    assert_eq!(fast, full, "limit mismatch {unit:?} {limits:?}");
                }
            }
        }
    }

    #[test]
    fn source_v1_fast_path_matches_full_path_on_vectors_and_corpora() {
        let repertoires = [
            Repertoire::unrestricted(),
            Repertoire::packs(PackId::LATIN_TEXT_V1.into()),
        ];

        // Conformance vectors JSON text (contains ASCII, JSON escapes, and Unicode).
        let vectors = include_str!("../spec/vectors/semantic-core-1.json");
        check_source_diff(vectors.as_bytes(), &repertoires, BomMode::Text);
        // Attention corpus fixtures.
        let fixtures = include_str!("../tools/corpus/fixtures/attention-1.jsonl");
        for line in fixtures.lines().take(500) {
            check_source_diff(line.as_bytes(), &repertoires, BomMode::Text);
        }

        // Bounded samples from mounted corpora when present.
        let mut budget = 512 * 1024usize;
        for dir in [
            "/corpora/flores-200/flores200_dataset/dev",
            "/corpora/repo-corpus/values",
        ] {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut paths: Vec<_> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
            paths.sort();
            for path in paths.into_iter().take(12) {
                if budget == 0 {
                    break;
                }
                let Ok(data) = std::fs::read(&path) else {
                    continue;
                };
                let take = data.len().min(32 * 1024).min(budget);
                if let Some(slice) = data.get(..take) {
                    check_source_diff(slice, &repertoires, BomMode::Text);
                    check_source_diff(slice, &repertoires, BomMode::StripEncodedSignature);
                    budget = budget.saturating_sub(take);
                }
            }
        }
    }
}
