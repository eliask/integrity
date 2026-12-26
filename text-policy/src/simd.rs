//! Single isolated module containing verified SIMD span classifiers.
//!
//! Every other module in `text-policy` carries `forbid(unsafe_code)`.
//! When the default-on `simd` feature is disabled, this module also carries
//! `forbid(unsafe_code)` and delegates directly to the pure safe portable oracle.

#![cfg_attr(not(feature = "simd"), forbid(unsafe_code))]
#![cfg_attr(feature = "simd", allow(unsafe_code))]
#![deny(
    unsafe_op_in_unsafe_fn,
    clippy::undocumented_unsafe_blocks,
    clippy::multiple_unsafe_ops_per_block
)]

#[cfg(test)]
pub(crate) static SIMD_SWAR_ASCII8_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
#[cfg(all(test, feature = "simd", target_arch = "x86_64"))]
pub(crate) static SIMD_AVX2_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
#[cfg(all(test, feature = "simd", target_arch = "aarch64"))]
pub(crate) static SIMD_NEON_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
#[cfg(all(
    test,
    feature = "simd",
    target_arch = "wasm32",
    target_feature = "simd128"
))]
pub(crate) static SIMD_WASM128_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Result of scanning the longest valid ASCII (and optionally `0xC3` Latin-1) prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SpanScanResult {
    /// Bytes consumed from the start of `bytes` (always on a UTF-8 scalar boundary).
    pub(crate) consumed: usize,
    /// Unicode scalars consumed (equals `consumed` when `allow_latin1` is `false`).
    pub(crate) scalars: u64,
    /// Number of `U+000A` (LF) bytes in the consumed prefix.
    pub(crate) lf_count: u64,
    /// Whether the last consumed byte is ASCII whitespace (`U+0020` or allowed `U+0009`),
    /// or `prev_sp_init` if `consumed == 0`.
    pub(crate) end_sp: bool,
    /// Whether any consumed scalar is neither ASCII whitespace (`U+0020`/`U+0009`) nor LF.
    pub(crate) has_non_ws: bool,
}

#[inline(always)]
fn swar_eq_ascii(w: u64, byte: u8) -> u64 {
    // Precondition: `(w & 0x8080_8080_8080_8080) == 0` and `byte < 0x80`.
    // Every lane of `x` is in `0x00..=0x7F`, so `x + 0x7F <= 0xFE` (zero cross-lane carry)
    // and bit 7 is 0 iff `x == 0` (i.e. lane == byte).
    let x = w ^ u64::from_ne_bytes([byte; 8]);
    !x.wrapping_add(0x7F7F_7F7F_7F7F_7F7F) & 0x8080_8080_8080_8080
}

/// Pure safe 8-byte little-endian SWAR ASCII span check (carry-free and borrow-free).
/// Returns `Some((lf_count, end_is_ws, has_non_ws))` iff all 8 bytes are in `0x20..=0x7E`
/// (plus `0x0A` when `allow_lf`, `0x09` when `allow_tab`), with no forbidden `WS WS` (`rej_dd`)
/// or `WS LF` (`rej_sl`) adjacent pair including the incoming `prev_sp`.
#[inline(always)]
fn swar_ascii8_ok(
    w: u64,
    allow_lf: bool,
    allow_tab: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp: bool,
) -> Option<(u32, bool, bool)> {
    if (w & 0x8080_8080_8080_8080) != 0 {
        return None;
    }
    let sp_mask = swar_eq_ascii(w, b' ');
    let lf_mask = if allow_lf { swar_eq_ascii(w, b'\n') } else { 0 };
    let tab_mask = if allow_tab {
        swar_eq_ascii(w, b'\t')
    } else {
        0
    };
    let mut w_adj = w;
    if allow_lf {
        w_adj ^= (lf_mask >> 7) * 0x2A;
    }
    if allow_tab {
        w_adj ^= (tab_mask >> 7) * 0x29;
    }
    // Every lane of `w_adj` is in `0x00..=0x7F`:
    // `b + 0x60 <= 0xDF` (no carry; bit 7 is 0 iff `b < 0x20`),
    // `b + 0x01 <= 0x80` (no carry; bit 7 is 1 iff `b == 0x7F`).
    let below_20 = !w_adj.wrapping_add(0x6060_6060_6060_6060);
    let eq_7f = w_adj.wrapping_add(0x0101_0101_0101_0101);
    if ((below_20 | eq_7f) & 0x8080_8080_8080_8080) != 0 {
        return None;
    }
    let ws_mask = sp_mask | tab_mask;
    let prev_sp_mask = (ws_mask << 8) | if prev_sp { 0x80 } else { 0 };
    if (rej_dd && (prev_sp_mask & ws_mask) != 0) || (rej_sl && (prev_sp_mask & lf_mask) != 0) {
        return None;
    }
    let has_non_ws = (ws_mask | lf_mask) != 0x8080_8080_8080_8080;
    Some((lf_mask.count_ones(), (ws_mask >> 63) != 0, has_non_ws))
}

#[cfg(any(not(feature = "simd"), test))]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn scan_ascii_chunk_loop(
    bytes: &[u8],
    start: usize,
    lf_count: &mut u64,
    prev_sp: &mut bool,
    has_non_ws: &mut bool,
    allow_lf: bool,
    allow_tab: bool,
    rej_dd: bool,
    rej_sl: bool,
) -> usize {
    let tail_slice = bytes.get(start..).unwrap_or(&[]);
    let (chunks, _) = tail_slice.as_chunks::<32>();
    let mut clean_chunks = 0usize;
    let is_outside = |b: u8| -> u8 {
        let mut out = u8::from(b.wrapping_sub(32) > 94);
        if allow_lf {
            out &= u8::from(b != b'\n');
        }
        if allow_tab {
            out &= u8::from(b != b'\t');
        }
        out
    };
    let is_ws = |b: u8| -> bool { b == b' ' || (allow_tab && b == b'\t') };
    let bad_pair_fn = |pb: u8, b: u8| -> u8 {
        let p_ws = u8::from(is_ws(pb));
        if rej_dd && rej_sl {
            p_ws & u8::from(is_ws(b) || b == b'\n')
        } else if rej_dd {
            p_ws & u8::from(is_ws(b))
        } else if rej_sl {
            p_ws & u8::from(b == b'\n')
        } else {
            0u8
        }
    };
    if let Some(first_chunk) = chunks.first() {
        let mut pb = if *prev_sp { b' ' } else { b'a' };
        let mut chunk_bad = 0u8;
        let mut chunk_lf = 0u8;
        let mut chunk_non_ws = 0u8;
        for &b in first_chunk {
            chunk_bad |= is_outside(b) | bad_pair_fn(pb, b);
            chunk_lf = chunk_lf.wrapping_add(u8::from(b == b'\n'));
            chunk_non_ws |= u8::from(!is_ws(b) && b != b'\n');
            pb = b;
        }
        if chunk_bad == 0 {
            *lf_count = lf_count.saturating_add(u64::from(chunk_lf));
            *has_non_ws |= chunk_non_ws != 0;
            clean_chunks = 1;
        }
    }
    let mut block_start = 1usize;
    while clean_chunks > 0 && block_start < chunks.len() {
        let block_end = (block_start + 8).min(chunks.len());
        let mut bad_acc = [0u8; 32];
        let mut lf_acc = [0u8; 32];
        let mut nws_acc = [0u8; 32];
        let Some(block) = chunks.get(block_start..block_end) else {
            break;
        };
        let mut chunk_prev = tail_slice
            .get(block_start * 32 - 1)
            .copied()
            .unwrap_or(b'a');
        for (ci, chunk) in block.iter().enumerate() {
            let mut pb = chunk_prev;
            for (((b_dst, l_dst), n_dst), &b) in bad_acc
                .iter_mut()
                .zip(lf_acc.iter_mut())
                .zip(nws_acc.iter_mut())
                .zip(chunk.iter())
            {
                *b_dst |= is_outside(b) | bad_pair_fn(pb, b);
                *l_dst = l_dst.wrapping_add(u8::from(b == b'\n'));
                *n_dst |= u8::from(!is_ws(b) && b != b'\n');
                pb = b;
            }
            chunk_prev = tail_slice
                .get((block_start + ci + 1) * 32 - 1)
                .copied()
                .unwrap_or(b'a');
        }
        let mut block_bad = 0u8;
        for &v in &bad_acc {
            block_bad |= v;
        }
        if block_bad == 0 {
            let mut block_nws = 0u8;
            for (&lv, &nv) in lf_acc.iter().zip(nws_acc.iter()) {
                *lf_count = lf_count.saturating_add(u64::from(lv));
                block_nws |= nv;
            }
            *has_non_ws |= block_nws != 0;
            clean_chunks = block_end;
            block_start = block_end;
        } else {
            let mut pb = tail_slice
                .get(block_start * 32 - 1)
                .copied()
                .unwrap_or(b'a');
            for chunk in block {
                let mut chunk_bad = 0u8;
                let mut chunk_lf = 0u8;
                let mut chunk_nws = 0u8;
                for &b in chunk {
                    chunk_bad |= is_outside(b) | bad_pair_fn(pb, b);
                    chunk_lf = chunk_lf.wrapping_add(u8::from(b == b'\n'));
                    chunk_nws |= u8::from(!is_ws(b) && b != b'\n');
                    pb = b;
                }
                if chunk_bad != 0 {
                    break;
                }
                *lf_count = lf_count.saturating_add(u64::from(chunk_lf));
                *has_non_ws |= chunk_nws != 0;
                clean_chunks += 1;
            }
            break;
        }
    }
    let took = clean_chunks * 32;
    if took > 0 {
        let last = bytes.get(start + took - 1).copied().unwrap_or(b'a');
        *prev_sp = is_ws(last);
    }
    start + took
}

#[inline(always)]
fn scan_tail_scalar(
    bytes: &[u8],
    mut i: usize,
    mut scalars: u64,
    mut lf_count: u64,
    mut prev_sp: bool,
    mut has_non_ws: bool,
    allow_lf: bool,
    allow_tab: bool,
    allow_latin1: bool,
    rej_dd: bool,
    rej_sl: bool,
) -> SpanScanResult {
    while let Some(&b) = bytes.get(i) {
        if b < 0x80 {
            if b == b' ' {
                if rej_dd && prev_sp {
                    break;
                }
                prev_sp = true;
                i += 1;
                scalars = scalars.saturating_add(1);
            } else if b == b'\n' {
                if !allow_lf || (rej_sl && prev_sp) {
                    break;
                }
                prev_sp = false;
                lf_count = lf_count.saturating_add(1);
                i += 1;
                scalars = scalars.saturating_add(1);
            } else if b == b'\t' {
                if !allow_tab || (rej_dd && prev_sp) {
                    break;
                }
                prev_sp = true;
                i += 1;
                scalars = scalars.saturating_add(1);
            } else if b.wrapping_sub(33) > 93 {
                break;
            } else {
                prev_sp = false;
                has_non_ws = true;
                i += 1;
                scalars = scalars.saturating_add(1);
            }
        } else if allow_latin1
            && b == 0xC3
            && let Some(&b1) = bytes.get(i + 1)
            && (b1 & 0xC0) == 0x80
            && b1 != 0x97
            && b1 != 0xB7
        {
            prev_sp = false;
            has_non_ws = true;
            i += 2;
            scalars = scalars.saturating_add(1);
        } else {
            break;
        }
    }

    SpanScanResult {
        consumed: i,
        scalars,
        lf_count,
        end_sp: prev_sp,
        has_non_ws,
    }
}

/// Pure safe portable oracle for [`scan_ascii_span`].
pub(crate) fn scan_ascii_span_portable(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    allow_latin1: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> SpanScanResult {
    let mut i = 0usize;
    let mut scalars = 0u64;
    let mut lf_count = 0u64;
    let mut prev_sp = prev_sp_init;
    let mut has_non_ws = false;

    while let Some(chunk) = bytes.get(i..i + 8)
        && let Ok(arr) = <[u8; 8]>::try_from(chunk)
    {
        let w = u64::from_le_bytes(arr);
        let Some((lfs, end_sp, nws)) =
            swar_ascii8_ok(w, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp)
        else {
            break;
        };
        #[cfg(test)]
        SIMD_SWAR_ASCII8_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        i += 8;
        scalars = scalars.saturating_add(8);
        lf_count = lf_count.saturating_add(u64::from(lfs));
        prev_sp = end_sp;
        has_non_ws |= nws;
        #[cfg(any(not(feature = "simd"), test))]
        if !allow_latin1 && i == 32 && bytes.len() - i >= 32 {
            let next_i = scan_ascii_chunk_loop(
                bytes,
                i,
                &mut lf_count,
                &mut prev_sp,
                &mut has_non_ws,
                allow_lf,
                allow_tab,
                rej_dd,
                rej_sl,
            );
            scalars = scalars.saturating_add(u64::try_from(next_i - i).unwrap_or(u64::MAX));
            i = next_i;
            break;
        }
    }

    if !allow_latin1 {
        return scan_tail_scalar(
            bytes, i, scalars, lf_count, prev_sp, has_non_ws, allow_lf, allow_tab, false, rej_dd,
            rej_sl,
        );
    }

    // With `allow_latin1`, keep alternating 8-byte SWAR runs with `0xC3` pairs so
    // Latin-1 text without SIMD still runs fast on the portable fallback.
    loop {
        while let Some(&b) = bytes.get(i) {
            if b == 0xC3
                && let Some(&b1) = bytes.get(i + 1)
                && (b1 & 0xC0) == 0x80
                && b1 != 0x97
                && b1 != 0xB7
            {
                prev_sp = false;
                has_non_ws = true;
                i += 2;
                scalars = scalars.saturating_add(1);
            } else {
                break;
            }
        }
        let mut swar_advanced = false;
        while let Some(chunk) = bytes.get(i..i + 8)
            && let Ok(arr) = <[u8; 8]>::try_from(chunk)
        {
            let w = u64::from_le_bytes(arr);
            let Some((lfs, end_sp, nws)) =
                swar_ascii8_ok(w, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp)
            else {
                break;
            };
            #[cfg(test)]
            SIMD_SWAR_ASCII8_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            i += 8;
            scalars = scalars.saturating_add(8);
            lf_count = lf_count.saturating_add(u64::from(lfs));
            prev_sp = end_sp;
            has_non_ws |= nws;
            swar_advanced = true;
        }
        let mut ascii_advanced = false;
        while let Some(&b) = bytes.get(i) {
            if b >= 0x80 {
                break;
            }
            if b == b' ' {
                if rej_dd && prev_sp {
                    return SpanScanResult {
                        consumed: i,
                        scalars,
                        lf_count,
                        end_sp: prev_sp,
                        has_non_ws,
                    };
                }
                prev_sp = true;
                i += 1;
                scalars = scalars.saturating_add(1);
                ascii_advanced = true;
            } else if b == b'\n' {
                if !allow_lf || (rej_sl && prev_sp) {
                    return SpanScanResult {
                        consumed: i,
                        scalars,
                        lf_count,
                        end_sp: prev_sp,
                        has_non_ws,
                    };
                }
                prev_sp = false;
                lf_count = lf_count.saturating_add(1);
                i += 1;
                scalars = scalars.saturating_add(1);
                ascii_advanced = true;
            } else if b == b'\t' {
                if !allow_tab || (rej_dd && prev_sp) {
                    return SpanScanResult {
                        consumed: i,
                        scalars,
                        lf_count,
                        end_sp: prev_sp,
                        has_non_ws,
                    };
                }
                prev_sp = true;
                i += 1;
                scalars = scalars.saturating_add(1);
                ascii_advanced = true;
            } else if b.wrapping_sub(33) > 93 {
                return SpanScanResult {
                    consumed: i,
                    scalars,
                    lf_count,
                    end_sp: prev_sp,
                    has_non_ws,
                };
            } else {
                prev_sp = false;
                has_non_ws = true;
                i += 1;
                scalars = scalars.saturating_add(1);
                ascii_advanced = true;
            }
        }
        if !swar_advanced && !ascii_advanced {
            if bytes.get(i) != Some(&0xC3) {
                break;
            }
            let Some(&b1) = bytes.get(i + 1) else {
                break;
            };
            if (b1 & 0xC0) != 0x80 || b1 == 0x97 || b1 == 0xB7 {
                break;
            }
        }
    }

    SpanScanResult {
        consumed: i,
        scalars,
        lf_count,
        end_sp: prev_sp,
        has_non_ws,
    }
}

/// Fold one `W`-byte bitmask vector step into `(pos, scalars, lf_count, prev_sp, has_non_ws)`.
/// Returns `true` if a stopping byte was encountered and scanning is complete.
#[cfg(all(
    feature = "simd",
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        all(target_arch = "wasm32", target_feature = "simd128")
    )
))]
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn fold_mask_step<const W: usize, const ALLOW_LATIN1: bool>(
    ascii_ok_mask: u32,
    ws_mask: u32,
    lf_mask: u32,
    c3_mask: u32,
    c3_trail_ok_mask: u32,
    rej_dd: bool,
    rej_sl: bool,
    pos: &mut usize,
    scalars: &mut u64,
    lf_count: &mut u64,
    prev_sp: &mut bool,
    has_non_ws: &mut bool,
) -> bool {
    let width_mask = if W == 32 { u32::MAX } else { (1u32 << W) - 1 };
    let prev_ws_mask = (ws_mask << 1) | u32::from(*prev_sp);
    let mut bad_pair_mask = 0u32;
    if rej_dd {
        bad_pair_mask |= prev_ws_mask & ws_mask;
    }
    if rej_sl {
        bad_pair_mask |= prev_ws_mask & lf_mask;
    }

    let valid_mask = if ALLOW_LATIN1 {
        let prev_c3_mask = (c3_mask << 1) & width_mask;
        ((prev_c3_mask & c3_trail_ok_mask)
            | ((!prev_c3_mask) & (ascii_ok_mask | c3_mask) & (!bad_pair_mask)))
            & width_mask
    } else {
        ascii_ok_mask & !bad_pair_mask & width_mask
    };
    let bad_mask = (!valid_mask) & width_mask;
    let non_ws_mask = valid_mask & !ws_mask & !lf_mask;

    if bad_mask == 0 {
        if ALLOW_LATIN1 && ((c3_mask >> (W - 1)) & 1) != 0 {
            let n = W - 1;
            let keep_mask = (1u32 << n) - 1;
            *lf_count = lf_count.saturating_add(u64::from((lf_mask & keep_mask).count_ones()));
            *has_non_ws |= (non_ws_mask & keep_mask) != 0;
            *prev_sp = ((ws_mask >> (n - 1)) & 1) != 0;
            *pos += n;
            let c3_kept = (c3_mask & keep_mask).count_ones() as usize;
            *scalars = scalars.saturating_add(u64::try_from(n - c3_kept).unwrap_or(u64::MAX));
        } else {
            *lf_count = lf_count.saturating_add(u64::from((lf_mask & width_mask).count_ones()));
            *has_non_ws |= (non_ws_mask & width_mask) != 0;
            *prev_sp = ((ws_mask >> (W - 1)) & 1) != 0;
            *pos += W;
            let c3_kept = if ALLOW_LATIN1 {
                (c3_mask & width_mask).count_ones() as usize
            } else {
                0
            };
            *scalars = scalars.saturating_add(u64::try_from(W - c3_kept).unwrap_or(u64::MAX));
        }
        return false;
    }

    let mut n = bad_mask.trailing_zeros() as usize;
    if ALLOW_LATIN1 && n > 0 && ((c3_mask >> (n - 1)) & 1) != 0 {
        n -= 1;
    }
    if n > 0 {
        let keep_mask = (1u32 << n) - 1;
        *lf_count = lf_count.saturating_add(u64::from((lf_mask & keep_mask).count_ones()));
        *has_non_ws |= (non_ws_mask & keep_mask) != 0;
        *prev_sp = ((ws_mask >> (n - 1)) & 1) != 0;
        *pos += n;
        let c3_kept = if ALLOW_LATIN1 {
            (c3_mask & keep_mask).count_ones() as usize
        } else {
            0
        };
        *scalars = scalars.saturating_add(u64::try_from(n - c3_kept).unwrap_or(u64::MAX));
    }
    true
}

#[cfg(all(feature = "simd", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn scan_avx2<const ALLOW_LATIN1: bool>(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> SpanScanResult {
    use core::arch::x86_64::{
        __m256i, _mm256_and_si256, _mm256_andnot_si256, _mm256_cmpeq_epi8, _mm256_cmpgt_epi8,
        _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_or_si256, _mm256_set1_epi8,
    };

    #[cfg(test)]
    SIMD_AVX2_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    let v_31 = _mm256_set1_epi8(31);
    let v_127 = _mm256_set1_epi8(127);
    let v_sp = _mm256_set1_epi8(0x20);
    let v_lf = _mm256_set1_epi8(0x0A);
    let v_tab = _mm256_set1_epi8(0x09);
    let v_allow_lf = _mm256_set1_epi8(if allow_lf { -1 } else { 0 });
    let v_allow_tab = _mm256_set1_epi8(if allow_tab { -1 } else { 0 });
    let v_c3 = _mm256_set1_epi8(-61); // 0xC3
    let v_c0 = _mm256_set1_epi8(-64); // 0xC0
    let v_97 = _mm256_set1_epi8(-105); // 0x97 (U+00D7 trail)
    let v_b7 = _mm256_set1_epi8(-73); // 0xB7 (U+00F7 trail)

    let mut pos = 0usize;
    let mut scalars = 0u64;
    let mut lf_count = 0u64;
    let mut prev_sp = prev_sp_init;
    let mut has_non_ws = false;

    while let Some(chunk) = bytes.get(pos..pos + 32) {
        // SAFETY: `chunk` is a valid shared slice of exactly 32 bytes, and
        // `_mm256_loadu_si256` performs an unaligned 32-byte read with no alignment requirement.
        let v = unsafe { _mm256_loadu_si256(chunk.as_ptr().cast::<__m256i>()) };

        let is_print = _mm256_and_si256(_mm256_cmpgt_epi8(v, v_31), _mm256_cmpgt_epi8(v_127, v));
        let is_sp = _mm256_cmpeq_epi8(v, v_sp);
        let is_lf = _mm256_and_si256(_mm256_cmpeq_epi8(v, v_lf), v_allow_lf);
        let is_tab = _mm256_and_si256(_mm256_cmpeq_epi8(v, v_tab), v_allow_tab);
        let is_ws = _mm256_or_si256(is_sp, is_tab);
        let valid_ascii = _mm256_or_si256(is_print, _mm256_or_si256(is_lf, is_tab));

        let ascii_ok_mask = _mm256_movemask_epi8(valid_ascii).cast_unsigned();
        let ws_mask = _mm256_movemask_epi8(is_ws).cast_unsigned();
        let lf_mask = _mm256_movemask_epi8(is_lf).cast_unsigned();

        let (c3_mask, c3_trail_ok_mask) = if ALLOW_LATIN1 {
            let is_c3 = _mm256_cmpeq_epi8(v, v_c3);
            let below_c0 = _mm256_cmpgt_epi8(v_c0, v);
            let is_d7_or_f7 =
                _mm256_or_si256(_mm256_cmpeq_epi8(v, v_97), _mm256_cmpeq_epi8(v, v_b7));
            let c3_trail_ok = _mm256_andnot_si256(is_d7_or_f7, below_c0);
            (
                _mm256_movemask_epi8(is_c3).cast_unsigned(),
                _mm256_movemask_epi8(c3_trail_ok).cast_unsigned(),
            )
        } else {
            (0, 0)
        };

        if fold_mask_step::<32, ALLOW_LATIN1>(
            ascii_ok_mask,
            ws_mask,
            lf_mask,
            c3_mask,
            c3_trail_ok_mask,
            rej_dd,
            rej_sl,
            &mut pos,
            &mut scalars,
            &mut lf_count,
            &mut prev_sp,
            &mut has_non_ws,
        ) {
            return SpanScanResult {
                consumed: pos,
                scalars,
                lf_count,
                end_sp: prev_sp,
                has_non_ws,
            };
        }
    }

    scan_tail_scalar(
        bytes,
        pos,
        scalars,
        lf_count,
        prev_sp,
        has_non_ws,
        allow_lf,
        allow_tab,
        ALLOW_LATIN1,
        rej_dd,
        rej_sl,
    )
}

#[cfg(all(feature = "simd", target_arch = "aarch64"))]
#[target_feature(enable = "neon")]
unsafe fn scan_neon<const ALLOW_LATIN1: bool>(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> SpanScanResult {
    use core::arch::aarch64::{
        uint8x16_t, vaddv_u8, vandq_u8, vbicq_u8, vceqq_u8, vcgtq_s8, vcombine_u8, vcreate_u8,
        vdupq_n_s8, vdupq_n_u8, vget_high_u8, vget_low_u8, vld1q_u8, vorrq_u8, vreinterpretq_s8_u8,
    };

    #[cfg(test)]
    SIMD_NEON_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    #[target_feature(enable = "neon")]
    fn neon_movemask(v: uint8x16_t) -> u32 {
        let weights = vcreate_u8(0x8040_2010_0804_0201);
        let masked = vandq_u8(v, vcombine_u8(weights, weights));
        let lo = vaddv_u8(vget_low_u8(masked));
        let hi = vaddv_u8(vget_high_u8(masked));
        u32::from(lo) | (u32::from(hi) << 8)
    }

    let v_31 = vdupq_n_s8(31);
    let v_127 = vdupq_n_s8(127);
    let v_sp = vdupq_n_u8(0x20);
    let v_lf = vdupq_n_u8(0x0A);
    let v_tab = vdupq_n_u8(0x09);
    let v_allow_lf = vdupq_n_u8(if allow_lf { 0xFF } else { 0 });
    let v_allow_tab = vdupq_n_u8(if allow_tab { 0xFF } else { 0 });
    let v_c3 = vdupq_n_u8(0xC3);
    let v_c0 = vdupq_n_s8(-64);
    let v_97 = vdupq_n_u8(0x97);
    let v_b7 = vdupq_n_u8(0xB7);

    let mut pos = 0usize;
    let mut scalars = 0u64;
    let mut lf_count = 0u64;
    let mut prev_sp = prev_sp_init;
    let mut has_non_ws = false;

    while let Some(chunk) = bytes.get(pos..pos + 16) {
        // SAFETY: `chunk` is a valid shared slice of exactly 16 bytes, and
        // `vld1q_u8` performs an unaligned 16-byte load on AArch64.
        let v = unsafe { vld1q_u8(chunk.as_ptr()) };

        let vs = vreinterpretq_s8_u8(v);
        let is_print = vandq_u8(vcgtq_s8(vs, v_31), vcgtq_s8(v_127, vs));
        let is_sp = vceqq_u8(v, v_sp);
        let is_lf = vandq_u8(vceqq_u8(v, v_lf), v_allow_lf);
        let is_tab = vandq_u8(vceqq_u8(v, v_tab), v_allow_tab);
        let is_ws = vorrq_u8(is_sp, is_tab);
        let valid_ascii = vorrq_u8(is_print, vorrq_u8(is_lf, is_tab));

        let (c3_mask, c3_trail_ok_mask) = if ALLOW_LATIN1 {
            let is_c3 = vceqq_u8(v, v_c3);
            let below_c0 = vcgtq_s8(v_c0, vs);
            let is_d7_or_f7 = vorrq_u8(vceqq_u8(v, v_97), vceqq_u8(v, v_b7));
            let c3_trail_ok = vbicq_u8(below_c0, is_d7_or_f7);
            (neon_movemask(is_c3), neon_movemask(c3_trail_ok))
        } else {
            (0, 0)
        };
        let ascii_ok_mask = neon_movemask(valid_ascii);
        let ws_mask = neon_movemask(is_ws);
        let lf_mask = neon_movemask(is_lf);

        if fold_mask_step::<16, ALLOW_LATIN1>(
            ascii_ok_mask,
            ws_mask,
            lf_mask,
            c3_mask,
            c3_trail_ok_mask,
            rej_dd,
            rej_sl,
            &mut pos,
            &mut scalars,
            &mut lf_count,
            &mut prev_sp,
            &mut has_non_ws,
        ) {
            return SpanScanResult {
                consumed: pos,
                scalars,
                lf_count,
                end_sp: prev_sp,
                has_non_ws,
            };
        }
    }

    scan_tail_scalar(
        bytes,
        pos,
        scalars,
        lf_count,
        prev_sp,
        has_non_ws,
        allow_lf,
        allow_tab,
        ALLOW_LATIN1,
        rej_dd,
        rej_sl,
    )
}

#[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
fn scan_wasm128<const ALLOW_LATIN1: bool>(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> SpanScanResult {
    use core::arch::wasm32::{
        i8x16_eq, i8x16_gt, i8x16_splat, u8x16_bitmask, v128, v128_and, v128_andnot, v128_load,
        v128_or,
    };

    #[cfg(test)]
    SIMD_WASM128_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    let v_31 = i8x16_splat(31);
    let v_127 = i8x16_splat(127);
    let v_sp = i8x16_splat(0x20);
    let v_lf = i8x16_splat(0x0A);
    let v_tab = i8x16_splat(0x09);
    let v_allow_lf = i8x16_splat(if allow_lf { -1 } else { 0 });
    let v_allow_tab = i8x16_splat(if allow_tab { -1 } else { 0 });
    let v_c3 = i8x16_splat(-61); // 0xC3
    let v_c0 = i8x16_splat(-64); // 0xC0
    let v_97 = i8x16_splat(-105); // 0x97
    let v_b7 = i8x16_splat(-73); // 0xB7

    let mut pos = 0usize;
    let mut scalars = 0u64;
    let mut lf_count = 0u64;
    let mut prev_sp = prev_sp_init;
    let mut has_non_ws = false;

    while let Some(chunk) = bytes.get(pos..pos + 16) {
        // SAFETY: `chunk` is a valid shared slice of exactly 16 bytes, and
        // `v128_load` performs an unaligned 16-byte load in WebAssembly simd128.
        let v = unsafe { v128_load(chunk.as_ptr().cast::<v128>()) };

        let is_print = v128_and(i8x16_gt(v, v_31), i8x16_gt(v_127, v));
        let is_sp = i8x16_eq(v, v_sp);
        let is_lf = v128_and(i8x16_eq(v, v_lf), v_allow_lf);
        let is_tab = v128_and(i8x16_eq(v, v_tab), v_allow_tab);
        let is_ws = v128_or(is_sp, is_tab);
        let valid_ascii = v128_or(is_print, v128_or(is_lf, is_tab));

        let ascii_ok_mask = u32::from(u8x16_bitmask(valid_ascii));
        let ws_mask = u32::from(u8x16_bitmask(is_ws));
        let lf_mask = u32::from(u8x16_bitmask(is_lf));

        let (c3_mask, c3_trail_ok_mask) = if ALLOW_LATIN1 {
            let is_c3 = i8x16_eq(v, v_c3);
            let below_c0 = i8x16_gt(v_c0, v);
            let is_d7_or_f7 = v128_or(i8x16_eq(v, v_97), i8x16_eq(v, v_b7));
            let c3_trail_ok = v128_andnot(below_c0, is_d7_or_f7);
            (
                u32::from(u8x16_bitmask(is_c3)),
                u32::from(u8x16_bitmask(c3_trail_ok)),
            )
        } else {
            (0, 0)
        };

        if fold_mask_step::<16, ALLOW_LATIN1>(
            ascii_ok_mask,
            ws_mask,
            lf_mask,
            c3_mask,
            c3_trail_ok_mask,
            rej_dd,
            rej_sl,
            &mut pos,
            &mut scalars,
            &mut lf_count,
            &mut prev_sp,
            &mut has_non_ws,
        ) {
            return SpanScanResult {
                consumed: pos,
                scalars,
                lf_count,
                end_sp: prev_sp,
                has_non_ws,
            };
        }
    }

    scan_tail_scalar(
        bytes,
        pos,
        scalars,
        lf_count,
        prev_sp,
        has_non_ws,
        allow_lf,
        allow_tab,
        ALLOW_LATIN1,
        rej_dd,
        rej_sl,
    )
}

/// Scan the longest valid ASCII (and optionally `0xC3` Latin-1, excluding `U+00D7`/`U+00F7`)
/// prefix of `bytes`, dispatching to runtime-checked AVX2, AArch64 NEON, or WASM simd128 when
/// the `simd` feature is enabled and the input reaches the vector width.
#[inline]
pub(crate) fn scan_ascii_span(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    allow_latin1: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> SpanScanResult {
    #[cfg(all(feature = "simd", target_arch = "x86_64"))]
    {
        if bytes.len() >= 32 && std::arch::is_x86_feature_detected!("avx2") {
            return if allow_latin1 {
                // SAFETY: `is_x86_feature_detected!("avx2")` returned `true` on this CPU.
                unsafe {
                    scan_avx2::<true>(bytes, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp_init)
                }
            } else {
                // SAFETY: `is_x86_feature_detected!("avx2")` returned `true` on this CPU.
                unsafe {
                    scan_avx2::<false>(bytes, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp_init)
                }
            };
        }
    }
    #[cfg(all(feature = "simd", target_arch = "aarch64"))]
    {
        if bytes.len() >= 16 {
            return if allow_latin1 {
                // SAFETY: NEON is mandatory on all AArch64 targets.
                unsafe {
                    scan_neon::<true>(bytes, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp_init)
                }
            } else {
                // SAFETY: NEON is mandatory on all AArch64 targets.
                unsafe {
                    scan_neon::<false>(bytes, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp_init)
                }
            };
        }
    }
    #[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
    {
        if bytes.len() >= 16 {
            return if allow_latin1 {
                scan_wasm128::<true>(bytes, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp_init)
            } else {
                scan_wasm128::<false>(bytes, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp_init)
            };
        }
    }
    scan_ascii_span_portable(
        bytes,
        allow_lf,
        allow_tab,
        allow_latin1,
        rej_dd,
        rej_sl,
        prev_sp_init,
    )
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn scan_reference(
        bytes: &[u8],
        allow_lf: bool,
        allow_tab: bool,
        allow_latin1: bool,
        rej_dd: bool,
        rej_sl: bool,
        prev_sp_init: bool,
    ) -> SpanScanResult {
        scan_tail_scalar(
            bytes,
            0,
            0,
            0,
            prev_sp_init,
            false,
            allow_lf,
            allow_tab,
            allow_latin1,
            rej_dd,
            rej_sl,
        )
    }

    #[test]
    fn swar_ascii8_exhaustive_matches_scalar_spec() {
        let scalar_spec = |buf: [u8; 8],
                           allow_lf: bool,
                           allow_tab: bool,
                           rej_dd: bool,
                           rej_sl: bool,
                           prev_sp: bool|
         -> Option<(u32, bool, bool)> {
            let mut psp = prev_sp;
            let mut lfs = 0u32;
            let mut has_non_ws = false;
            for b in buf {
                if b == b' ' {
                    if rej_dd && psp {
                        return None;
                    }
                    psp = true;
                } else if b == b'\n' {
                    if !allow_lf || (rej_sl && psp) {
                        return None;
                    }
                    psp = false;
                    lfs += 1;
                } else if b == b'\t' {
                    if !allow_tab || (rej_dd && psp) {
                        return None;
                    }
                    psp = true;
                } else if b.wrapping_sub(33) <= 93 {
                    psp = false;
                    has_non_ws = true;
                } else {
                    return None;
                }
            }
            Some((lfs, psp, has_non_ws))
        };

        let samples: [u8; 10] = [
            b' ', b'\n', b'a', b'Z', b'\t', b'\r', 0x00, 0x1F, 0x7F, 0x80,
        ];
        for allow_lf in [false, true] {
            for allow_tab in [false, true] {
                for rej_dd in [false, true] {
                    for rej_sl in [false, true] {
                        for prev_sp in [false, true] {
                            for lane in 0..8 {
                                for b in 0u8..=255 {
                                    let mut buf = [b'a'; 8];
                                    buf[lane] = b;
                                    assert_eq!(
                                        swar_ascii8_ok(
                                            u64::from_le_bytes(buf),
                                            allow_lf,
                                            allow_tab,
                                            rej_dd,
                                            rej_sl,
                                            prev_sp
                                        ),
                                        scalar_spec(
                                            buf, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp
                                        ),
                                        "lane={lane} b={b:#04x} flags=({allow_lf},{allow_tab},{rej_dd},{rej_sl},{prev_sp})"
                                    );
                                }
                            }
                            if !allow_tab {
                                for a in 0u8..=255 {
                                    for b in 0u8..=255 {
                                        let buf = [a, b, b'x', b'x', b'x', b'x', b'x', b'x'];
                                        assert_eq!(
                                            swar_ascii8_ok(
                                                u64::from_le_bytes(buf),
                                                allow_lf,
                                                false,
                                                rej_dd,
                                                rej_sl,
                                                prev_sp
                                            ),
                                            scalar_spec(
                                                buf, allow_lf, false, rej_dd, rej_sl, prev_sp
                                            ),
                                            "exh_pair=({a:#04x},{b:#04x}) flags=({allow_lf},{rej_dd},{rej_sl},{prev_sp})"
                                        );
                                    }
                                }
                            } else {
                                for &a in &samples {
                                    for &b in &samples {
                                        for start in [0usize, 3, 6] {
                                            let mut buf = [b'x'; 8];
                                            buf[start] = a;
                                            buf[start + 1] = b;
                                            assert_eq!(
                                                swar_ascii8_ok(
                                                    u64::from_le_bytes(buf),
                                                    allow_lf,
                                                    true,
                                                    rej_dd,
                                                    rej_sl,
                                                    prev_sp
                                                ),
                                                scalar_spec(
                                                    buf, allow_lf, true, rej_dd, rej_sl, prev_sp
                                                ),
                                                "tab_pair=({a:#04x},{b:#04x}) start={start} flags=({allow_lf},{rej_dd},{rej_sl},{prev_sp})"
                                            );
                                        }
                                    }
                                }
                            }
                            for fill in [b' ', b'\t', b'\n'] {
                                let buf = [fill; 8];
                                assert_eq!(
                                    swar_ascii8_ok(
                                        u64::from_le_bytes(buf),
                                        allow_lf,
                                        allow_tab,
                                        rej_dd,
                                        rej_sl,
                                        prev_sp
                                    ),
                                    scalar_spec(buf, allow_lf, allow_tab, rej_dd, rej_sl, prev_sp)
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn simd_matches_portable_and_reference_across_flags_lengths_and_alignments() {
        let mut backing = [b'a'; 160];
        // Mix in spaces, tabs, LFs, and Latin-1 pairs.
        let pattern = b"T\xc3\xa4m\xc3\xa4 on pitk\xc3\xa4\t testi\n ja lis\xc3\xa4\xc3\xa4 sanoja \xc3\xb6\xc3\xa4 ";
        for (idx, chunk) in backing.iter_mut().enumerate() {
            *chunk = pattern[idx % pattern.len()];
        }

        for allow_lf in [false, true] {
            for allow_tab in [false, true] {
                for allow_latin1 in [false, true] {
                    for rej_dd in [false, true] {
                        for rej_sl in [false, true] {
                            for prev_sp in [false, true] {
                                // All lengths 0..=100 at alignment 0, plus alignments 0..32 at len=73.
                                for len in 0..=100usize {
                                    let s = &backing[..len];
                                    let ref_res = scan_reference(
                                        s,
                                        allow_lf,
                                        allow_tab,
                                        allow_latin1,
                                        rej_dd,
                                        rej_sl,
                                        prev_sp,
                                    );
                                    let port_res = scan_ascii_span_portable(
                                        s,
                                        allow_lf,
                                        allow_tab,
                                        allow_latin1,
                                        rej_dd,
                                        rej_sl,
                                        prev_sp,
                                    );
                                    let simd_res = scan_ascii_span(
                                        s,
                                        allow_lf,
                                        allow_tab,
                                        allow_latin1,
                                        rej_dd,
                                        rej_sl,
                                        prev_sp,
                                    );
                                    assert_eq!(
                                        port_res, ref_res,
                                        "portable len={len} flags=({allow_lf},{allow_tab},{allow_latin1},{rej_dd},{rej_sl},{prev_sp})"
                                    );
                                    assert_eq!(
                                        simd_res, ref_res,
                                        "simd len={len} flags=({allow_lf},{allow_tab},{allow_latin1},{rej_dd},{rej_sl},{prev_sp})"
                                    );
                                }
                                for align in 0..32usize {
                                    let s = &backing[align..align + 73];
                                    let ref_res = scan_reference(
                                        s,
                                        allow_lf,
                                        allow_tab,
                                        allow_latin1,
                                        rej_dd,
                                        rej_sl,
                                        prev_sp,
                                    );
                                    assert_eq!(
                                        scan_ascii_span_portable(
                                            s,
                                            allow_lf,
                                            allow_tab,
                                            allow_latin1,
                                            rej_dd,
                                            rej_sl,
                                            prev_sp,
                                        ),
                                        ref_res
                                    );
                                    assert_eq!(
                                        scan_ascii_span(
                                            s,
                                            allow_lf,
                                            allow_tab,
                                            allow_latin1,
                                            rej_dd,
                                            rej_sl,
                                            prev_sp,
                                        ),
                                        ref_res
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn simd_matches_oracle_on_every_byte_and_c3_boundary_pair() {
        let mut buf = [b'x'; 80];
        // Every single byte 0..=255 at every offset 0..=64 inside a clean buffer.
        for allow_latin1 in [false, true] {
            for off in 0..=64usize {
                for b in 0u8..=255 {
                    buf[off] = b;
                    let ref_res = scan_reference(&buf, true, true, allow_latin1, true, true, false);
                    assert_eq!(
                        scan_ascii_span_portable(&buf, true, true, allow_latin1, true, true, false),
                        ref_res,
                        "portable off={off} b={b:#04x} latin1={allow_latin1}"
                    );
                    assert_eq!(
                        scan_ascii_span(&buf, true, true, allow_latin1, true, true, false),
                        ref_res,
                        "simd off={off} b={b:#04x} latin1={allow_latin1}"
                    );
                    buf[off] = b'x';
                }
            }
        }

        // Every (0xC3, 0..=255) pair straddling 16B and 32B vector boundaries.
        for off in [0usize, 14, 15, 16, 30, 31, 32, 33, 62, 63, 64] {
            for b1 in 0u8..=255 {
                buf[off] = 0xC3;
                buf[off + 1] = b1;
                let ref_res = scan_reference(&buf, true, true, true, true, true, false);
                assert_eq!(
                    scan_ascii_span_portable(&buf, true, true, true, true, true, false),
                    ref_res,
                    "portable c3 off={off} b1={b1:#04x}"
                );
                assert_eq!(
                    scan_ascii_span(&buf, true, true, true, true, true, false),
                    ref_res,
                    "simd c3 off={off} b1={b1:#04x}"
                );
                buf[off] = b'x';
                buf[off + 1] = b'x';
            }
        }

        // Adjacent whitespace pairs straddling 16B and 32B boundaries.
        for off in [15usize, 31, 63] {
            for a in [b' ', b'\t', b'\n'] {
                for b in [b' ', b'\t', b'\n'] {
                    buf[off] = a;
                    buf[off + 1] = b;
                    for rej_dd in [false, true] {
                        for rej_sl in [false, true] {
                            let ref_res =
                                scan_reference(&buf, true, true, true, rej_dd, rej_sl, false);
                            assert_eq!(
                                scan_ascii_span_portable(
                                    &buf, true, true, true, rej_dd, rej_sl, false
                                ),
                                ref_res
                            );
                            assert_eq!(
                                scan_ascii_span(&buf, true, true, true, rej_dd, rej_sl, false),
                                ref_res
                            );
                        }
                    }
                    buf[off] = b'x';
                    buf[off + 1] = b'x';
                }
            }
        }

        // Double 0xC3 at vector boundaries.
        for off in [15usize, 30, 31, 32] {
            buf[off] = 0xC3;
            buf[off + 1] = 0xC3;
            buf[off + 2] = 0xA4;
            let ref_res = scan_reference(&buf, true, true, true, true, true, false);
            assert_eq!(
                scan_ascii_span(&buf, true, true, true, true, true, false),
                ref_res
            );
            assert_eq!(
                scan_ascii_span_portable(&buf, true, true, true, true, true, false),
                ref_res
            );
            buf[off] = b'x';
            buf[off + 1] = b'x';
            buf[off + 2] = b'x';
        }
    }

    #[test]
    fn simd_backend_coverage_counter() {
        use std::sync::atomic::Ordering::Relaxed;
        let text = "T\u{00E4}m\u{00E4} on pitk\u{00E4} suomenkielinen lause, jossa on \u{00E4}\u{00E4}kk\u{00F6}si\u{00E4} ja v\u{00E4}limerkkej\u{00E4} yli 64 tavun verran.";
        #[cfg(all(feature = "simd", target_arch = "x86_64"))]
        {
            SIMD_AVX2_HITS.store(0, Relaxed);
            let res = scan_ascii_span(text.as_bytes(), true, true, true, true, true, false);
            assert_eq!(res.consumed, text.len());
            if !cfg!(miri) && std::arch::is_x86_feature_detected!("avx2") {
                assert!(SIMD_AVX2_HITS.load(Relaxed) > 0);
            }
        }
        #[cfg(all(feature = "simd", target_arch = "aarch64"))]
        {
            SIMD_NEON_HITS.store(0, Relaxed);
            let res = scan_ascii_span(text.as_bytes(), true, true, true, true, true, false);
            assert_eq!(res.consumed, text.len());
            assert!(SIMD_NEON_HITS.load(Relaxed) > 0);
        }
        #[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
        {
            SIMD_WASM128_HITS.store(0, Relaxed);
            let res = scan_ascii_span(text.as_bytes(), true, true, true, true, true, false);
            assert_eq!(res.consumed, text.len());
            assert!(SIMD_WASM128_HITS.load(Relaxed) > 0);
        }
        let _ = text;
        let _ = Relaxed;
    }
}
