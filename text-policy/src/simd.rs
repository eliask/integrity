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

/// Result of [`scan_ascii_span_indent`], including completed line-leading ASCII space runs
/// (`>= 2` consecutive `U+0020` right after `U+000A`, terminated by a consumed non-whitespace,
/// non-LF byte).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IndentScanResult {
    pub(crate) span: SpanScanResult,
    pub(crate) leading_indent_runs: u64,
    /// Whether the scan stopped right after a line-leading run of `>= 2` `U+0020`, at a byte
    /// `>= 0x80` that it did not consume: that scalar completes the run if a later loop takes it.
    pub(crate) pending_lead: bool,
}

/// Whether this CPU runs the AVX2 kernels, which also count mask bits with POPCNT. Every CPU with
/// AVX2 has POPCNT, but a virtual machine can hide one, so both are checked, once: the span
/// scanners run once per word in some scripts, where two detections per call cost 2.4
/// instructions per byte on FLORES Hindi.
#[cfg(all(feature = "simd", target_arch = "x86_64"))]
#[inline]
fn avx2_available() -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    match AVX2_STATE.load(Relaxed) {
        0 => detect_avx2(),
        state => state == 2,
    }
}

/// 0 before detection, 1 without AVX2 and POPCNT, 2 with both.
#[cfg(all(feature = "simd", target_arch = "x86_64"))]
static AVX2_STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[cfg(all(feature = "simd", target_arch = "x86_64"))]
#[cold]
#[inline(never)]
fn detect_avx2() -> bool {
    let yes = std::arch::is_x86_feature_detected!("avx2")
        && std::arch::is_x86_feature_detected!("popcnt");
    AVX2_STATE.store(1 + u8::from(yes), std::sync::atomic::Ordering::Relaxed);
    yes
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
    let mut w_adj = w;
    if allow_lf {
        w_adj ^= (lf_mask >> 7) * 0x2A;
    }
    // Every lane of `w_adj` is in `0x00..=0x7F`:
    // `b + 0x60 <= 0xDF` (no carry; bit 7 is 0 iff `b < 0x20`),
    // `b + 0x01 <= 0x80` (no carry; bit 7 is 1 iff `b == 0x7F`).
    let outside = |w_adj: u64| {
        let below_20 = !w_adj.wrapping_add(0x6060_6060_6060_6060);
        let eq_7f = w_adj.wrapping_add(0x0101_0101_0101_0101);
        ((below_20 | eq_7f) & 0x8080_8080_8080_8080) != 0
    };
    // A word with no control byte has no tab, so tabs cost nothing on clean text.
    let mut tab_mask = 0;
    if outside(w_adj) {
        if !allow_tab {
            return None;
        }
        tab_mask = swar_eq_ascii(w, b'\t');
        if outside(w_adj ^ ((tab_mask >> 7) * 0x29)) {
            return None;
        }
    }
    let ws_mask = sp_mask | tab_mask;
    let prev_sp_mask = (ws_mask << 8) | if prev_sp { 0x80 } else { 0 };
    if (rej_dd && (prev_sp_mask & ws_mask) != 0) || (rej_sl && (prev_sp_mask & lf_mask) != 0) {
        return None;
    }
    let has_non_ws = (ws_mask | lf_mask) != 0x8080_8080_8080_8080;
    Some((lf_mask.count_ones(), (ws_mask >> 63) != 0, has_non_ws))
}

/// How many leading chunks of `chunks`, up to `max`, have no byte `>= 0x80`.
#[cfg(any(
    all(
        not(feature = "simd"),
        not(all(target_arch = "wasm32", not(target_feature = "simd128")))
    ),
    test
))]
#[inline(always)]
fn ascii_chunks(chunks: &[[u8; 32]], max: usize) -> usize {
    let mut n = 0usize;
    for chunk in chunks.iter().take(max) {
        crate::scan_meter::examined!(32);
        let (words, _) = chunk.as_chunks::<8>();
        let mut any = 0u64;
        for word in words {
            any |= u64::from_ne_bytes(*word);
        }
        if (any & 0x8080_8080_8080_8080) != 0 {
            break;
        }
        n += 1;
    }
    n
}

#[cfg(any(
    all(
        not(feature = "simd"),
        not(all(target_arch = "wasm32", not(target_feature = "simd128")))
    ),
    test
))]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn scan_ascii_chunk_loop(
    bytes: &[u8],
    start: usize,
    prev_sp_init: bool,
    allow_lf: bool,
    allow_tab: bool,
    rej_dd: bool,
    rej_sl: bool,
) -> (usize, u64, bool, bool) {
    let mut lf_count = 0u64;
    let mut has_non_ws = false;
    let tail_slice = bytes.get(start..).unwrap_or(&[]);
    let (chunks, _) = tail_slice.as_chunks::<32>();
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
    let mut clean_chunks = 0usize;
    // Text with a non-ASCII byte every few words, such as Finnish, rarely has a clean chunk where
    // this loop is entered: one OR finds that before the byte-wise pass, which would be discarded.
    if let Some(first_chunk) = chunks.first()
        && ascii_chunks(chunks, 1) == 1
    {
        let mut pb = if prev_sp_init { b' ' } else { b'a' };
        let mut chunk_bad = 0u8;
        let mut chunk_lf = 0u8;
        let mut chunk_non_ws = 0u8;
        crate::scan_meter::examined!(32);
        for &b in first_chunk {
            chunk_bad |= is_outside(b) | bad_pair_fn(pb, b);
            chunk_lf = chunk_lf.wrapping_add(u8::from(b == b'\n'));
            chunk_non_ws |= u8::from(!is_ws(b) && b != b'\n');
            pb = b;
        }
        if chunk_bad == 0 {
            lf_count = lf_count.saturating_add(u64::from(chunk_lf));
            has_non_ws |= chunk_non_ws != 0;
            clean_chunks = 1;
        }
    }
    // Blocks grow from one chunk to eight while they stay clean, so the pass a failing block
    // repeats chunk by chunk is never longer than the run already taken.
    let mut block_start = 1usize;
    let mut block_len = 1usize;
    while clean_chunks > 0 && block_start < chunks.len() {
        let block_end = (block_start + block_len).min(chunks.len());
        block_len = (block_len * 2).min(8);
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
            crate::scan_meter::examined!(32);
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
                lf_count = lf_count.saturating_add(u64::from(lv));
                block_nws |= nv;
            }
            has_non_ws |= block_nws != 0;
            clean_chunks = block_end;
            block_start = block_end;
        } else {
            let mut pb = tail_slice
                .get(block_start * 32 - 1)
                .copied()
                .unwrap_or(b'a');
            for chunk in block {
                crate::scan_meter::examined!(32);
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
                lf_count = lf_count.saturating_add(u64::from(chunk_lf));
                has_non_ws |= chunk_nws != 0;
                clean_chunks += 1;
            }
            break;
        }
    }
    let took = clean_chunks * 32;
    let end_sp = if took > 0 {
        let last = bytes.get(start + took - 1).copied().unwrap_or(b'a');
        is_ws(last)
    } else {
        prev_sp_init
    };
    (start + took, lf_count, end_sp, has_non_ws)
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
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
    #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
    let start = i;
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
    crate::scan_meter::examined!(i - start + usize::from(i < bytes.len()));

    SpanScanResult {
        consumed: i,
        scalars,
        lf_count,
        end_sp: prev_sp,
        has_non_ws,
    }
}

/// A line-leading run of `U+0020`/`U+0009` that an indentation-aware scan skipped.
#[derive(Clone, Copy)]
struct LeadSkip {
    /// Position just after the run.
    end: usize,
    /// Whether the run has length `>= 2` and ends at a scalar the scan goes on to consume,
    /// neither whitespace nor LF, which completes a leading-indentation run counted by
    /// `repeated-spaces`.
    counted: bool,
    /// Whether the run has length `>= 2` and stops right before a byte `>= 0x80` that the scan
    /// did not consume.
    pending: bool,
}

/// At a stop at `pos` of a scan with `rej_dd` and no tab: when `pos` is either the leading
/// `U+0009` of a line or the second byte of a line-leading `U+0020`/`U+0009` run (right after
/// `U+000A`, or at the start with `prev_lf_init`), skip the whole `[ \t]+` run. The scan stops
/// at the first `U+0009` or at a run's second byte after `U+0020`, so the check looks back two
/// bytes at most.
/// Skip any remaining mixed `U+0020`/`U+0009` bytes after a pure-space or pure-tab prefix.
#[cold]
#[inline(never)]
fn skip_indent_rest(bytes: &[u8], mut end: usize) -> usize {
    while let Some(word) = bytes
        .get(end..end + 8)
        .and_then(|chunk| <[u8; 8]>::try_from(chunk).ok())
    {
        let w = u64::from_le_bytes(word);
        if (w & 0x8080_8080_8080_8080) != 0 {
            break;
        }
        let ws = swar_eq_ascii(w, b' ') | swar_eq_ascii(w, b'\t');
        let non_ws = !ws & 0x8080_8080_8080_8080;
        if non_ws != 0 {
            end += (non_ws.trailing_zeros() / 8) as usize;
            return end;
        }
        end += 8;
    }
    while let Some(&b) = bytes.get(end) {
        if matches!(b, b' ' | b'\t') {
            end += 1;
        } else {
            break;
        }
    }
    end
}

#[inline(always)]
fn skip_leading_indent(
    bytes: &[u8],
    pos: usize,
    prev_lf_init: bool,
    allow_latin1: bool,
) -> Option<LeadSkip> {
    let (run_start, first_b, other_b, mask) = match bytes.get(pos) {
        Some(&b' ') => {
            if pos == 0 || bytes.get(pos - 1) != Some(&b' ') {
                return None;
            }
            let at_bol = match pos.checked_sub(2) {
                Some(before) => bytes.get(before) == Some(&b'\n'),
                None => prev_lf_init,
            };
            if !at_bol {
                return None;
            }
            (pos - 1, b' ', b'\t', 0x2020_2020_2020_2020u64)
        }
        Some(&b'\t') => {
            let at_bol = match pos.checked_sub(1) {
                Some(before) => bytes.get(before) == Some(&b'\n'),
                None => prev_lf_init,
            };
            let run_start = if at_bol {
                pos
            } else if pos >= 1
                && bytes.get(pos - 1) == Some(&b' ')
                && match pos.checked_sub(2) {
                    Some(before) => bytes.get(before) == Some(&b'\n'),
                    None => prev_lf_init,
                }
            {
                pos - 1
            } else {
                return None;
            };
            (run_start, b'\t', b' ', 0x0909_0909_0909_0909u64)
        }
        _ => return None,
    };
    let mut end = pos + 1;
    while let Some(word) = bytes
        .get(end..end + 8)
        .and_then(|chunk| <[u8; 8]>::try_from(chunk).ok())
    {
        let diff = u64::from_le_bytes(word) ^ mask;
        if diff != 0 {
            end += (diff.trailing_zeros() / 8) as usize;
            break;
        }
        end += 8;
    }
    while bytes.get(end) == Some(&first_b) {
        end += 1;
    }
    if bytes.get(end) == Some(&other_b) {
        end = skip_indent_rest(bytes, end + 1);
    }
    crate::scan_meter::examined!(end - pos + 3);
    let is_multi = (end - run_start) >= 2;
    let next_ok = match bytes.get(end) {
        Some(&b) if b > b' ' && b < 0x7F => true,
        Some(&0xC3) => {
            allow_latin1
                && bytes
                    .get(end + 1)
                    .is_some_and(|&t| (t & 0xC0) == 0x80 && t != 0x97 && t != 0xB7)
        }
        _ => false,
    };
    Some(LeadSkip {
        end,
        counted: is_multi && next_ok,
        pending: is_multi && !next_ok && bytes.get(end).is_some_and(|&b| b >= 0x80),
    })
}

/// Leading-indentation accounting of an indentation-aware scan.
#[derive(Clone, Copy)]
struct LeadAcc {
    runs: u64,
    /// End of the last skipped run of length `>= 2` that was left pending before `>= 0x80`,
    /// or `usize::MAX`.
    open_end: usize,
}

impl LeadAcc {
    const NONE: Self = Self {
        runs: 0,
        open_end: usize::MAX,
    };

    #[inline(always)]
    fn note(&mut self, skip: LeadSkip) {
        if skip.counted {
            self.runs = self.runs.saturating_add(1);
            self.open_end = usize::MAX;
        } else if skip.pending {
            self.open_end = skip.end;
        } else {
            self.open_end = usize::MAX;
        }
    }

    #[inline(always)]
    fn finish(self, bytes: &[u8], span: SpanScanResult) -> IndentScanResult {
        IndentScanResult {
            span,
            leading_indent_runs: self.runs,
            pending_lead: self.open_end == span.consumed
                && bytes.get(span.consumed).is_some_and(|&b| b >= 0x80),
        }
    }
}

/// Portable [`scan_ascii_span_indent`]: the portable span scan, continued past each skipped
/// line-leading run.
pub(crate) fn scan_ascii_span_indent_portable(
    bytes: &[u8],
    allow_latin1: bool,
    rej_sl: bool,
    prev_sp_init: bool,
    prev_lf_init: bool,
) -> IndentScanResult {
    let mut lead = LeadAcc::NONE;
    let mut acc = SpanScanResult {
        consumed: 0,
        scalars: 0,
        lf_count: 0,
        end_sp: prev_sp_init,
        has_non_ws: false,
    };
    loop {
        let rest = bytes.get(acc.consumed..).unwrap_or(&[]);
        let r = scan_ascii_span_portable(rest, true, false, allow_latin1, true, rej_sl, acc.end_sp);
        acc.consumed += r.consumed;
        acc.scalars = acc.scalars.saturating_add(r.scalars);
        acc.lf_count = acc.lf_count.saturating_add(r.lf_count);
        acc.end_sp = r.end_sp;
        acc.has_non_ws |= r.has_non_ws;
        let Some(skip) = skip_leading_indent(bytes, acc.consumed, prev_lf_init, allow_latin1)
        else {
            return lead.finish(bytes, acc);
        };
        acc.scalars = acc
            .scalars
            .saturating_add(u64::try_from(skip.end - acc.consumed).unwrap_or(u64::MAX));
        acc.consumed = skip.end;
        acc.end_sp = true;
        lead.note(skip);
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
        crate::scan_meter::examined!(8);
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
        #[cfg(any(
            all(
                not(feature = "simd"),
                not(all(target_arch = "wasm32", not(target_feature = "simd128")))
            ),
            test
        ))]
        if i == 32 && bytes.len() - i >= 32 {
            let (next_i, add_lf, end_sp, any_nws) =
                scan_ascii_chunk_loop(bytes, i, prev_sp, allow_lf, allow_tab, rej_dd, rej_sl);
            scalars = scalars.saturating_add(u64::try_from(next_i - i).unwrap_or(u64::MAX));
            lf_count = lf_count.saturating_add(add_lf);
            prev_sp = end_sp;
            has_non_ws |= any_nws;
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

    // With `allow_latin1`, keep alternating 8-byte SWAR runs with `0xC3` pairs so Latin-1 text
    // without SIMD runs fast on the portable fallback. Only the ASCII start of the span ramps into
    // the chunk loop: past a Latin-1 letter, clean runs are short, and waiting for one costs more
    // than it gains (FLORES Finnish).
    loop {
        while let Some(&b) = bytes.get(i) {
            crate::scan_meter::examined!(2);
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
            crate::scan_meter::examined!(8);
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
            crate::scan_meter::examined!(1);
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
#[target_feature(enable = "avx2,popcnt")]
unsafe fn scan_avx2<const ALLOW_LATIN1: bool, const ALLOW_INDENT: bool>(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
    prev_lf_init: bool,
) -> IndentScanResult {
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
    let mut lead = LeadAcc::NONE;

    loop {
        while let Some(chunk) = bytes.get(pos..pos + 32) {
            crate::scan_meter::examined!(32);
            // SAFETY: `chunk` is a valid shared slice of exactly 32 bytes, and
            // `_mm256_loadu_si256` performs an unaligned 32-byte read with no alignment requirement.
            let v = unsafe { _mm256_loadu_si256(chunk.as_ptr().cast::<__m256i>()) };

            let is_print =
                _mm256_and_si256(_mm256_cmpgt_epi8(v, v_31), _mm256_cmpgt_epi8(v_127, v));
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
                if ALLOW_INDENT
                    && let Some(skip) = skip_leading_indent(bytes, pos, prev_lf_init, ALLOW_LATIN1)
                {
                    scalars =
                        scalars.saturating_add(u64::try_from(skip.end - pos).unwrap_or(u64::MAX));
                    pos = skip.end;
                    prev_sp = true;
                    lead.note(skip);
                    continue;
                }
                return lead.finish(
                    bytes,
                    SpanScanResult {
                        consumed: pos,
                        scalars,
                        lf_count,
                        end_sp: prev_sp,
                        has_non_ws,
                    },
                );
            }
        }

        let tail = scan_tail_scalar(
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
        );
        if ALLOW_INDENT
            && let Some(skip) =
                skip_leading_indent(bytes, tail.consumed, prev_lf_init, ALLOW_LATIN1)
        {
            scalars = tail
                .scalars
                .saturating_add(u64::try_from(skip.end - tail.consumed).unwrap_or(u64::MAX));
            lf_count = tail.lf_count;
            has_non_ws = tail.has_non_ws;
            prev_sp = true;
            pos = skip.end;
            lead.note(skip);
            continue;
        }
        return lead.finish(bytes, tail);
    }
}

#[cfg(all(feature = "simd", target_arch = "aarch64"))]
#[target_feature(enable = "neon")]
unsafe fn scan_neon<const ALLOW_LATIN1: bool, const ALLOW_INDENT: bool>(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
    prev_lf_init: bool,
) -> IndentScanResult {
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
    let mut lead = LeadAcc::NONE;

    loop {
        while let Some(chunk) = bytes.get(pos..pos + 16) {
            crate::scan_meter::examined!(16);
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
                if ALLOW_INDENT
                    && let Some(skip) = skip_leading_indent(bytes, pos, prev_lf_init, ALLOW_LATIN1)
                {
                    scalars =
                        scalars.saturating_add(u64::try_from(skip.end - pos).unwrap_or(u64::MAX));
                    pos = skip.end;
                    prev_sp = true;
                    lead.note(skip);
                    continue;
                }
                return lead.finish(
                    bytes,
                    SpanScanResult {
                        consumed: pos,
                        scalars,
                        lf_count,
                        end_sp: prev_sp,
                        has_non_ws,
                    },
                );
            }
        }

        let tail = scan_tail_scalar(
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
        );
        if ALLOW_INDENT
            && let Some(skip) =
                skip_leading_indent(bytes, tail.consumed, prev_lf_init, ALLOW_LATIN1)
        {
            scalars = tail
                .scalars
                .saturating_add(u64::try_from(skip.end - tail.consumed).unwrap_or(u64::MAX));
            lf_count = tail.lf_count;
            has_non_ws = tail.has_non_ws;
            prev_sp = true;
            pos = skip.end;
            lead.note(skip);
            continue;
        }
        return lead.finish(bytes, tail);
    }
}

#[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
fn scan_wasm128<const ALLOW_LATIN1: bool, const ALLOW_INDENT: bool>(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
    prev_lf_init: bool,
) -> IndentScanResult {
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
    let mut lead = LeadAcc::NONE;

    loop {
        while let Some(chunk) = bytes.get(pos..pos + 16) {
            crate::scan_meter::examined!(16);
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
                if ALLOW_INDENT
                    && let Some(skip) = skip_leading_indent(bytes, pos, prev_lf_init, ALLOW_LATIN1)
                {
                    scalars =
                        scalars.saturating_add(u64::try_from(skip.end - pos).unwrap_or(u64::MAX));
                    pos = skip.end;
                    prev_sp = true;
                    lead.note(skip);
                    continue;
                }
                return lead.finish(
                    bytes,
                    SpanScanResult {
                        consumed: pos,
                        scalars,
                        lf_count,
                        end_sp: prev_sp,
                        has_non_ws,
                    },
                );
            }
        }

        let tail = scan_tail_scalar(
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
        );
        if ALLOW_INDENT
            && let Some(skip) =
                skip_leading_indent(bytes, tail.consumed, prev_lf_init, ALLOW_LATIN1)
        {
            scalars = tail
                .scalars
                .saturating_add(u64::try_from(skip.end - tail.consumed).unwrap_or(u64::MAX));
            lf_count = tail.lf_count;
            has_non_ws = tail.has_non_ws;
            prev_sp = true;
            pos = skip.end;
            lead.note(skip);
            continue;
        }
        return lead.finish(bytes, tail);
    }
}

/// Scan the longest valid ASCII (and optionally `0xC3` Latin-1, excluding `U+00D7`/`U+00F7`)
/// prefix of `bytes` with LF allowed, tab and repeated `U+0020` refused, except that a run of
/// `U+0020` starting a line (right after `U+000A`, or at the start with `prev_lf_init`) passes,
/// for `review` layout reporting. Counts the runs of `>= 2` leading spaces that a consumed
/// scalar, neither whitespace nor LF, ends.
#[inline]
pub(crate) fn scan_ascii_span_indent(
    bytes: &[u8],
    allow_latin1: bool,
    rej_sl: bool,
    prev_sp_init: bool,
    prev_lf_init: bool,
) -> IndentScanResult {
    #[cfg(all(feature = "simd", target_arch = "x86_64"))]
    {
        if bytes.len() >= 32 && avx2_available() {
            return if allow_latin1 {
                // SAFETY: `avx2_available()` detected AVX2 and POPCNT on this CPU.
                unsafe {
                    scan_avx2::<true, true>(
                        bytes,
                        true,
                        false,
                        true,
                        rej_sl,
                        prev_sp_init,
                        prev_lf_init,
                    )
                }
            } else {
                // SAFETY: `avx2_available()` detected AVX2 and POPCNT on this CPU.
                unsafe {
                    scan_avx2::<false, true>(
                        bytes,
                        true,
                        false,
                        true,
                        rej_sl,
                        prev_sp_init,
                        prev_lf_init,
                    )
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
                    scan_neon::<true, true>(
                        bytes,
                        true,
                        false,
                        true,
                        rej_sl,
                        prev_sp_init,
                        prev_lf_init,
                    )
                }
            } else {
                // SAFETY: NEON is mandatory on all AArch64 targets.
                unsafe {
                    scan_neon::<false, true>(
                        bytes,
                        true,
                        false,
                        true,
                        rej_sl,
                        prev_sp_init,
                        prev_lf_init,
                    )
                }
            };
        }
    }
    #[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
    {
        if bytes.len() >= 16 {
            return if allow_latin1 {
                scan_wasm128::<true, true>(
                    bytes,
                    true,
                    false,
                    true,
                    rej_sl,
                    prev_sp_init,
                    prev_lf_init,
                )
            } else {
                scan_wasm128::<false, true>(
                    bytes,
                    true,
                    false,
                    true,
                    rej_sl,
                    prev_sp_init,
                    prev_lf_init,
                )
            };
        }
    }
    scan_ascii_span_indent_portable(bytes, allow_latin1, rej_sl, prev_sp_init, prev_lf_init)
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
        if bytes.len() >= 32 && avx2_available() {
            return if allow_latin1 {
                // SAFETY: `avx2_available()` detected AVX2 and POPCNT on this CPU.
                unsafe {
                    scan_avx2::<true, false>(
                        bytes,
                        allow_lf,
                        allow_tab,
                        rej_dd,
                        rej_sl,
                        prev_sp_init,
                        false,
                    )
                    .span
                }
            } else {
                // SAFETY: `avx2_available()` detected AVX2 and POPCNT on this CPU.
                unsafe {
                    scan_avx2::<false, false>(
                        bytes,
                        allow_lf,
                        allow_tab,
                        rej_dd,
                        rej_sl,
                        prev_sp_init,
                        false,
                    )
                    .span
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
                    scan_neon::<true, false>(
                        bytes,
                        allow_lf,
                        allow_tab,
                        rej_dd,
                        rej_sl,
                        prev_sp_init,
                        false,
                    )
                    .span
                }
            } else {
                // SAFETY: NEON is mandatory on all AArch64 targets.
                unsafe {
                    scan_neon::<false, false>(
                        bytes,
                        allow_lf,
                        allow_tab,
                        rej_dd,
                        rej_sl,
                        prev_sp_init,
                        false,
                    )
                    .span
                }
            };
        }
    }
    #[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
    {
        if bytes.len() >= 16 {
            return if allow_latin1 {
                scan_wasm128::<true, false>(
                    bytes,
                    allow_lf,
                    allow_tab,
                    rej_dd,
                    rej_sl,
                    prev_sp_init,
                    false,
                )
                .span
            } else {
                scan_wasm128::<false, false>(
                    bytes,
                    allow_lf,
                    allow_tab,
                    rej_dd,
                    rej_sl,
                    prev_sp_init,
                    false,
                )
                .span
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

/// Script kind for [`scan_script2b`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Script2bKind {
    /// Cyrillic 2-byte UTF-8 letters: `0xD0 0x90..=0xBF | 0x81`, `0xD1 0x80..=0x8F | 0x91`.
    Cyrillic,
    /// Arabic 2-byte UTF-8 letters: `0xD8 0xA1..=0xBA`, `0xD9 0x81..=0x8A`.
    Arabic,
}

/// Result of scanning a 2-byte script (Cyrillic or Arabic) plus safe ASCII punctuation/whitespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Script2bScanResult {
    /// Bytes consumed from the start of `bytes` (always on a UTF-8 scalar boundary).
    pub(crate) consumed: usize,
    /// Unicode scalars consumed.
    pub(crate) scalars: u64,
    /// Number of `U+000A` (LF) bytes in the consumed prefix.
    pub(crate) lf_count: u64,
    /// Whether the last consumed byte is ASCII space (`U+0020`), or `prev_sp_init` if `consumed == 0`.
    pub(crate) end_sp: bool,
    /// Whether any consumed scalar is neither ASCII space nor LF.
    pub(crate) has_non_ws: bool,
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn scan_script2b_tail_scalar(
    bytes: &[u8],
    kind: Script2bKind,
    mut i: usize,
    mut scalars: u64,
    mut lf_count: u64,
    mut prev_sp: bool,
    mut has_non_ws: bool,
    allow_lf: bool,
    allow_ascii: bool,
    rej_dd: bool,
    rej_sl: bool,
) -> Script2bScanResult {
    #[cfg(any(test, feature = "unstable-fuzz-oracle"))]
    let start = i;
    while let Some(&b0) = bytes.get(i) {
        let is_pair = match kind {
            Script2bKind::Cyrillic => {
                (b0 == 0xD0
                    && bytes
                        .get(i + 1)
                        .is_some_and(|&b1| (0x90..=0xBF).contains(&b1) || b1 == 0x81))
                    || (b0 == 0xD1
                        && bytes
                            .get(i + 1)
                            .is_some_and(|&b1| (0x80..=0x8F).contains(&b1) || b1 == 0x91))
            }
            Script2bKind::Arabic => {
                (b0 == 0xD8
                    && bytes
                        .get(i + 1)
                        .is_some_and(|&b1| (0xA1..=0xBA).contains(&b1)))
                    || (b0 == 0xD9
                        && bytes
                            .get(i + 1)
                            .is_some_and(|&b1| (0x81..=0x8A).contains(&b1)))
            }
        };
        if is_pair {
            prev_sp = false;
            has_non_ws = true;
            i += 2;
            scalars = scalars.saturating_add(1);
            continue;
        }
        if allow_ascii {
            if b0 == b' ' {
                if rej_dd && prev_sp {
                    break;
                }
                prev_sp = true;
                i += 1;
                scalars = scalars.saturating_add(1);
                continue;
            }
            if b0 == b'\n' && allow_lf {
                if rej_sl && prev_sp {
                    break;
                }
                prev_sp = false;
                lf_count = lf_count.saturating_add(1);
                i += 1;
                scalars = scalars.saturating_add(1);
                continue;
            }
            if (0x2C..=0x2E).contains(&b0) {
                prev_sp = false;
                has_non_ws = true;
                i += 1;
                scalars = scalars.saturating_add(1);
                continue;
            }
        }
        break;
    }
    crate::scan_meter::examined!(i - start + usize::from(i < bytes.len()));
    Script2bScanResult {
        consumed: i,
        scalars,
        lf_count,
        end_sp: prev_sp,
        has_non_ws,
    }
}

/// Pure safe portable oracle for [`scan_script2b`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_script2b_portable(
    bytes: &[u8],
    kind: Script2bKind,
    allow_lf: bool,
    allow_ascii: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> Script2bScanResult {
    scan_script2b_tail_scalar(
        bytes,
        kind,
        0,
        0,
        0,
        prev_sp_init,
        false,
        allow_lf,
        allow_ascii,
        rej_dd,
        rej_sl,
    )
}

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
fn fold_script2b_step<const W: usize>(
    lead0: u32,
    trail0: u32,
    lead1: u32,
    trail1: u32,
    ascii_ok: u32,
    ws_mask: u32,
    lf_mask: u32,
    rej_dd: bool,
    rej_sl: bool,
    pos: &mut usize,
    scalars: &mut u64,
    lf_count: &mut u64,
    prev_sp: &mut bool,
    has_non_ws: &mut bool,
) -> bool {
    let width_mask = if W == 32 { u32::MAX } else { (1u32 << W) - 1 };
    let pair_lead = ((lead0 & (trail0 >> 1)) | (lead1 & (trail1 >> 1))) & width_mask;
    let pair_trail = (pair_lead << 1) & width_mask;
    let last_lead = (lead0 | lead1) & (1u32 << (W - 1));
    let valid_mask = (ascii_ok | pair_lead | pair_trail | last_lead) & width_mask;
    let prev_ws = (ws_mask << 1) | u32::from(*prev_sp);
    let mut bad_pair = 0u32;
    if rej_dd {
        bad_pair |= prev_ws & ws_mask;
    }
    if rej_sl {
        bad_pair |= prev_ws & lf_mask;
    }
    let bad_mask = ((!valid_mask) | bad_pair) & width_mask;
    let non_ws_mask = valid_mask & !ws_mask & !lf_mask;

    if bad_mask == 0 {
        let n = if last_lead != 0 { W - 1 } else { W };
        let keep = if n == 32 { u32::MAX } else { (1u32 << n) - 1 };
        *lf_count = lf_count.saturating_add(u64::from((lf_mask & keep).count_ones()));
        *has_non_ws |= (non_ws_mask & keep) != 0;
        *prev_sp = ((ws_mask >> (n - 1)) & 1) != 0;
        *pos += n;
        let pairs = (pair_lead & keep).count_ones() as usize;
        *scalars = scalars.saturating_add(u64::try_from(n - pairs).unwrap_or(u64::MAX));
        return false;
    }

    let n = bad_mask.trailing_zeros() as usize;
    if n > 0 {
        let keep = (1u32 << n) - 1;
        *lf_count = lf_count.saturating_add(u64::from((lf_mask & keep).count_ones()));
        *has_non_ws |= (non_ws_mask & keep) != 0;
        *prev_sp = ((ws_mask >> (n - 1)) & 1) != 0;
        *pos += n;
        let pairs = (pair_lead & keep).count_ones() as usize;
        *scalars = scalars.saturating_add(u64::try_from(n - pairs).unwrap_or(u64::MAX));
    }
    true
}

#[cfg(all(feature = "simd", target_arch = "x86_64"))]
#[target_feature(enable = "avx2,popcnt")]
#[allow(clippy::too_many_arguments)]
unsafe fn scan_script2b_avx2<const IS_CYRILLIC: bool>(
    bytes: &[u8],
    allow_lf: bool,
    allow_ascii: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> Script2bScanResult {
    use core::arch::x86_64::{
        __m256i, _mm256_and_si256, _mm256_cmpeq_epi8, _mm256_cmpgt_epi8, _mm256_loadu_si256,
        _mm256_movemask_epi8, _mm256_or_si256, _mm256_set1_epi8,
    };

    let v_sp = _mm256_set1_epi8(0x20);
    let v_lf = _mm256_set1_epi8(0x0A);
    let v_allow_lf = _mm256_set1_epi8(if allow_ascii && allow_lf { -1 } else { 0 });
    let v_allow_ascii = _mm256_set1_epi8(if allow_ascii { -1 } else { 0 });
    let v_2b = _mm256_set1_epi8(0x2B);
    let v_2f = _mm256_set1_epi8(0x2F);

    let v_l0 = _mm256_set1_epi8(if IS_CYRILLIC { -48 } else { -40 });
    let v_l1 = _mm256_set1_epi8(if IS_CYRILLIC { -47 } else { -39 });
    let v_t0_lo = _mm256_set1_epi8(if IS_CYRILLIC { -113 } else { -96 });
    let v_t0_hi = _mm256_set1_epi8(if IS_CYRILLIC { -64 } else { -69 });
    let v_m127 = _mm256_set1_epi8(-127);
    let v_m112 = _mm256_set1_epi8(-112);
    let v_m111 = _mm256_set1_epi8(-111);
    let v_m128 = _mm256_set1_epi8(-128);
    let v_m117 = _mm256_set1_epi8(-117);

    let mut pos = 0usize;
    let mut scalars = 0u64;
    let mut lf_count = 0u64;
    let mut prev_sp = prev_sp_init;
    let mut has_non_ws = false;

    while let Some(chunk) = bytes.get(pos..pos + 32) {
        crate::scan_meter::examined!(32);
        // SAFETY: `chunk` is a valid shared slice of exactly 32 bytes, and
        // `_mm256_loadu_si256` performs an unaligned 32-byte read.
        let v = unsafe { _mm256_loadu_si256(chunk.as_ptr().cast::<__m256i>()) };
        let lead0_v = _mm256_cmpeq_epi8(v, v_l0);
        let lead1_v = _mm256_cmpeq_epi8(v, v_l1);
        let (trail0_v, trail1_v) = if IS_CYRILLIC {
            let t0 = _mm256_or_si256(
                _mm256_and_si256(_mm256_cmpgt_epi8(v, v_t0_lo), _mm256_cmpgt_epi8(v_t0_hi, v)),
                _mm256_cmpeq_epi8(v, v_m127),
            );
            let t1 = _mm256_or_si256(_mm256_cmpgt_epi8(v_m112, v), _mm256_cmpeq_epi8(v, v_m111));
            (t0, t1)
        } else {
            let t0 = _mm256_and_si256(_mm256_cmpgt_epi8(v, v_t0_lo), _mm256_cmpgt_epi8(v_t0_hi, v));
            let t1 = _mm256_and_si256(_mm256_cmpgt_epi8(v, v_m128), _mm256_cmpgt_epi8(v_m117, v));
            (t0, t1)
        };
        let is_sp = _mm256_and_si256(_mm256_cmpeq_epi8(v, v_sp), v_allow_ascii);
        let is_lf = _mm256_and_si256(_mm256_cmpeq_epi8(v, v_lf), v_allow_lf);
        let is_punct = _mm256_and_si256(
            _mm256_and_si256(_mm256_cmpgt_epi8(v, v_2b), _mm256_cmpgt_epi8(v_2f, v)),
            v_allow_ascii,
        );
        let ascii_ok_v = _mm256_or_si256(_mm256_or_si256(is_sp, is_lf), is_punct);

        if fold_script2b_step::<32>(
            _mm256_movemask_epi8(lead0_v).cast_unsigned(),
            _mm256_movemask_epi8(trail0_v).cast_unsigned(),
            _mm256_movemask_epi8(lead1_v).cast_unsigned(),
            _mm256_movemask_epi8(trail1_v).cast_unsigned(),
            _mm256_movemask_epi8(ascii_ok_v).cast_unsigned(),
            _mm256_movemask_epi8(is_sp).cast_unsigned(),
            _mm256_movemask_epi8(is_lf).cast_unsigned(),
            rej_dd,
            rej_sl,
            &mut pos,
            &mut scalars,
            &mut lf_count,
            &mut prev_sp,
            &mut has_non_ws,
        ) {
            return Script2bScanResult {
                consumed: pos,
                scalars,
                lf_count,
                end_sp: prev_sp,
                has_non_ws,
            };
        }
    }

    scan_script2b_tail_scalar(
        bytes,
        if IS_CYRILLIC {
            Script2bKind::Cyrillic
        } else {
            Script2bKind::Arabic
        },
        pos,
        scalars,
        lf_count,
        prev_sp,
        has_non_ws,
        allow_lf,
        allow_ascii,
        rej_dd,
        rej_sl,
    )
}

#[cfg(all(feature = "simd", target_arch = "aarch64"))]
#[target_feature(enable = "neon")]
#[allow(clippy::too_many_arguments)]
unsafe fn scan_script2b_neon<const IS_CYRILLIC: bool>(
    bytes: &[u8],
    allow_lf: bool,
    allow_ascii: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> Script2bScanResult {
    use core::arch::aarch64::{
        uint8x16_t, vaddv_u8, vandq_u8, vceqq_s8, vceqq_u8, vcgtq_s8, vcombine_u8, vcreate_u8,
        vdupq_n_s8, vdupq_n_u8, vget_high_u8, vget_low_u8, vld1q_u8, vorrq_u8, vreinterpretq_s8_u8,
    };

    #[target_feature(enable = "neon")]
    fn neon_movemask(v: uint8x16_t) -> u32 {
        let weights = vcreate_u8(0x8040_2010_0804_0201);
        let masked = vandq_u8(v, vcombine_u8(weights, weights));
        let lo = vaddv_u8(vget_low_u8(masked));
        let hi = vaddv_u8(vget_high_u8(masked));
        u32::from(lo) | (u32::from(hi) << 8)
    }

    let v_sp = vdupq_n_u8(0x20);
    let v_lf = vdupq_n_u8(0x0A);
    let v_allow_lf = vdupq_n_u8(if allow_ascii && allow_lf { 0xFF } else { 0 });
    let v_allow_ascii = vdupq_n_u8(if allow_ascii { 0xFF } else { 0 });
    let v_2b = vdupq_n_s8(0x2B);
    let v_2f = vdupq_n_s8(0x2F);

    let v_l0 = vdupq_n_s8(if IS_CYRILLIC { -48 } else { -40 });
    let v_l1 = vdupq_n_s8(if IS_CYRILLIC { -47 } else { -39 });
    let v_t0_lo = vdupq_n_s8(if IS_CYRILLIC { -113 } else { -96 });
    let v_t0_hi = vdupq_n_s8(if IS_CYRILLIC { -64 } else { -69 });
    let v_m127 = vdupq_n_s8(-127);
    let v_m112 = vdupq_n_s8(-112);
    let v_m111 = vdupq_n_s8(-111);
    let v_m128 = vdupq_n_s8(-128);
    let v_m117 = vdupq_n_s8(-117);

    let mut pos = 0usize;
    let mut scalars = 0u64;
    let mut lf_count = 0u64;
    let mut prev_sp = prev_sp_init;
    let mut has_non_ws = false;

    while let Some(chunk) = bytes.get(pos..pos + 16) {
        crate::scan_meter::examined!(16);
        // SAFETY: `chunk` is a valid shared slice of exactly 16 bytes, and
        // `vld1q_u8` performs an unaligned 16-byte load on AArch64.
        let v = unsafe { vld1q_u8(chunk.as_ptr()) };
        let vs = vreinterpretq_s8_u8(v);
        let lead0_v = vceqq_s8(vs, v_l0);
        let lead1_v = vceqq_s8(vs, v_l1);
        let (trail0_v, trail1_v) = if IS_CYRILLIC {
            let t0 = vorrq_u8(
                vandq_u8(vcgtq_s8(vs, v_t0_lo), vcgtq_s8(v_t0_hi, vs)),
                vceqq_s8(vs, v_m127),
            );
            let t1 = vorrq_u8(vcgtq_s8(v_m112, vs), vceqq_s8(vs, v_m111));
            (t0, t1)
        } else {
            let t0 = vandq_u8(vcgtq_s8(vs, v_t0_lo), vcgtq_s8(v_t0_hi, vs));
            let t1 = vandq_u8(vcgtq_s8(vs, v_m128), vcgtq_s8(v_m117, vs));
            (t0, t1)
        };
        let is_sp = vandq_u8(vceqq_u8(v, v_sp), v_allow_ascii);
        let is_lf = vandq_u8(vceqq_u8(v, v_lf), v_allow_lf);
        let is_punct = vandq_u8(
            vandq_u8(vcgtq_s8(vs, v_2b), vcgtq_s8(v_2f, vs)),
            v_allow_ascii,
        );
        let ascii_ok_v = vorrq_u8(vorrq_u8(is_sp, is_lf), is_punct);

        if fold_script2b_step::<16>(
            neon_movemask(lead0_v),
            neon_movemask(trail0_v),
            neon_movemask(lead1_v),
            neon_movemask(trail1_v),
            neon_movemask(ascii_ok_v),
            neon_movemask(is_sp),
            neon_movemask(is_lf),
            rej_dd,
            rej_sl,
            &mut pos,
            &mut scalars,
            &mut lf_count,
            &mut prev_sp,
            &mut has_non_ws,
        ) {
            return Script2bScanResult {
                consumed: pos,
                scalars,
                lf_count,
                end_sp: prev_sp,
                has_non_ws,
            };
        }
    }

    scan_script2b_tail_scalar(
        bytes,
        if IS_CYRILLIC {
            Script2bKind::Cyrillic
        } else {
            Script2bKind::Arabic
        },
        pos,
        scalars,
        lf_count,
        prev_sp,
        has_non_ws,
        allow_lf,
        allow_ascii,
        rej_dd,
        rej_sl,
    )
}

#[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
#[allow(clippy::too_many_arguments)]
fn scan_script2b_wasm128<const IS_CYRILLIC: bool>(
    bytes: &[u8],
    allow_lf: bool,
    allow_ascii: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> Script2bScanResult {
    use core::arch::wasm32::{
        i8x16_eq, i8x16_gt, i8x16_splat, u8x16_bitmask, v128, v128_and, v128_load, v128_or,
    };

    let v_sp = i8x16_splat(0x20);
    let v_lf = i8x16_splat(0x0A);
    let v_allow_lf = i8x16_splat(if allow_ascii && allow_lf { -1 } else { 0 });
    let v_allow_ascii = i8x16_splat(if allow_ascii { -1 } else { 0 });
    let v_2b = i8x16_splat(0x2B);
    let v_2f = i8x16_splat(0x2F);

    let v_l0 = i8x16_splat(if IS_CYRILLIC { -48 } else { -40 });
    let v_l1 = i8x16_splat(if IS_CYRILLIC { -47 } else { -39 });
    let v_t0_lo = i8x16_splat(if IS_CYRILLIC { -113 } else { -96 });
    let v_t0_hi = i8x16_splat(if IS_CYRILLIC { -64 } else { -69 });
    let v_m127 = i8x16_splat(-127);
    let v_m112 = i8x16_splat(-112);
    let v_m111 = i8x16_splat(-111);
    let v_m128 = i8x16_splat(-128);
    let v_m117 = i8x16_splat(-117);

    let mut pos = 0usize;
    let mut scalars = 0u64;
    let mut lf_count = 0u64;
    let mut prev_sp = prev_sp_init;
    let mut has_non_ws = false;

    while let Some(chunk) = bytes.get(pos..pos + 16) {
        crate::scan_meter::examined!(16);
        // SAFETY: `chunk` is a valid shared slice of exactly 16 bytes, and
        // `v128_load` performs an unaligned 16-byte load in WebAssembly simd128.
        let v = unsafe { v128_load(chunk.as_ptr().cast::<v128>()) };
        let lead0_v = i8x16_eq(v, v_l0);
        let lead1_v = i8x16_eq(v, v_l1);
        let (trail0_v, trail1_v) = if IS_CYRILLIC {
            let t0 = v128_or(
                v128_and(i8x16_gt(v, v_t0_lo), i8x16_gt(v_t0_hi, v)),
                i8x16_eq(v, v_m127),
            );
            let t1 = v128_or(i8x16_gt(v_m112, v), i8x16_eq(v, v_m111));
            (t0, t1)
        } else {
            let t0 = v128_and(i8x16_gt(v, v_t0_lo), i8x16_gt(v_t0_hi, v));
            let t1 = v128_and(i8x16_gt(v, v_m128), i8x16_gt(v_m117, v));
            (t0, t1)
        };
        let is_sp = v128_and(i8x16_eq(v, v_sp), v_allow_ascii);
        let is_lf = v128_and(i8x16_eq(v, v_lf), v_allow_lf);
        let is_punct = v128_and(
            v128_and(i8x16_gt(v, v_2b), i8x16_gt(v_2f, v)),
            v_allow_ascii,
        );
        let ascii_ok_v = v128_or(v128_or(is_sp, is_lf), is_punct);

        if fold_script2b_step::<16>(
            u32::from(u8x16_bitmask(lead0_v)),
            u32::from(u8x16_bitmask(trail0_v)),
            u32::from(u8x16_bitmask(lead1_v)),
            u32::from(u8x16_bitmask(trail1_v)),
            u32::from(u8x16_bitmask(ascii_ok_v)),
            u32::from(u8x16_bitmask(is_sp)),
            u32::from(u8x16_bitmask(is_lf)),
            rej_dd,
            rej_sl,
            &mut pos,
            &mut scalars,
            &mut lf_count,
            &mut prev_sp,
            &mut has_non_ws,
        ) {
            return Script2bScanResult {
                consumed: pos,
                scalars,
                lf_count,
                end_sp: prev_sp,
                has_non_ws,
            };
        }
    }

    scan_script2b_tail_scalar(
        bytes,
        if IS_CYRILLIC {
            Script2bKind::Cyrillic
        } else {
            Script2bKind::Arabic
        },
        pos,
        scalars,
        lf_count,
        prev_sp,
        has_non_ws,
        allow_lf,
        allow_ascii,
        rej_dd,
        rej_sl,
    )
}

/// Scan the longest valid 2-byte script (Cyrillic or Arabic) prefix of `bytes`, optionally
/// including ASCII space, LF, and safe punctuation (`,` / `-` / `.`).
#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_script2b(
    bytes: &[u8],
    kind: Script2bKind,
    allow_lf: bool,
    allow_ascii: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> Script2bScanResult {
    #[cfg(all(feature = "simd", target_arch = "x86_64"))]
    {
        if bytes.len() >= 32 && avx2_available() {
            return match kind {
                Script2bKind::Cyrillic => {
                    // SAFETY: `avx2_available()` detected AVX2 and POPCNT on this CPU.
                    unsafe {
                        scan_script2b_avx2::<true>(
                            bytes,
                            allow_lf,
                            allow_ascii,
                            rej_dd,
                            rej_sl,
                            prev_sp_init,
                        )
                    }
                }
                Script2bKind::Arabic => {
                    // SAFETY: `avx2_available()` detected AVX2 and POPCNT on this CPU.
                    unsafe {
                        scan_script2b_avx2::<false>(
                            bytes,
                            allow_lf,
                            allow_ascii,
                            rej_dd,
                            rej_sl,
                            prev_sp_init,
                        )
                    }
                }
            };
        }
    }
    #[cfg(all(feature = "simd", target_arch = "aarch64"))]
    {
        if bytes.len() >= 16 {
            return match kind {
                Script2bKind::Cyrillic => {
                    // SAFETY: NEON is mandatory on all AArch64 targets.
                    unsafe {
                        scan_script2b_neon::<true>(
                            bytes,
                            allow_lf,
                            allow_ascii,
                            rej_dd,
                            rej_sl,
                            prev_sp_init,
                        )
                    }
                }
                Script2bKind::Arabic => {
                    // SAFETY: NEON is mandatory on all AArch64 targets.
                    unsafe {
                        scan_script2b_neon::<false>(
                            bytes,
                            allow_lf,
                            allow_ascii,
                            rej_dd,
                            rej_sl,
                            prev_sp_init,
                        )
                    }
                }
            };
        }
    }
    #[cfg(all(feature = "simd", target_arch = "wasm32", target_feature = "simd128"))]
    {
        if bytes.len() >= 16 {
            return match kind {
                Script2bKind::Cyrillic => scan_script2b_wasm128::<true>(
                    bytes,
                    allow_lf,
                    allow_ascii,
                    rej_dd,
                    rej_sl,
                    prev_sp_init,
                ),
                Script2bKind::Arabic => scan_script2b_wasm128::<false>(
                    bytes,
                    allow_lf,
                    allow_ascii,
                    rej_dd,
                    rej_sl,
                    prev_sp_init,
                ),
            };
        }
    }
    scan_script2b_portable(
        bytes,
        kind,
        allow_lf,
        allow_ascii,
        rej_dd,
        rej_sl,
        prev_sp_init,
    )
}

/// Locally-proven UTF-8 wrapper around [`scan_ascii_span`].
///
/// Every byte consumed by `scan_ascii_span` is either ASCII (`0x09`, `0x0A`, `0x20..=0x7E`) or a
/// complete 2-byte UTF-8 sequence `0xC3 0x80..=0xBF`, so the returned prefix is guaranteed valid
/// UTF-8 without a second validation pass.
#[inline]
pub(crate) fn scan_ascii_span_str(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    allow_latin1: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> (&str, SpanScanResult) {
    let res = scan_ascii_span(
        bytes,
        allow_lf,
        allow_tab,
        allow_latin1,
        rej_dd,
        rej_sl,
        prev_sp_init,
    );
    let prefix = bytes.get(..res.consumed).unwrap_or(&[]);
    #[cfg(feature = "simd")]
    // SAFETY: `scan_ascii_span` only consumes valid ASCII bytes (`0x09`, `0x0A`, `0x20..=0x7E`)
    // and complete valid 2-byte UTF-8 sequences (`0xC3` followed by `0x80..=0xBF`, excluding
    // `0x97`/`0xB7`), so `prefix` is strictly valid RFC 3629 UTF-8.
    let s = unsafe { core::str::from_utf8_unchecked(prefix) };
    #[cfg(not(feature = "simd"))]
    let s = {
        crate::scan_meter::examined!(prefix.len());
        core::str::from_utf8(prefix).unwrap_or("")
    };
    (s, res)
}

/// Locally-proven UTF-8 wrapper around [`scan_ascii_span`] that also validates the remaining tail
/// once when `scan_ascii_span` stops early, avoiding a second UTF-8 pass over the scanned prefix.
#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_ascii_span_or_full_str(
    bytes: &[u8],
    allow_lf: bool,
    allow_tab: bool,
    allow_latin1: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> (Option<&str>, SpanScanResult) {
    let res = scan_ascii_span(
        bytes,
        allow_lf,
        allow_tab,
        allow_latin1,
        rej_dd,
        rej_sl,
        prev_sp_init,
    );
    if res.consumed == bytes.len() {
        #[cfg(feature = "simd")]
        // SAFETY: `scan_ascii_span` consumed all of `bytes`, and only consumes valid ASCII bytes
        // (`0x09`, `0x0A`, `0x20..=0x7E`) and complete valid 2-byte UTF-8 sequences (`0xC3`
        // followed by `0x80..=0xBF`, excluding `0x97`/`0xB7`).
        let s = Some(unsafe { core::str::from_utf8_unchecked(bytes) });
        #[cfg(not(feature = "simd"))]
        let s = {
            crate::scan_meter::examined!(bytes.len());
            core::str::from_utf8(bytes).ok()
        };
        return (s, res);
    }
    if res.consumed > 0
        && let Some(tail) = bytes.get(res.consumed..)
        && {
            crate::scan_meter::examined!(tail.len());
            core::str::from_utf8(tail).is_ok()
        }
    {
        #[cfg(feature = "simd")]
        // SAFETY: `bytes[..res.consumed]` was validated by `scan_ascii_span` and
        // `bytes[res.consumed..]` was validated by `core::str::from_utf8`.
        let s = Some(unsafe { core::str::from_utf8_unchecked(bytes) });
        #[cfg(not(feature = "simd"))]
        let s = {
            crate::scan_meter::examined!(bytes.len());
            core::str::from_utf8(bytes).ok()
        };
        return (s, res);
    }
    (None, res)
}

/// Locally-proven UTF-8 wrapper around [`scan_script2b`].
///
/// Every byte consumed by `scan_script2b` is either valid ASCII (`0x0A`, `0x20`, `0x2C..=0x2E`) or
/// a complete valid 2-byte Cyrillic/Arabic UTF-8 sequence, so the returned prefix is guaranteed
/// valid UTF-8 without a second validation pass.
#[cfg(test)]
#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_script2b_str(
    bytes: &[u8],
    kind: Script2bKind,
    allow_lf: bool,
    allow_ascii: bool,
    rej_dd: bool,
    rej_sl: bool,
    prev_sp_init: bool,
) -> (&str, Script2bScanResult) {
    let res = scan_script2b(
        bytes,
        kind,
        allow_lf,
        allow_ascii,
        rej_dd,
        rej_sl,
        prev_sp_init,
    );
    let prefix = bytes.get(..res.consumed).unwrap_or(&[]);
    #[cfg(feature = "simd")]
    // SAFETY: `scan_script2b` only consumes valid ASCII bytes (`0x0A`, `0x20`, `0x2C..=0x2E`)
    // and complete valid 2-byte Cyrillic/Arabic UTF-8 sequences.
    let s = unsafe { core::str::from_utf8_unchecked(prefix) };
    #[cfg(not(feature = "simd"))]
    let s = {
        crate::scan_meter::examined!(prefix.len());
        core::str::from_utf8(prefix).unwrap_or("")
    };
    (s, res)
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
            if !cfg!(miri) && avx2_available() {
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

    /// Byte-at-a-time specification of [`scan_ascii_span_indent`]: LF allowed, interior tab
    /// and repeated `U+0020`/`U+0009` refused except inside a run that starts a line.
    fn indent_reference(
        bytes: &[u8],
        allow_latin1: bool,
        rej_sl: bool,
        mut prev_sp: bool,
        mut prev_lf: bool,
    ) -> IndentScanResult {
        let mut i = 0usize;
        let mut scalars = 0u64;
        let mut lf_count = 0u64;
        let mut has_non_ws = false;
        // Length of the current line-leading run of spaces/tabs, capped at 2.
        let mut in_lead = 0u8;
        let mut runs = 0u64;
        while let Some(&b) = bytes.get(i) {
            let width = match b {
                b' ' | b'\t' => {
                    let is_lead = in_lead > 0 || prev_lf;
                    if b == b'\t' && !is_lead {
                        break;
                    }
                    if prev_sp && !is_lead {
                        break;
                    }
                    in_lead = if is_lead { (in_lead + 1).min(2) } else { 0 };
                    prev_lf = false;
                    prev_sp = true;
                    1
                }
                b'\n' => {
                    if rej_sl && prev_sp {
                        break;
                    }
                    prev_sp = false;
                    prev_lf = true;
                    in_lead = 0;
                    lf_count += 1;
                    1
                }
                0x21..=0x7E => 1,
                0xC3 if allow_latin1
                    && bytes
                        .get(i + 1)
                        .is_some_and(|&t| (t & 0xC0) == 0x80 && t != 0x97 && t != 0xB7) =>
                {
                    2
                }
                _ => break,
            };
            if !matches!(b, b' ' | b'\t' | b'\n') {
                if in_lead >= 2 {
                    runs += 1;
                }
                in_lead = 0;
                prev_lf = false;
                prev_sp = false;
                has_non_ws = true;
            }
            i += width;
            scalars += 1;
        }
        IndentScanResult {
            span: SpanScanResult {
                consumed: i,
                scalars,
                lf_count,
                end_sp: prev_sp,
                has_non_ws,
            },
            leading_indent_runs: runs,
            pending_lead: prev_sp && in_lead >= 2 && bytes.get(i).is_some_and(|&b| b >= 0x80),
        }
    }

    #[test]
    fn leading_indent_scan_matches_reference_across_boundaries() {
        let mut buf = Vec::new();
        for n in 0..=40 {
            buf.extend_from_slice(b"a\n");
            buf.extend(std::iter::repeat_n(b' ', n));
            buf.extend_from_slice(b"x\n");
        }
        for n in 0..=18 {
            buf.extend_from_slice(b"a\n");
            buf.extend(std::iter::repeat_n(b'\t', n));
            buf.extend_from_slice(b"x\n");
        }
        buf.extend_from_slice(
            "a\n  \u{00E4}b  c\n\t\u{00E4}d\n\t\t\u{00E4}e\n \t \u{00E4}f\n\t\u{00A0}g\n\t\t\u{00A0}h\n  \u{00A0}d\n  \n\t\n\t\t\n    \n   \t\n  \u{00D7}\n\t\u{0001}\n  \u{0001}\n  \u{00C3}\n\t\u{0101}\n\t\t\u{0101}"
                .as_bytes(),
        );
        for allow_latin1 in [false, true] {
            for rej_sl in [false, true] {
                for prev_lf in [false, true] {
                    for prev_sp in [false, true] {
                        if prev_sp && prev_lf {
                            continue;
                        }
                        for start in 0..buf.len().min(96) {
                            for end in start..=buf.len().min(start + 130) {
                                let s = &buf[start..end];
                                let reference =
                                    indent_reference(s, allow_latin1, rej_sl, prev_sp, prev_lf);
                                let at = format!(
                                    "latin1={allow_latin1} rej_sl={rej_sl} prev_lf={prev_lf} prev_sp={prev_sp} range={start}..{end}"
                                );
                                let port = scan_ascii_span_indent_portable(
                                    s,
                                    allow_latin1,
                                    rej_sl,
                                    prev_sp,
                                    prev_lf,
                                );
                                assert_eq!(port, reference, "portable {at}");
                                let fast = scan_ascii_span_indent(
                                    s,
                                    allow_latin1,
                                    rej_sl,
                                    prev_sp,
                                    prev_lf,
                                );
                                assert_eq!(fast, reference, "dispatched {at}");
                            }
                        }
                        // Sweep the tab and mixed-indent tail too.
                        let tail_start = buf.len().saturating_sub(260);
                        for start in (tail_start..buf.len()).step_by(3) {
                            for end in (start..=buf.len()).step_by(5) {
                                let s = &buf[start..end];
                                let reference =
                                    indent_reference(s, allow_latin1, rej_sl, prev_sp, prev_lf);
                                let port = scan_ascii_span_indent_portable(
                                    s,
                                    allow_latin1,
                                    rej_sl,
                                    prev_sp,
                                    prev_lf,
                                );
                                assert_eq!(port, reference, "portable tail {start}..{end}");
                                let fast = scan_ascii_span_indent(
                                    s,
                                    allow_latin1,
                                    rej_sl,
                                    prev_sp,
                                    prev_lf,
                                );
                                assert_eq!(fast, reference, "dispatched tail {start}..{end}");
                            }
                        }
                    }
                }
            }
        }
        // 40 and 70 leading spaces/tabs cross the 32-byte AVX2 and 16-byte NEON/simd128 boundaries.
        let long_indent = format!("a\n{}x\n{}y\n", " ".repeat(40), " ".repeat(70));
        let r = scan_ascii_span_indent(long_indent.as_bytes(), true, true, false, false);
        assert_eq!(r.span.consumed, long_indent.len());
        assert_eq!(r.leading_indent_runs, 2);
        let long_tabs = format!("a\n{}x\n{}y\n", "\t".repeat(40), "\t".repeat(70));
        let rt = scan_ascii_span_indent(long_tabs.as_bytes(), true, true, false, false);
        assert_eq!(rt.span.consumed, long_tabs.len());
        assert_eq!(rt.leading_indent_runs, 2);
        // Single leading tab passes without counting as a repeated-spaces run.
        let single_tab = scan_ascii_span_indent(b"a\n\tx\n\ty\n", true, true, false, false);
        assert_eq!(single_tab.span.consumed, 8);
        assert_eq!(single_tab.leading_indent_runs, 0);
        // Single leading tab before non-ASCII does not leave a pending repeated-spaces run.
        let single_tab_pend =
            scan_ascii_span_indent("a\n\t\u{0101}".as_bytes(), true, true, false, false);
        assert_eq!(single_tab_pend.span.consumed, 3);
        assert!(!single_tab_pend.pending_lead);
        // Two leading tabs before non-ASCII leave a pending repeated-spaces run.
        let two_tab_pend =
            scan_ascii_span_indent("a\n\t\t\u{0101}".as_bytes(), true, true, false, false);
        assert_eq!(two_tab_pend.span.consumed, 4);
        assert!(two_tab_pend.pending_lead);
        // Mixed leading space+tab counts as one run.
        let mixed = scan_ascii_span_indent(b"a\n \tx\n\t y\n", true, true, false, false);
        assert_eq!(mixed.span.consumed, 10);
        assert_eq!(mixed.leading_indent_runs, 2);
        // Spaces or tabs at offset 0 without a preceding LF stop at the second space / first tab.
        let at_zero = scan_ascii_span_indent(b"  hello", true, true, false, false);
        assert_eq!(at_zero.span.consumed, 1);
        assert_eq!(at_zero.leading_indent_runs, 0);
        let tab_at_zero = scan_ascii_span_indent(b"\thello", true, true, false, false);
        assert_eq!(tab_at_zero.span.consumed, 0);
        assert_eq!(tab_at_zero.leading_indent_runs, 0);
        // A blank line of spaces or tabs stops at its LF for line-end whitespace.
        let blank_line = scan_ascii_span_indent(b"a\n  \nb", true, true, false, false);
        assert_eq!(blank_line.span.consumed, 4);
        assert_eq!(blank_line.leading_indent_runs, 0);
        let blank_tab = scan_ascii_span_indent(b"a\n\t\nb", true, true, false, false);
        assert_eq!(blank_tab.span.consumed, 3);
        assert_eq!(blank_tab.leading_indent_runs, 0);
        // A single leading space is not a run.
        let single_indent = scan_ascii_span_indent(b"a\n b\n c", true, true, false, false);
        assert_eq!(single_indent.span.consumed, 7);
        assert_eq!(single_indent.leading_indent_runs, 0);
        // Leading spaces before an unconsumed non-ASCII scalar leave the run pending.
        let pending = scan_ascii_span_indent("a\n  \u{0101}".as_bytes(), true, true, false, false);
        assert_eq!(pending.span.consumed, 4);
        assert!(pending.pending_lead);
    }

    #[test]
    fn script2b_simd_matches_portable_and_oracle() {
        let cyr_pat = "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}, \u{043C}\u{0438}\u{0440}! \u{0401}\u{0451}-\u{044F}.\n".as_bytes();
        let arab_pat = "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627} \u{0628}\u{0627}\u{0644}\u{0639}\u{0627}\u{0644}\u{0645}, \u{0641}\u{064A}-\u{0647}\u{0630}\u{0627}.\n".as_bytes();

        for (kind, pat) in [
            (Script2bKind::Cyrillic, cyr_pat),
            (Script2bKind::Arabic, arab_pat),
        ] {
            let mut backing = [0u8; 160];
            for (idx, b) in backing.iter_mut().enumerate() {
                *b = pat[idx % pat.len()];
            }
            for allow_lf in [false, true] {
                for allow_ascii in [false, true] {
                    for rej_dd in [false, true] {
                        for rej_sl in [false, true] {
                            for prev_sp in [false, true] {
                                for len in 0..=100usize {
                                    let s = &backing[..len];
                                    let port = scan_script2b_portable(
                                        s,
                                        kind,
                                        allow_lf,
                                        allow_ascii,
                                        rej_dd,
                                        rej_sl,
                                        prev_sp,
                                    );
                                    let simd = scan_script2b(
                                        s,
                                        kind,
                                        allow_lf,
                                        allow_ascii,
                                        rej_dd,
                                        rej_sl,
                                        prev_sp,
                                    );
                                    assert_eq!(
                                        simd, port,
                                        "kind={kind:?} len={len} flags=({allow_lf},{allow_ascii},{rej_dd},{rej_sl},{prev_sp})"
                                    );
                                }
                                for align in 0..32usize {
                                    let s = &backing[align..align + 73];
                                    assert_eq!(
                                        scan_script2b(
                                            s,
                                            kind,
                                            allow_lf,
                                            allow_ascii,
                                            rej_dd,
                                            rej_sl,
                                            prev_sp,
                                        ),
                                        scan_script2b_portable(
                                            s,
                                            kind,
                                            allow_lf,
                                            allow_ascii,
                                            rej_dd,
                                            rej_sl,
                                            prev_sp,
                                        )
                                    );
                                }
                            }
                        }
                    }
                }
            }

            // Every byte 0..=255 at every offset 0..=64 inside a clean 80-byte buffer.
            let mut buf = [0u8; 80];
            let pair = match kind {
                Script2bKind::Cyrillic => [0xD0u8, 0xB0u8],
                Script2bKind::Arabic => [0xD8u8, 0xA8u8],
            };
            for (idx, b) in buf.iter_mut().enumerate() {
                *b = pair[idx % 2];
            }
            for off in 0..=64usize {
                for b in 0u8..=255 {
                    let saved = buf[off];
                    buf[off] = b;
                    assert_eq!(
                        scan_script2b(&buf, kind, true, true, true, true, false),
                        scan_script2b_portable(&buf, kind, true, true, true, true, false),
                        "kind={kind:?} off={off} b={b:#04x}"
                    );
                    buf[off] = saved;
                }
            }

            // Every (lead, 0..=255) pair straddling 16B and 32B boundaries.
            let leads = match kind {
                Script2bKind::Cyrillic => [0xD0u8, 0xD1u8],
                Script2bKind::Arabic => [0xD8u8, 0xD9u8],
            };
            for off in [0usize, 14, 15, 16, 30, 31, 32, 33, 62, 63, 64] {
                for lead in leads {
                    let s0 = buf[off];
                    let s1 = buf[off + 1];
                    for b1 in 0u8..=255 {
                        buf[off] = lead;
                        buf[off + 1] = b1;
                        assert_eq!(
                            scan_script2b(&buf, kind, true, true, true, true, false),
                            scan_script2b_portable(&buf, kind, true, true, true, true, false),
                            "kind={kind:?} boundary off={off} lead={lead:#04x} b1={b1:#04x}"
                        );
                    }
                    buf[off] = s0;
                    buf[off + 1] = s1;
                }
            }

            // Space/LF pairs across boundaries.
            for off in [15usize, 31, 63] {
                let s0 = buf[off];
                let s1 = buf[off + 1];
                for a in [b' ', b'\n', b'.'] {
                    for b in [b' ', b'\n', b'.'] {
                        buf[off] = a;
                        buf[off + 1] = b;
                        for rej_dd in [false, true] {
                            for rej_sl in [false, true] {
                                assert_eq!(
                                    scan_script2b(&buf, kind, true, true, rej_dd, rej_sl, false),
                                    scan_script2b_portable(
                                        &buf, kind, true, true, rej_dd, rej_sl, false
                                    )
                                );
                            }
                        }
                    }
                }
                buf[off] = s0;
                buf[off + 1] = s1;
            }
        }
    }

    #[test]
    fn scan_str_wrappers_match_from_utf8() {
        let samples: &[&[u8]] = &[
            b"",
            b"hello world\n\t",
            b"T\xc3\xa4m\xc3\xa4 on pitk\xc3\xa4 testi",
            b"bad \xc3\x28 tail",
            b"bad \xc3",
            b"overlong \xc0\xaf",
            b"surrogate \xed\xa0\x80",
            b"ff \xff",
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}, \u{043C}\u{0438}\u{0440}".as_bytes(),
            "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627} \u{0628}\u{0627}\u{0644}\u{0639}\u{0627}\u{0644}\u{0645}".as_bytes(),
            b"\xd0\x90\xd0\xb0\xd0",
            b"\xd8\xa7\xd8\xff",
        ];
        for &s in samples {
            for allow_latin1 in [false, true] {
                let (got_s, got_r) =
                    scan_ascii_span_str(s, true, true, allow_latin1, false, false, false);
                assert_eq!(got_s.as_bytes(), &s[..got_r.consumed]);
                assert_eq!(core::str::from_utf8(&s[..got_r.consumed]).unwrap(), got_s);
            }
            for kind in [Script2bKind::Cyrillic, Script2bKind::Arabic] {
                let (got_s, got_r) = scan_script2b_str(s, kind, true, true, false, false, false);
                assert_eq!(got_s.as_bytes(), &s[..got_r.consumed]);
                assert_eq!(core::str::from_utf8(&s[..got_r.consumed]).unwrap(), got_s);
            }
        }
        // Long ASCII + Latin-1 portable ramp check (exercises 32B/256B chunk loop with allow_latin1).
        let mut long_buf = Vec::new();
        for _ in 0..4 {
            long_buf.extend_from_slice(&[b'a'; 300]);
            long_buf.extend_from_slice("\u{00E4}".as_bytes());
        }
        long_buf.extend_from_slice(&[b'b'; 300]);
        let port = scan_ascii_span_portable(&long_buf, true, true, true, true, true, false);
        let simd = scan_ascii_span(&long_buf, true, true, true, true, true, false);
        assert_eq!(port.consumed, long_buf.len());
        assert_eq!(simd, port);
    }
}
