//! Blocked-SIMD ASCII and paged singleton clean-text fast paths for `prose@1` and `label@1`.
//!
//! These fast paths certify clean `Pass` outcomes only (zero repairs, zero refusals).
//! On any miss, repair, contextual trigger, or limit risk, they fall back cleanly
//! and deterministically to the full `run_core` evaluator.

#[cfg(feature = "edition-u18")]
use crate::PackId;
use crate::accounting::WorkMeter;
#[cfg(feature = "edition-u18")]
use crate::accounting::require_output_bytes;
#[cfg(all(feature = "edition-u18", feature = "pack-latin"))]
use crate::generated_properties::{LATIN_CLEAN_INDEX, LATIN_CLEAN_PAGES};
#[cfg(feature = "edition-u18")]
use crate::generated_properties::{
    SINGLETON_CLEAN_MID, SINGLETON_CLEAN_PAGES, SINGLETON_CLEAN_TOP, SINGLETON_CLEAN_VALUES,
};
use crate::profile::CompiledPlan;
use crate::{Counts, Exhaustion, PackSet};
#[cfg(feature = "edition-u18")]
use crate::{FieldId, Unit};
#[cfg(feature = "edition-u18")]
use bounded_unicode::Edition;

#[cfg(feature = "edition-u18")]
const BLOCK: usize = 256;
#[cfg(feature = "edition-u18")]
const LATIN_FAMILY_MASK: u8 = 0b11_1001;

#[cfg_attr(not(feature = "edition-u18"), allow(dead_code))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CleanFastPathKind {
    Empty,
    AsciiBlocked,
    AsciiThenSingleton,
    SingletonPaged,
}

impl CleanFastPathKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty-fast-path",
            Self::AsciiBlocked => "ascii-blocked",
            Self::AsciiThenSingleton => "ascii-then-singleton",
            Self::SingletonPaged => "singleton-paged",
        }
    }
}

pub(crate) struct CleanCert {
    pub(crate) counts: Counts,
    pub(crate) output_bytes: u64,
    #[cfg_attr(not(feature = "edition-u18"), allow(dead_code))]
    pub(crate) kind: CleanFastPathKind,
}

#[cfg(feature = "edition-u18")]
enum AsciiScan {
    CleanAscii,
    Fallback(usize),
    DirectRunCore,
}

#[cfg(feature = "edition-u18")]
pub(crate) fn try_clean_fast_path(
    plan: &CompiledPlan,
    packs: Option<&PackSet>,
    decoded: &str,
    output_limit: u64,
    decoded_already_charged: bool,
    work: &mut WorkMeter<'_>,
) -> Result<Option<CleanCert>, Exhaustion> {
    let Some(field) = plan.clean_field_kind else {
        return Ok(None);
    };
    if plan.edition != Edition::U18_0_2026 {
        return Ok(None);
    }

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
        work.check_cancelled()?;
        if plan.min_limits.iter().flatten().any(|&min| min > 0) {
            return Ok(None);
        }
        if !decoded_already_charged {
            require_output_bytes(0, output_limit)?;
        }
        return Ok(Some(CleanCert {
            counts: Counts {
                bytes: 0,
                scalars: 0,
                utf16_units: 0,
                graphemes: 0,
                unicode_version: plan.edition.unicode_version(),
            },
            output_bytes: 0,
            kind: CleanFastPathKind::Empty,
        }));
    }

    let is_label = field == FieldId::LABEL_V1;
    let ascii_admits_latin = packs.is_none_or(|p| p.contains(PackId::LATIN_V1));
    let ((scalars, utf16_units), kind) = if ascii_admits_latin {
        match scan_ascii_blocked(decoded.as_bytes(), is_label, work)? {
            AsciiScan::CleanAscii => (
                (decoded.len(), decoded.len()),
                CleanFastPathKind::AsciiBlocked,
            ),
            AsciiScan::DirectRunCore => return Ok(None),
            AsciiScan::Fallback(clean_end) => {
                let Some(pair) = scan_singleton_from(decoded, clean_end, is_label, packs, work)?
                else {
                    return Ok(None);
                };
                (pair, CleanFastPathKind::AsciiThenSingleton)
            }
        }
    } else {
        let Some(pair) = scan_singleton_from(decoded, 0, is_label, packs, work)? else {
            return Ok(None);
        };
        (pair, CleanFastPathKind::SingletonPaged)
    };

    let scalars_u64 = u64::try_from(scalars).unwrap_or(u64::MAX);
    let utf16_u64 = u64::try_from(utf16_units).unwrap_or(u64::MAX);
    let vals = [total_bytes, scalars_u64, utf16_u64, scalars_u64];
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

    if !decoded_already_charged {
        require_output_bytes(total_bytes, output_limit)?;
    }

    Ok(Some(CleanCert {
        counts: Counts {
            bytes: decoded.len(),
            scalars,
            utf16_units,
            graphemes: scalars,
            unicode_version: plan.edition.unicode_version(),
        },
        output_bytes: total_bytes,
        kind,
    }))
}

#[cfg(not(feature = "edition-u18"))]
pub(crate) fn try_clean_fast_path(
    _plan: &CompiledPlan,
    _packs: Option<&PackSet>,
    _decoded: &str,
    _output_limit: u64,
    _decoded_already_charged: bool,
    _work: &mut WorkMeter<'_>,
) -> Result<Option<CleanCert>, Exhaustion> {
    Ok(None)
}

#[cfg(feature = "edition-u18")]
fn reduce_pairs_prose(prev: &[u8], curr: &[u8]) -> bool {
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

#[cfg(feature = "edition-u18")]
fn reduce_pairs_label(prev: &[u8], curr: &[u8]) -> bool {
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

#[cfg(feature = "edition-u18")]
#[inline]
fn reduce_pairs_bad(prev: &[u8], curr: &[u8], is_label: bool) -> bool {
    if is_label {
        reduce_pairs_label(prev, curr)
    } else {
        reduce_pairs_prose(prev, curr)
    }
}

#[cfg(feature = "edition-u18")]
fn scan_ascii_blocked(
    bytes: &[u8],
    is_label: bool,
    work: &mut WorkMeter<'_>,
) -> Result<AsciiScan, Exhaustion> {
    let n = bytes.len();
    let Some(&b0) = bytes.first() else {
        return Ok(AsciiScan::CleanAscii);
    };
    work.read(1)?;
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
        work.read(BLOCK)?;
        if reduce_pairs_bad(prev, curr, is_label) {
            return Ok(AsciiScan::Fallback(i));
        }
        i = end;
    }
    if i < n {
        let tail_len = n - i;
        let (Some(prev), Some(curr)) = (bytes.get(i - 1..n - 1), bytes.get(i..n)) else {
            return Err(Exhaustion::Internal);
        };
        work.read(tail_len)?;
        if reduce_pairs_bad(prev, curr, is_label) {
            return Ok(AsciiScan::Fallback(i));
        }
    }

    if bytes.last() == Some(&b' ') {
        return Ok(AsciiScan::DirectRunCore);
    }
    Ok(AsciiScan::CleanAscii)
}

#[cfg(all(feature = "edition-u18", feature = "pack-latin"))]
#[inline]
pub(crate) fn latin_clean_contains(scalar: char) -> bool {
    let cp = u32::from(scalar);
    let Some(&id) = LATIN_CLEAN_INDEX.get((cp >> 9) as usize) else {
        return false;
    };
    let Some(page) = LATIN_CLEAN_PAGES.get(usize::from(id)) else {
        return false;
    };
    let Some(&byte) = page.get(((cp >> 3) & 63) as usize) else {
        return false;
    };
    (byte & (1u8 << (cp & 7))) != 0
}

#[cfg(feature = "edition-u18")]
#[inline]
pub(crate) fn singleton_clean_row(scalar: char) -> u16 {
    let cp = u32::from(scalar);
    let Some(&top) = SINGLETON_CLEAN_TOP.get((cp >> 9) as usize) else {
        return 0;
    };
    let mid_idx = (usize::from(top) << 5) | (((cp >> 4) & 31) as usize);
    let Some(&page) = SINGLETON_CLEAN_MID.get(mid_idx) else {
        return 0;
    };
    let page_idx = (usize::from(page) << 4) | ((cp & 15) as usize);
    let Some(&row_id) = SINGLETON_CLEAN_PAGES.get(page_idx) else {
        return 0;
    };
    SINGLETON_CLEAN_VALUES
        .get(usize::from(row_id))
        .copied()
        .unwrap_or(0)
}

#[cfg(feature = "edition-u18")]
fn scan_singleton_from(
    text: &str,
    clean_end: usize,
    is_label: bool,
    packs: Option<&PackSet>,
    work: &mut WorkMeter<'_>,
) -> Result<Option<(usize, usize)>, Exhaustion> {
    let Some(tail) = text.get(clean_end..) else {
        return Err(Exhaustion::Internal);
    };
    let mut scalars = clean_end;
    let mut utf16_units = clean_end;
    let prev_byte = clean_end
        .checked_sub(1)
        .and_then(|idx| text.as_bytes().get(idx).copied());
    let mut prev_char = prev_byte.map(char::from);

    #[cfg(feature = "pack-latin")]
    if packs.is_some_and(|p| p.is_latin_only()) {
        let mut chars = tail.chars();
        while !chars.as_str().is_empty() {
            work.charge_u64(1)?;
            let Some(ch) = chars.next() else {
                break;
            };
            work.record_reads(ch.len_utf8());
            if !latin_clean_contains(ch) {
                return Ok(None);
            }
            if is_label {
                if ch == '\n' || (ch == ' ' && matches!(prev_char, None | Some(' '))) {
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

    let selected_mask = u16::from(packs.map_or(0x0F, |p| p.mask()));
    let mut family_mask = if prev_byte.is_some_and(|b| b.is_ascii_alphabetic()) {
        LATIN_FAMILY_MASK
    } else {
        0x3F
    };
    let mut chars = tail.chars();
    while !chars.as_str().is_empty() {
        work.charge_u64(1)?;
        let Some(ch) = chars.next() else {
            break;
        };
        work.record_reads(ch.len_utf8());
        let row = singleton_clean_row(ch);
        if (row & selected_mask) == 0 {
            return Ok(None);
        }
        if is_label {
            if ch == '\n' || (ch == ' ' && matches!(prev_char, None | Some(' '))) {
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
        } else {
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
