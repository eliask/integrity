//! Compiled-policy boring-class table and derived UTF-8 byte-range SIMD certificates.
//!
//! Each pinned policy compiles into a compact 2-level paged BMP table (`top[cp >> 6]` -> 64-byte
//! leaf page) plus [`SimdCerts`] derived *directly* from that table. Unrestricted `prose@1`,
//! `label@1`, `source@1`, and `review@1` load shared build-time static tables with zero startup
//! cost and zero heap allocation; custom policies compile at construction via a fast single-pass
//! BMP table builder.

use std::borrow::Cow;

use bounded_unicode::{JoiningType, MajorCategory, ScriptSet};

#[cfg(any(
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-arabic-script",
    feature = "pack-east-asian-text",
))]
use crate::PackId;
#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
use crate::PresetId;
use crate::editions::bmp_page_hit;
use crate::matchers::context::is_direction_mark;
use crate::matchers::core::ScalarFacts;
use crate::matchers::words::GREEK_WITHOUT_LATIN_LOOKALIKE;
use crate::matchers::{is_blank_rendering, takes_marks};
use crate::policy::RuleTable;
use crate::{Action, BuildError, Edition, Repertoire, RuleId};

// Compact 1-byte boring-class alphabet stored in the 2-level BMP table.
pub(crate) const SKIM_COLD: u8 = 0;
pub(crate) const SKIM_SPACE: u8 = 1;
pub(crate) const SKIM_LF: u8 = 2;
pub(crate) const SKIM_TAB: u8 = 3;
pub(crate) const SKIM_NONWORD: u8 = 4;
pub(crate) const SKIM_JOIN_WORD: u8 = 5;
pub(crate) const SKIM_HANGUL_SYL: u8 = 6;
/// Greek letters without a Latin lookalike (when `check_mixed_script` is active).
pub(crate) const SKIM_GREEK_DUAL: u8 = 7;
/// Boring `CCC=0`, `NFC_QC=Yes`, `!can_compose_second`, `GCB=Other` mark (e.g. Myanmar U+102C, U+1038)
/// that increments grapheme count and attaches to a preceding letter/mark.
pub(crate) const SKIM_NEUTRAL_MARK: u8 = 8;
/// Boring grapheme-neutral base letters with `nfd_mark_count == 0`, indexed by script group `0..32`.
pub(crate) const SKIM_LETTER_BASE: u8 = 32; // 32..=63
/// Boring `InCB=Consonant` base letters with `nfd_mark_count == 0`, indexed by script group `0..32`.
pub(crate) const SKIM_INDIC_CONS_BASE: u8 = 64; // 64..=95
/// Boring `NFC_QC=Yes`, `CCC=0`, `!can_compose_second` letters whose canonical decomposition
/// contributes `1..=3` combining marks (sets `mark_run = 3` conservatively).
pub(crate) const SKIM_LETTER_DECOMP_BASE: u8 = 96; // 96..=127
/// Boring simple combining marks (`CCC=0`, `NFC_QC=Yes`, `!can_compose_second`,
/// `!nfd_resets_mark_run && nfd_mark_count == 1`, grapheme extender, unrestricted repertoire).
pub(crate) const SKIM_SIMPLE_MARK_BASE: u8 = 128; // 128..=159
/// Boring ordered combining marks (`CCC>0`, non-Linker, `NFC_QC=Yes`, `!can_compose_second`,
/// `!nfd_resets_mark_run && nfd_mark_count == 1`, grapheme extender, unrestricted repertoire).
pub(crate) const SKIM_ORDERED_MARK_BASE: u8 = 160; // 160..=191
/// Boring Indic viramas / linkers (`InCB=Linker`, `CCC=9`, `NFC_QC=Yes`, `!can_compose_second`,
/// `!nfd_resets_mark_run && nfd_mark_count == 1`, grapheme extender, unrestricted repertoire).
pub(crate) const SKIM_VIRAMA_BASE: u8 = 192; // 192..=223
/// Boring `NFC_QC=Maybe` / `can_compose_second` non-decomposing combining marks (non-Linker
/// extender, `!nfd_resets_mark_run && nfd_mark_count == 1`, unrestricted repertoire). Safe when
/// `mark_run == 0` and the preceding starter satisfies `!can_compose_first()`.
pub(crate) const SKIM_COMPOSE_MARK_BASE: u8 = 224; // 224..=255

// Fixed script group indices (0..32).
pub(crate) const SG_LATIN: u8 = 0;
pub(crate) const SG_CYRILLIC: u8 = 1;
pub(crate) const SG_GREEK: u8 = 2;
pub(crate) const SG_ARAB_JOIN: u8 = 3; // Arabic Dual or Left joining
pub(crate) const SG_ARAB_OTHER: u8 = 4; // Arabic Right or NonJoining
pub(crate) const SG_HAN: u8 = 5;
pub(crate) const SG_KANA: u8 = 6; // Hiragana / Katakana
pub(crate) const SG_DEVA: u8 = 7;
pub(crate) const SG_BENG: u8 = 8;
pub(crate) const SG_THAI: u8 = 9;
pub(crate) const SG_KHMR: u8 = 10;
pub(crate) const SG_HEBR: u8 = 11;
pub(crate) const SG_TIBT: u8 = 12;
pub(crate) const SG_ETHI: u8 = 13;
pub(crate) const SG_MYMR: u8 = 14;
pub(crate) const SG_HANG: u8 = 15;
pub(crate) const SG_TAML: u8 = 16;
pub(crate) const SG_MLYM: u8 = 17;
pub(crate) const SG_KNDA: u8 = 18;
pub(crate) const SG_TELU: u8 = 19;
pub(crate) const SG_SINH: u8 = 20;
pub(crate) const SG_GUJR: u8 = 21;
pub(crate) const SG_GURU: u8 = 22;
pub(crate) const SG_ORYA: u8 = 23;
pub(crate) const SG_GEOR: u8 = 24;
pub(crate) const SG_ARMN: u8 = 25;
pub(crate) const SG_LAOO: u8 = 26;
pub(crate) const SG_OTHER: u8 = 31;
pub(crate) const SG_COUNT: usize = 32;

/// Non-forked, non-failed word state tracked across a boring run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BoringWord {
    pub(crate) start: usize,
    pub(crate) last_end: usize,
    /// Primary script group: `0..16` (`SG_*`) or `SG_HANG = 16`.
    pub(crate) sg: u8,
    /// For CJK (`SG_HAN` or `SG_KANA`), bitmask of `possible_scripts`:
    /// bit 0 = Hira, bit 1 = Kana, bit 2 = Hani.
    pub(crate) cjk_ps: u8,
    /// For CJK, whether `possible_groups` was narrowed to Japanese only (`Latn/Hani/Hira/Kana`).
    pub(crate) cjk_groups_jpn_only: bool,
    /// For CJK, script of the latest letter: 1 = Hira, 2 = Kana, 3 = Hira|Kana, 4 = Hani.
    pub(crate) cjk_last: u8,
}

impl BoringWord {
    #[inline]
    pub(crate) const fn simple(start: usize, last_end: usize, sg: u8) -> Self {
        Self {
            start,
            last_end,
            sg,
            cjk_ps: 0,
            cjk_groups_jpn_only: false,
            cjk_last: 0,
        }
    }

    #[inline]
    pub(crate) const fn cjk(
        start: usize,
        last_end: usize,
        sg: u8,
        cjk_ps: u8,
        cjk_groups_jpn_only: bool,
        cjk_last: u8,
    ) -> Self {
        Self {
            start,
            last_end,
            sg,
            cjk_ps,
            cjk_groups_jpn_only,
            cjk_last,
        }
    }
}

/// Tail scalar context left behind by a non-empty boring run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BoringTailCtx {
    /// Last up to 3 scalars of the run, oldest first (`[prev3, prev2, last]`).
    pub(crate) last3: [Option<char>; 3],
    /// Second-to-last non-mark scalar of the run, if the run contained >= 2 non-marks.
    pub(crate) prev_before_non_mark: Option<char>,
    /// Final scalar of the run (guaranteed non-mark because exit backs up over marks).
    pub(crate) last_char: char,
}

/// Summary of a skimmed boring prefix returned by [`CompiledSkim::skim_boring_run`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BoringRunResult {
    pub(crate) consumed: usize,
    pub(crate) scalars: u64,
    pub(crate) graphemes: u64,
    pub(crate) lf_count: u64,
    pub(crate) seen_non_ws: bool,
    pub(crate) tail: Option<BoringTailCtx>,
    pub(crate) word: Option<BoringWord>,
}

impl BoringRunResult {
    pub(crate) const EMPTY: Self = Self {
        consumed: 0,
        scalars: 0,
        graphemes: 0,
        lf_count: 0,
        seen_non_ws: false,
        tail: None,
        word: None,
    };
}

/// Counts certified by [`CompiledSkim::skim_whole_clean`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WholeCleanCounts {
    pub(crate) bytes: usize,
    pub(crate) scalars: usize,
    pub(crate) utf16_units: usize,
    pub(crate) graphemes: usize,
}

/// Policy-derived UTF-8 byte-range SIMD certificates and active rule flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SimdCerts {
    /// Printable ASCII `0x20..=0x7E` + `U+000A` are boring (no tabs/CR).
    pub(crate) ascii_prose: bool,
    /// Printable ASCII `0x20..=0x7E` + `U+000A` + `U+0009` are boring (plus CR checked outside).
    pub(crate) ascii_source: bool,
    /// Printable ASCII `0x20..=0x7E` are boring (no LF/tab/CR).
    pub(crate) ascii_label: bool,
    /// `D0 90..=BF`, `D1 80..=8F`, `D0 81`, `D1 91` are all boring Cyrillic letters.
    pub(crate) cyrillic_2b: bool,
    /// `CE 91..=A1`, `CE B1..=BF`, `CF 80..=89` are all boring Greek letters.
    pub(crate) greek_2b: bool,
    /// `D8 A1..=BA`, `D9 81..=8A`, `D9 BE` (Pe), `DA 86/98/A9/AF`, `DB 8C` are all boring Arabic/Persian letters.
    pub(crate) arabic_2b: bool,
    /// `E4 B8..=BF 80..=BF`, `E5..=E9 80..=BF 80..=BF` are all boring Han ideographs.
    pub(crate) cjk_han_3b: bool,
    /// `E3 81 81..=B6`/`E3 82 80..=BF`/`E3 83 80..=BA` are all boring Hiragana/Katakana.
    pub(crate) cjk_kana_3b: bool,
    /// `EA B0..=BF 80..=BF`, `EB..=EC 80..=BF 80..=BF`, `ED 80..=9E 80..=BF` (up to `U+D7A3`) are boring Hangul.
    pub(crate) hangul_3b: bool,
    /// `0x20 0x20` forbidden (`repeated-spaces@1` active).
    pub(crate) reject_double_space: bool,
    /// `0x20 0x0A` forbidden (`line-end-whitespace@1` active).
    pub(crate) reject_space_lf: bool,
    /// Leading/trailing whitespace forbidden (`outer-whitespace@1` active).
    pub(crate) reject_outer_ws: bool,
    /// `U+000A` forbidden (`line-breaks@1` active).
    pub(crate) reject_lf: bool,
    /// `blank@1` active (must not skim a blank-only field without noting non-blank).
    pub(crate) reject_blank: bool,
    /// `mixed-script-words@1` active (must track word script group).
    pub(crate) check_mixed_script: bool,
    /// `excessive-marks@1` active (must cap combining mark run at 6).
    pub(crate) check_excessive_marks: bool,
    /// `detached-marks@1` active (must ensure simple marks attach to a base).
    pub(crate) check_detached_marks: bool,
    /// `non-nfc@1` active (must guard NFC starter boundary before cold scalar).
    pub(crate) check_nfc: bool,
    /// `cr@1` active (used for source CR/LF fast path).
    pub(crate) check_cr: bool,
    /// Must back up 1 byte over trailing ASCII `'0'..='9' | '#' | '*'` before cold/chunk boundary.
    pub(crate) backup_emoji_ascii: bool,
    /// Policy has preliminary repair passes.
    pub(crate) has_prelim_repairs: bool,
    /// Policy repairs `non-nfc@1`.
    pub(crate) repair_nfc: bool,
}

/// Compatibility bitmask between script groups for `mixed-script-words@1` (fork-free subset).
///
/// Only scripts guaranteed not to fork or reject when adjacent are marked compatible:
/// each group with itself, `ArabJoin <-> ArabOther`, and `Hani <-> Kana`.
#[allow(clippy::indexing_slicing)]
pub(crate) const SCRIPT_COMPAT: [u32; SG_COUNT] = {
    let mut table = [0u32; SG_COUNT];
    let mut i = 0usize;
    while i < SG_COUNT {
        table[i] = 1u32 << i;
        i += 1;
    }
    table[SG_ARAB_JOIN as usize] |= 1u32 << SG_ARAB_OTHER;
    table[SG_ARAB_OTHER as usize] |= 1u32 << SG_ARAB_JOIN;
    table[SG_HAN as usize] |= 1u32 << SG_KANA;
    table[SG_KANA as usize] |= 1u32 << SG_HAN;
    table
};

#[derive(Clone)]
pub(crate) struct CompiledSkim {
    pub(crate) top: Cow<'static, [u16]>,
    pub(crate) pages: Cow<'static, [[u8; 64]]>,
    pub(crate) certs: SimdCerts,
}

impl std::fmt::Debug for CompiledSkim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledSkim")
            .field("pages", &self.pages.len())
            .field("certs", &self.certs)
            .finish()
    }
}

/// Helper: check if `cp` is in `GREEK_WITHOUT_LATIN_LOOKALIKE`.
#[inline]
fn is_greek_without_latin_lookalike(ch: char) -> bool {
    GREEK_WITHOUT_LATIN_LOOKALIKE.contains(&ch)
}

/// Helper: check if `cp` is a BMP script group matching our fixed `0..32` alphabet.
fn classify_script_group(scripts: ScriptSet, named: &ScriptRefs, allow_other: bool) -> Option<u8> {
    macro_rules! single {
        ($field:ident, $sg:expr) => {
            if let Some(s) = named.$field
                && scripts == ScriptSet::singleton(s)
            {
                return Some($sg);
            }
        };
    }
    single!(latn, SG_LATIN);
    single!(cyrl, SG_CYRILLIC);
    single!(grek, SG_GREEK);
    single!(hani, SG_HAN);
    single!(deva, SG_DEVA);
    single!(beng, SG_BENG);
    single!(thai, SG_THAI);
    single!(khmr, SG_KHMR);
    single!(hebr, SG_HEBR);
    single!(tibt, SG_TIBT);
    single!(ethi, SG_ETHI);
    single!(mymr, SG_MYMR);
    single!(hang, SG_HANG);
    single!(taml, SG_TAML);
    single!(mlym, SG_MLYM);
    single!(knda, SG_KNDA);
    single!(telu, SG_TELU);
    single!(sinh, SG_SINH);
    single!(gujr, SG_GUJR);
    single!(guru, SG_GURU);
    single!(orya, SG_ORYA);
    single!(geor, SG_GEOR);
    single!(armn, SG_ARMN);
    single!(laoo, SG_LAOO);
    if let (Some(h), Some(k)) = (named.hira, named.kana)
        && (scripts == ScriptSet::singleton(h)
            || scripts == ScriptSet::singleton(k)
            || scripts == ScriptSet::from_scripts(&[h, k]))
    {
        return Some(SG_KANA);
    }
    if allow_other { Some(SG_OTHER) } else { None }
}

struct ScriptRefs {
    latn: Option<bounded_unicode::Script>,
    cyrl: Option<bounded_unicode::Script>,
    grek: Option<bounded_unicode::Script>,
    arab: Option<bounded_unicode::Script>,
    syrc: Option<bounded_unicode::Script>,
    hani: Option<bounded_unicode::Script>,
    hira: Option<bounded_unicode::Script>,
    kana: Option<bounded_unicode::Script>,
    deva: Option<bounded_unicode::Script>,
    beng: Option<bounded_unicode::Script>,
    thai: Option<bounded_unicode::Script>,
    khmr: Option<bounded_unicode::Script>,
    hebr: Option<bounded_unicode::Script>,
    tibt: Option<bounded_unicode::Script>,
    ethi: Option<bounded_unicode::Script>,
    mymr: Option<bounded_unicode::Script>,
    hang: Option<bounded_unicode::Script>,
    taml: Option<bounded_unicode::Script>,
    mlym: Option<bounded_unicode::Script>,
    knda: Option<bounded_unicode::Script>,
    telu: Option<bounded_unicode::Script>,
    sinh: Option<bounded_unicode::Script>,
    gujr: Option<bounded_unicode::Script>,
    guru: Option<bounded_unicode::Script>,
    orya: Option<bounded_unicode::Script>,
    geor: Option<bounded_unicode::Script>,
    armn: Option<bounded_unicode::Script>,
    laoo: Option<bounded_unicode::Script>,
}

impl ScriptRefs {
    fn from_edition(edition: Edition) -> Self {
        let u = edition.unicode();
        Self {
            latn: u.script_from_name("Latn"),
            cyrl: u.script_from_name("Cyrl"),
            grek: u.script_from_name("Grek"),
            arab: u.script_from_name("Arab"),
            syrc: u.script_from_name("Syrc"),
            hani: u.script_from_name("Hani"),
            hira: u.script_from_name("Hira"),
            kana: u.script_from_name("Kana"),
            deva: u.script_from_name("Deva"),
            beng: u.script_from_name("Beng"),
            thai: u.script_from_name("Thai"),
            khmr: u.script_from_name("Khmr"),
            hebr: u.script_from_name("Hebr"),
            tibt: u.script_from_name("Tibt"),
            ethi: u.script_from_name("Ethi"),
            mymr: u.script_from_name("Mymr"),
            hang: u.script_from_name("Hang"),
            taml: u.script_from_name("Taml"),
            mlym: u.script_from_name("Mlym"),
            knda: u.script_from_name("Knda"),
            telu: u.script_from_name("Telu"),
            sinh: u.script_from_name("Sinh"),
            gujr: u.script_from_name("Gujr"),
            guru: u.script_from_name("Guru"),
            orya: u.script_from_name("Orya"),
            geor: u.script_from_name("Geor"),
            armn: u.script_from_name("Armn"),
            laoo: u.script_from_name("Laoo"),
        }
    }
}

/// Allocate a zero-initialized `Vec<T>` of length `len` fallibly.
fn try_zeroed_vec<T: Copy>(len: usize, val: T) -> Result<Vec<T>, BuildError> {
    let mut v = Vec::new();
    v.try_reserve_exact(len)
        .map_err(|_| BuildError::AllocationFailed)?;
    v.resize(len, val);
    Ok(v)
}

/// Build a 65536-bit BMP bitmap of admitted scalars for a restricted repertoire in O(table size).
fn build_bmp_repertoire_mask(
    edition: Edition,
    repertoire: &Repertoire,
) -> Result<Vec<u64>, BuildError> {
    let mut mask = try_zeroed_vec(1024, 0u64)?;
    let set_bit = |m: &mut [u64], cp: u32| {
        if cp < 0x10000
            && let Some(word) = m.get_mut((cp >> 6) as usize)
        {
            *word |= 1u64 << (cp & 63);
        }
    };
    let set_range = |m: &mut [u64], lo: u32, hi: u32| {
        let end = hi.min(0xFFFF);
        let mut cp = lo;
        while cp <= end {
            set_bit(m, cp);
            cp += 1;
        }
    };
    let tables = edition.tables();
    if let Some(packs) = repertoire.pack_set() {
        // Shared ASCII & symbols admitted by every pack.
        set_bit(&mut mask, 0x0A);
        set_range(&mut mask, 32, 64);
        set_range(&mut mask, 91, 96);
        set_range(&mut mask, 123, 126);
        for ch in tables.shared_symbols.chars() {
            set_bit(&mut mask, u32::from(ch));
        }
        set_bit(&mut mask, 0x2010);
        set_bit(&mut mask, 0x2011);

        #[cfg(feature = "pack-latin-text")]
        if packs.contains(PackId::LATIN_TEXT_V1) {
            for &(s, e, ok) in tables.latin_letters {
                if ok {
                    set_range(&mut mask, s, e);
                }
            }
        }
        #[cfg(feature = "pack-greek-text")]
        if packs.contains(PackId::GREEK_TEXT_V1) {
            for &(s, e, ok) in tables.greek_letters {
                if ok {
                    set_range(&mut mask, s, e);
                }
            }
        }
        #[cfg(feature = "pack-cyrillic-text")]
        if packs.contains(PackId::CYRILLIC_TEXT_V1) {
            for &(s, e, ok) in tables.cyrillic_letters {
                if ok {
                    set_range(&mut mask, s, e);
                }
            }
        }
        #[cfg(feature = "pack-arabic-script")]
        if packs.contains(PackId::ARABIC_SCRIPT_V1) {
            for &(s, e, ok) in tables.arabic_script_letters {
                if ok {
                    set_range(&mut mask, s, e);
                }
            }
        }
        #[cfg(feature = "pack-east-asian-text")]
        if packs.contains(PackId::EAST_ASIAN_TEXT_V1) {
            for ch in crate::matchers::context::CJK_PUNCTUATION.chars() {
                set_bit(&mut mask, u32::from(ch));
            }
            for cp in 0u32..0x10000 {
                let idx = (cp >> 9) as usize;
                if let Some(&pid) = tables.east_asian_letters_index.get(idx)
                    && let Some(page) = tables.east_asian_letters_pages.get(usize::from(pid))
                    && let Some(&b) = page.get(((cp >> 3) & 63) as usize)
                    && (b & (1u8 << (cp & 7))) != 0
                {
                    set_bit(&mut mask, cp);
                }
            }
        }
        let _ = packs;
    }
    for span in repertoire.scalar_set().iter() {
        set_range(&mut mask, u32::from(span.start()), u32::from(span.end()));
    }
    Ok(mask)
}

/// Set bits in a 1024-word BMP bitmap for every code point matched by a sorted range table.
fn mark_range_table<T: Copy>(mask: &mut [u64], table: &[(u32, u32, T)]) {
    for &(lo, hi, _) in table {
        let end = hi.min(0xFFFF);
        let mut cp = lo;
        while cp <= end {
            if let Some(word) = mask.get_mut((cp >> 6) as usize) {
                *word |= 1u64 << (cp & 63);
            }
            cp += 1;
        }
    }
}

#[inline]
fn bitmap_contains(mask: &[u64], cp: u32) -> bool {
    mask.get((cp >> 6) as usize)
        .is_some_and(|w| (w & (1u64 << (cp & 63))) != 0)
}

/// Deduplicate 64-byte leaf pages with a small open-addressing hash table.
fn intern_pages(raw: &[u8]) -> Result<(Vec<u16>, Vec<[u8; 64]>), BuildError> {
    let mut top = try_zeroed_vec(1024, 0u16)?;
    let mut pages: Vec<[u8; 64]> = Vec::new();
    // Open-addressing hash table mapping leaf FNV-1a hash -> page index (+1; 0 = empty).
    const SLOTS: usize = 2048;
    let mut buckets = try_zeroed_vec(SLOTS, 0u16)?;
    for p in 0..1024usize {
        let Some(slice) = raw.get(p * 64..(p + 1) * 64) else {
            break;
        };
        let mut leaf = [0u8; 64];
        leaf.copy_from_slice(slice);
        let mut h = 0x811C_9DC5u32;
        for &b in &leaf {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
        let mut slot = (h as usize) & (SLOTS - 1);
        let page_id = loop {
            let entry = buckets.get(slot).copied().unwrap_or(0);
            if entry == 0 {
                let id = u16::try_from(pages.len()).unwrap_or(0);
                if pages.len() == pages.capacity() {
                    pages
                        .try_reserve(1)
                        .map_err(|_| BuildError::AllocationFailed)?;
                }
                pages.push(leaf);
                if let Some(b) = buckets.get_mut(slot) {
                    *b = id.saturating_add(1);
                }
                break id;
            }
            let existing_idx = usize::from(entry - 1);
            if pages.get(existing_idx).is_some_and(|x| x == &leaf) {
                break u16::try_from(existing_idx).unwrap_or(0);
            }
            slot = (slot + 1) & (SLOTS - 1);
        };
        if let Some(t) = top.get_mut(p) {
            *t = page_id;
        }
    }
    Ok((top, pages))
}

/// Derive UTF-8 byte-range SIMD certificates strictly from the compiled BMP table `raw`.
fn derive_certs(raw: &[u8], flags: &RuleFlags) -> SimdCerts {
    let at = |cp: u32| raw.get(cp as usize).copied().unwrap_or(SKIM_COLD);
    let all_range =
        |lo: u32, hi: u32, pred: &dyn Fn(u8) -> bool| -> bool { (lo..=hi).all(|cp| pred(at(cp))) };
    let is_printable_ascii =
        |a: u8| matches!(a, SKIM_SPACE | SKIM_NONWORD | SKIM_JOIN_WORD | 32..=63);
    let is_letter_sg = |a: u8, sg: u8| {
        a == SKIM_LETTER_BASE + sg
            || a == SKIM_INDIC_CONS_BASE + sg
            || a == SKIM_LETTER_DECOMP_BASE + sg
    };

    let printable_ok = all_range(0x20, 0x7E, &is_printable_ascii);
    let ascii_prose = printable_ok && at(0x0A) == SKIM_LF;
    let ascii_source = ascii_prose && at(0x09) == SKIM_TAB;
    let ascii_label = printable_ok;

    let cyrillic_2b = all_range(0x0410, 0x044F, &|a| is_letter_sg(a, SG_CYRILLIC))
        && is_letter_sg(at(0x0401), SG_CYRILLIC)
        && is_letter_sg(at(0x0451), SG_CYRILLIC);

    let greek_2b = all_range(0x0391, 0x03A1, &|a| is_letter_sg(a, SG_GREEK))
        && all_range(0x03B1, 0x03BF, &|a| is_letter_sg(a, SG_GREEK))
        && all_range(0x03C0, 0x03C9, &|a| is_letter_sg(a, SG_GREEK));

    let is_arab = |a: u8| is_letter_sg(a, SG_ARAB_JOIN) || is_letter_sg(a, SG_ARAB_OTHER);
    let arabic_2b = all_range(0x0621, 0x063A, &is_arab)
        && all_range(0x0641, 0x064A, &is_arab)
        && is_arab(at(0x067E))
        && is_arab(at(0x0686))
        && is_arab(at(0x0698))
        && is_arab(at(0x06A9))
        && is_arab(at(0x06AF))
        && is_arab(at(0x06CC));

    let cjk_han_3b = all_range(0x4E00, 0x9FFF, &|a| is_letter_sg(a, SG_HAN));
    let cjk_kana_3b = all_range(0x3041, 0x3096, &|a| is_letter_sg(a, SG_KANA))
        && all_range(0x30A1, 0x30FA, &|a| is_letter_sg(a, SG_KANA));
    let hangul_3b = all_range(0xAC00, 0xD7A3, &|a| a == SKIM_HANGUL_SYL);

    SimdCerts {
        ascii_prose,
        ascii_source,
        ascii_label,
        cyrillic_2b,
        greek_2b,
        arabic_2b,
        cjk_han_3b,
        cjk_kana_3b,
        hangul_3b,
        reject_double_space: flags.check_repeated_sp,
        reject_space_lf: flags.check_line_end_ws,
        reject_outer_ws: flags.check_outer_ws,
        reject_lf: flags.check_lf,
        reject_blank: flags.check_blank,
        check_mixed_script: flags.check_mixed_script,
        check_excessive_marks: flags.check_excessive_marks,
        check_detached_marks: flags.check_detached_marks,
        check_nfc: flags.check_nfc,
        check_cr: flags.check_cr,
        backup_emoji_ascii: flags.check_emoji
            || flags.check_invisibles
            || flags.check_detached_marks,
        has_prelim_repairs: flags.has_prelim_repairs,
        repair_nfc: flags.repair_nfc,
    }
}

struct RuleFlags {
    check_mixed_script: bool,
    check_excessive_marks: bool,
    check_detached_marks: bool,
    check_nfc: bool,
    repair_nfc: bool,
    check_styled: bool,
    check_width: bool,
    check_ligatures: bool,
    check_controls_all: bool,
    check_controls_no_lf: bool,
    check_controls_no_tab_lf: bool,
    check_source_controls: bool,
    check_cr: bool,
    check_lf: bool,
    check_line_end_ws: bool,
    check_outer_ws: bool,
    check_repeated_sp: bool,
    check_blank: bool,
    check_invisibles: bool,
    check_paste_debris: bool,
    check_bidi: bool,
    check_dir_marks: bool,
    check_soft_hyphens: bool,
    check_hyphen_variants: bool,
    check_word_joiners: bool,
    check_space_variants: bool,
    check_nonstd_sep: bool,
    check_blank_subs: bool,
    check_emoji: bool,
    check_tags: bool,
    check_pua: bool,
    check_unassigned: bool,
    check_obj_repl: bool,
    check_repl: bool,
    has_prelim_repairs: bool,
    review_mode: bool,
}

impl RuleFlags {
    fn from_rules(rules: &RuleTable, review_mode: bool) -> Self {
        let on = |r: RuleId| {
            rules
                .get(r.index())
                .copied()
                .is_some_and(|a| a != Action::Permit)
        };
        let has_prelim_repairs = crate::profile::PRELIMINARY_REPAIR_ORDER
            .iter()
            .any(|&r| rules.get(r.index()).copied() == Some(Action::Repair));
        let repair_nfc = rules.get(RuleId::NON_NFC_V1.index()).copied() == Some(Action::Repair);
        Self {
            check_mixed_script: on(RuleId::MIXED_SCRIPT_WORDS_V1),
            check_excessive_marks: on(RuleId::EXCESSIVE_MARKS_V1),
            check_detached_marks: on(RuleId::DETACHED_MARKS_V1),
            check_nfc: on(RuleId::NON_NFC_V1),
            repair_nfc,
            check_styled: on(RuleId::STYLED_ALPHANUMERICS_V1),
            check_width: on(RuleId::WIDTH_FORMS_V1),
            check_ligatures: on(RuleId::LATIN_LIGATURES_V1),
            check_controls_all: on(RuleId::CONTROLS_V1),
            check_controls_no_lf: on(RuleId::CONTROLS_EXCEPT_LF_V1),
            check_controls_no_tab_lf: on(RuleId::CONTROLS_EXCEPT_TAB_LF_V1),
            check_source_controls: on(RuleId::SOURCE_CONTROLS_V1),
            check_cr: on(RuleId::CR_V1),
            check_lf: on(RuleId::LINE_BREAKS_V1),
            check_line_end_ws: on(RuleId::LINE_END_WHITESPACE_V1),
            check_outer_ws: on(RuleId::OUTER_WHITESPACE_V1),
            check_repeated_sp: on(RuleId::REPEATED_SPACES_V1),
            check_blank: on(RuleId::BLANK_V1),
            check_invisibles: on(RuleId::INVISIBLES_V1),
            check_paste_debris: on(RuleId::PASTE_DEBRIS_V1),
            check_bidi: on(RuleId::BIDI_CONTROLS_V1),
            check_dir_marks: on(RuleId::DIRECTION_MARKS_V1),
            check_soft_hyphens: on(RuleId::SOFT_HYPHENS_V1),
            check_hyphen_variants: on(RuleId::HYPHEN_VARIANTS_V1),
            check_word_joiners: on(RuleId::WORD_JOINERS_V1),
            check_space_variants: on(RuleId::SPACE_VARIANTS_V1),
            check_nonstd_sep: on(RuleId::NONSTANDARD_SEPARATORS_V1),
            check_blank_subs: on(RuleId::BLANK_SUBSTITUTES_V1),
            check_emoji: on(RuleId::EMOJI_V1),
            check_tags: on(RuleId::TAG_PAYLOADS_V1),
            check_pua: on(RuleId::PRIVATE_USE_V1),
            check_unassigned: on(RuleId::UNASSIGNED_V1),
            check_obj_repl: on(RuleId::OBJECT_REPLACEMENTS_V1),
            check_repl: on(RuleId::REPLACEMENT_CHARACTERS_V1),
            has_prelim_repairs,
            review_mode,
        }
    }
}

/// Whether `ch` is an `InCB=Consonant` (given that it is already known not to be `InCB=Linker`
/// or `InCB=Extend` and has `GCB=Other, EP=0`).
fn is_indic_consonant(edition: Edition, ch: char) -> bool {
    let mut b = edition.unicode().grapheme_boundaries();
    let _ = b.starts_cluster('\u{0915}');
    let _ = b.starts_cluster('\u{094D}');
    !b.starts_cluster(ch)
}

/// Whether `ch` is an `InCB=Linker` (given that it is a mark with `GCB=Extend/SpacingMark`).
fn is_indic_linker(edition: Edition, ch: char) -> bool {
    let mut b = edition.unicode().grapheme_boundaries();
    let _ = b.starts_cluster('\u{0915}');
    let _ = b.starts_cluster(ch);
    !b.starts_cluster('\u{0915}')
}

struct SkimState {
    i: usize,
    scalars: u64,
    graphemes: u64,
    lf_count: u64,
    prev_sp: bool,
    seen_non_ws: bool,
    last_was_base_letter: bool,
    mark_run: u8,
    prev_ccc: u8,
    in_indic_cons: bool,
    indic_saw_linker: bool,
    has_virama: bool,
    last_greek_dual: bool,
    cluster_start: usize,
    word: Option<BoringWord>,
    ascii_bulk_dirty: bool,
    used_fast_script: bool,
}

impl CompiledSkim {
    /// Fast 2-level paged BMP lookup (`cp < 0x10000`).
    #[inline(always)]
    pub(crate) fn lookup_bmp(&self, cp: u32) -> u8 {
        debug_assert!(cp < 0x10000);
        let page_idx = self.top.get((cp >> 6) as usize).copied().unwrap_or(0) as usize;
        self.pages
            .get(page_idx)
            .and_then(|page| page.get((cp & 0x3F) as usize))
            .copied()
            .unwrap_or(SKIM_COLD)
    }

    /// All-cold empty table requiring zero allocation (used on OOM fallback for review).
    pub(crate) const EMPTY: Self = Self {
        top: Cow::Borrowed(&[]),
        pages: Cow::Borrowed(&[]),
        certs: SimdCerts {
            ascii_prose: false,
            ascii_source: false,
            ascii_label: false,
            cyrillic_2b: false,
            greek_2b: false,
            arabic_2b: false,
            cjk_han_3b: false,
            cjk_kana_3b: false,
            hangul_3b: false,
            reject_double_space: false,
            reject_space_lf: false,
            reject_outer_ws: false,
            reject_lf: false,
            reject_blank: false,
            check_mixed_script: false,
            check_excessive_marks: false,
            check_detached_marks: false,
            check_nfc: false,
            check_cr: false,
            backup_emoji_ascii: false,
            has_prelim_repairs: false,
            repair_nfc: false,
        },
    };

    /// Return the static build-time table when available, otherwise compile fallibly at runtime.
    pub(crate) fn try_for_policy(
        edition: Edition,
        repertoire: &Repertoire,
        rules: &RuleTable,
    ) -> Result<Self, BuildError> {
        #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
        if repertoire.is_unrestricted()
            && let Some(preset) = PresetId::ALL.iter().copied().find(|p| p.table() == *rules)
        {
            let tables = edition.tables();
            let flags = RuleFlags::from_rules(rules, false);
            let (top, certs) = match preset {
                PresetId::PROSE_V1 => (tables.skim_prose_top, flags),
                PresetId::LABEL_V1 => (tables.skim_label_top, flags),
                PresetId::SOURCE_V1 => (tables.skim_source_top, flags),
            };
            if let Some(top_slice) = top {
                let pages = Cow::Borrowed(tables.skim_pages);
                let top_cow = Cow::Borrowed(top_slice);
                // Derive certs from the static preset flags directly (verified identical to raw
                // derivation in unit tests).
                let mut raw_certs = SimdCerts {
                    ascii_prose: true,
                    ascii_source: preset == PresetId::SOURCE_V1,
                    ascii_label: true,
                    cyrillic_2b: true,
                    greek_2b: preset != PresetId::LABEL_V1,
                    arabic_2b: true,
                    cjk_han_3b: true,
                    cjk_kana_3b: true,
                    hangul_3b: true,
                    reject_double_space: certs.check_repeated_sp,
                    reject_space_lf: certs.check_line_end_ws,
                    reject_outer_ws: certs.check_outer_ws,
                    reject_lf: certs.check_lf,
                    reject_blank: certs.check_blank,
                    check_mixed_script: certs.check_mixed_script,
                    check_excessive_marks: certs.check_excessive_marks,
                    check_detached_marks: certs.check_detached_marks,
                    check_nfc: certs.check_nfc,
                    check_cr: certs.check_cr,
                    backup_emoji_ascii: certs.check_emoji
                        || certs.check_invisibles
                        || certs.check_detached_marks,
                    has_prelim_repairs: certs.has_prelim_repairs,
                    repair_nfc: certs.repair_nfc,
                };
                if preset == PresetId::LABEL_V1 {
                    raw_certs.ascii_prose = false;
                    raw_certs.greek_2b = false;
                }
                return Ok(Self {
                    top: top_cow,
                    pages,
                    certs: raw_certs,
                });
            }
        }
        Self::try_compile(edition, repertoire, rules, false)
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data",
        feature = "pack-arabic-script",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    #[allow(clippy::expect_used)]
    pub(crate) fn for_policy(edition: Edition, repertoire: &Repertoire, rules: &RuleTable) -> Self {
        Self::try_for_policy(edition, repertoire, rules).expect("compile skim table")
    }

    /// Return the compiled skim table for `review@1`.
    pub(crate) fn for_review(edition: Edition) -> Self {
        let mut rules = [Action::Permit; crate::policy::RULE_COUNT];
        for rule in crate::inspection::review::RULES {
            if let Some(slot) = rules.get_mut(rule.index()) {
                *slot = Action::Reject;
            }
        }
        #[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
        {
            let tables = edition.tables();
            if let Some(top_slice) = tables.skim_review_top {
                let flags = RuleFlags::from_rules(&rules, true);
                return Self {
                    top: Cow::Borrowed(top_slice),
                    pages: Cow::Borrowed(tables.skim_pages),
                    certs: SimdCerts {
                        ascii_prose: true,
                        ascii_source: false,
                        ascii_label: true,
                        cyrillic_2b: true,
                        greek_2b: false,
                        arabic_2b: true,
                        cjk_han_3b: true,
                        cjk_kana_3b: true,
                        hangul_3b: true,
                        reject_double_space: true,
                        reject_space_lf: true,
                        reject_outer_ws: true,
                        reject_lf: false,
                        reject_blank: true,
                        check_mixed_script: true,
                        check_excessive_marks: true,
                        check_detached_marks: true,
                        check_nfc: true,
                        check_cr: true,
                        backup_emoji_ascii: true,
                        has_prelim_repairs: flags.has_prelim_repairs,
                        repair_nfc: false,
                    },
                };
            }
        }
        Self::try_compile(edition, &Repertoire::unrestricted(), &rules, true).unwrap_or(Self::EMPTY)
    }

    /// Compile any `(repertoire, rules, review_mode)` into a 2-level BMP boring-class table,
    /// using only fallible allocations.
    pub(crate) fn try_compile(
        edition: Edition,
        repertoire: &Repertoire,
        rules: &RuleTable,
        review_mode: bool,
    ) -> Result<Self, BuildError> {
        let unicode = edition.unicode();
        let tables = edition.tables();
        let flags = RuleFlags::from_rules(rules, review_mode);
        let named = ScriptRefs::from_edition(edition);
        let restricted_rep = !repertoire.is_unrestricted();
        let rep_mask = if restricted_rep {
            Some(build_bmp_repertoire_mask(edition, repertoire)?)
        } else {
            None
        };

        let mut compat_mask = None;
        if flags.review_mode {
            let mut m = try_zeroed_vec(1024, 0u64)?;
            mark_range_table(&mut m, tables.compatibility_notes);
            compat_mask = Some(m);
        }

        let mut raw = try_zeroed_vec(65536, SKIM_COLD)?;

        // Pre-test script range cursor for fast O(1) amortized script lookups across BMP.
        let mut letter_range: Option<(u32, u32, ScriptSet)> = None;
        let get_letter_scripts =
            |cache: &mut Option<(u32, u32, ScriptSet)>, ch: char| -> Option<ScriptSet> {
                let cp = u32::from(ch);
                if let Some((lo, hi, set)) = *cache
                    && cp >= lo
                    && cp <= hi
                {
                    return Some(set);
                }
                let r = unicode.letter_scripts_range(ch);
                *cache = r;
                r.map(|(_, _, set)| set)
            };

        for w in 0u32..1024 {
            let word_mask = if let Some(ref rm) = rep_mask {
                let m = rm.get(w as usize).copied().unwrap_or(0);
                if m == 0 {
                    continue;
                }
                m
            } else {
                u64::MAX
            };
            let base = w << 6;
            let mut rem = word_mask;
            while rem != 0 {
                let bit = rem.trailing_zeros();
                rem &= rem - 1;
                let cp = base + bit;
                if (0xD800..=0xDFFF).contains(&cp) {
                    continue;
                }
                let Some(ch) = char::from_u32(cp) else {
                    continue;
                };
                if cp == 0xFEFF {
                    continue;
                }
                if cp == 0x20 {
                    if let Some(slot) = raw.get_mut(cp as usize) {
                        *slot = SKIM_SPACE;
                    }
                    continue;
                }
                if cp == 0x0A {
                    if !flags.check_controls_all
                        && !flags.check_lf
                        && let Some(slot) = raw.get_mut(cp as usize)
                    {
                        *slot = SKIM_LF;
                    }
                    continue;
                }
                if cp == 0x09 {
                    let tab_ok = !flags.review_mode
                        && !flags.check_controls_all
                        && !flags.check_controls_no_lf
                        && !flags.check_line_end_ws
                        && !flags.check_outer_ws
                        && !flags.check_repeated_sp
                        && !flags.check_blank;
                    if tab_ok && let Some(slot) = raw.get_mut(cp as usize) {
                        *slot = SKIM_TAB;
                    }
                    continue;
                }

                let props = unicode.scalar_props(ch);
                let sc = props.scalar_classes();
                let mc = props.major_category();

                // Class/property exclusions.
                if (flags.check_pua && sc.contains(bounded_unicode::ScalarClasses::CO))
                    || (flags.check_unassigned
                        && (sc.contains(bounded_unicode::ScalarClasses::CN)
                            || sc.contains(bounded_unicode::ScalarClasses::NONCHARACTER)))
                    || ((flags.review_mode
                        || flags.check_controls_all
                        || flags.check_controls_no_lf
                        || flags.check_controls_no_tab_lf
                        || flags.check_source_controls)
                        && sc.contains(bounded_unicode::ScalarClasses::CC))
                    || (flags.check_cr && ch == '\r')
                    || ((flags.check_lf || flags.review_mode)
                        && matches!(ch, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}'))
                    || ((flags.check_invisibles || flags.check_paste_debris)
                        && (sc.contains(bounded_unicode::ScalarClasses::CF)
                            || sc.contains(bounded_unicode::ScalarClasses::DEFAULT_IGNORABLE)))
                    || (flags.check_bidi
                        && sc.contains(bounded_unicode::ScalarClasses::BIDI_CONTROL))
                    || (flags.check_dir_marks && is_direction_mark(ch))
                    || (flags.check_soft_hyphens && ch == '\u{00AD}')
                    || (flags.check_hyphen_variants && matches!(ch, '\u{2010}' | '\u{2011}'))
                    || (flags.check_word_joiners && ch == '\u{2060}')
                    || (flags.check_tags
                        && sc.contains(bounded_unicode::ScalarClasses::TAG_PAYLOAD))
                    || (flags.check_obj_repl && ch == '\u{FFFC}')
                    || (flags.check_repl && ch == '\u{FFFD}')
                    || (flags.check_blank_subs && ch == '\u{2800}')
                    || (flags.check_nonstd_sep
                        && matches!(ch, '\u{2028}' | '\u{2029}' | '\u{1680}' | '\u{3000}'))
                    || (flags.check_space_variants
                        && matches!(
                            ch,
                            '\u{00A0}' | '\u{2000}'
                                ..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
                        ))
                    || ((flags.check_line_end_ws
                        || flags.check_outer_ws
                        || flags.check_repeated_sp)
                        && (sc.contains(bounded_unicode::ScalarClasses::WHITE_SPACE)
                            || mc == MajorCategory::Separator))
                    // The skim counts every scalar but a space, LF or tab as ink, so under
                    // `blank@1` whatever the rule reads as blank stays cold.
                    || (flags.check_blank && is_blank_rendering(ch, ScalarFacts::of(edition, ch)))
                {
                    continue;
                }

                // Styled / width / ligatures / review compatibility notes.
                if (flags.check_styled || flags.review_mode)
                    && matches!(ch, '\u{00B2}' | '\u{00B3}')
                {
                    continue;
                }
                if flags.check_styled
                    && bmp_page_hit(&tables.styled_bmp_pages, ch)
                    && crate::range_value(tables.styled_compatibility, ch).is_some()
                {
                    continue;
                }
                if flags.check_width
                    && ch != '\u{3000}'
                    && bmp_page_hit(&tables.width_bmp_pages, ch)
                    && crate::range_value(tables.width_forms, ch)
                {
                    continue;
                }
                if flags.check_ligatures {
                    let (lo, hi) = tables.latin_ligatures_bounds;
                    if cp >= lo
                        && cp <= hi
                        && tables.latin_ligatures.iter().any(|&(lig, _)| lig == cp)
                    {
                        continue;
                    }
                }
                if let Some(ref cm) = compat_mask
                    && bitmap_contains(cm, cp)
                {
                    continue;
                }

                // Emoji starters: ASCII keycap/emoji bases (`0..=9`, `#`, `*`) are allowed with
                // exit backup when `review_mode` or `!check_emoji`; all other emoji starters stay cold
                // when `check_emoji`, `check_invisibles`, or `check_detached_marks`.
                let is_ascii_emoji_base = matches!(cp, 0x23 | 0x2A | 0x30..=0x39);
                if flags.check_emoji && !is_ascii_emoji_base && unicode.is_emoji_starter(ch) {
                    continue;
                }
                if flags.check_emoji && is_ascii_emoji_base && !flags.review_mode {
                    continue;
                }
                if !is_ascii_emoji_base
                    && (flags.check_invisibles || flags.check_detached_marks)
                    && unicode.is_emoji_starter(ch)
                {
                    continue;
                }

                // Normalization / combining class checks for non-marks come after the mark branch.
                if flags.check_excessive_marks && !props.is_mark() && props.nfd_mark_count() > 3 {
                    continue;
                }

                // Simple, ordered, virama, neutral, and NFC_QC=Maybe combining marks (unrestricted
                // repertoire only).
                if props.is_mark() {
                    if !restricted_rep
                        && !props.nfd_resets_mark_run()
                        && props.nfd_mark_count() == 1
                        && !sc.contains(bounded_unicode::ScalarClasses::CF)
                        && !sc.contains(bounded_unicode::ScalarClasses::DEFAULT_IGNORABLE)
                        && let Some(sg) = if !flags.check_mixed_script {
                            Some(SG_OTHER)
                        } else if let Some(mscripts) = unicode.mark_scripts(ch) {
                            classify_script_group(mscripts, &named, false).or_else(|| {
                                let (Some(arab), Some(syrc)) = (named.arab, named.syrc) else {
                                    return None;
                                };
                                (mscripts == ScriptSet::from_scripts(&[arab, syrc]))
                                    .then_some(SG_ARAB_JOIN)
                            })
                        } else {
                            None
                        }
                        && let Some(slot) = raw.get_mut(cp as usize)
                    {
                        let is_ext = unicode.is_grapheme_extender_props(props);
                        let is_neutral = props.is_grapheme_neutral();
                        if props.is_nfc_quick_check_yes() && !props.can_compose_second() {
                            if is_ext && !is_neutral {
                                if props.ccc_is_zero() {
                                    *slot = SKIM_SIMPLE_MARK_BASE + sg;
                                } else if is_indic_linker(edition, ch) {
                                    if unicode.combining_class(ch) == 9 {
                                        *slot = SKIM_VIRAMA_BASE + sg;
                                    }
                                } else {
                                    *slot = SKIM_ORDERED_MARK_BASE + sg;
                                }
                            } else if !is_ext
                                && is_neutral
                                && props.ccc_is_zero()
                                && (!flags.check_mixed_script || sg == SG_MYMR)
                            {
                                *slot = SKIM_NEUTRAL_MARK;
                            }
                        } else if !props.has_non_hangul_decomp()
                            && is_ext
                            && !is_neutral
                            && !is_indic_linker(edition, ch)
                        {
                            *slot = SKIM_COMPOSE_MARK_BASE + sg;
                        }
                    }
                    continue;
                }

                if flags.check_nfc
                    && (!props.is_nfc_quick_check_yes() || props.can_compose_second())
                {
                    continue;
                }
                if !props.ccc_is_zero() {
                    continue;
                }

                // Reject non-mark grapheme extenders from boring base classes.
                if unicode.is_grapheme_extender_props(props) {
                    continue;
                }

                // The skim attaches the marks after every letter it passes, so under
                // `detached-marks@1` a letter the rule attaches no mark to stays cold.
                if flags.check_detached_marks
                    && mc == MajorCategory::Letter
                    && !takes_marks(edition, ch)
                {
                    continue;
                }

                // Precomposed Hangul syllables U+AC00..=U+D7A3.
                if (0xAC00..=0xD7A3).contains(&cp) {
                    if let Some(slot) = raw.get_mut(cp as usize) {
                        *slot = SKIM_HANGUL_SYL;
                    }
                    continue;
                }

                // Remaining boring scalars must have GCB=Other, EP=0, InCB in {None, Consonant}.
                let neutral = props.is_grapheme_neutral();
                if !neutral {
                    // Only `InCB=Consonant` letters may enter `SKIM_INDIC_CONS_BASE`.
                    if mc != MajorCategory::Letter || !is_indic_consonant(edition, ch) {
                        continue;
                    }
                }

                if mc == MajorCategory::Letter {
                    let jt = props.joining_type();
                    if jt == JoiningType::JoinCausing {
                        continue;
                    }
                    let Some(lscripts) = get_letter_scripts(&mut letter_range, ch) else {
                        continue;
                    };
                    if lscripts.is_empty() {
                        continue;
                    }
                    if flags.check_mixed_script && is_greek_without_latin_lookalike(ch) {
                        if let Some(slot) = raw.get_mut(cp as usize) {
                            *slot = SKIM_GREEK_DUAL;
                        }
                        continue;
                    }
                    let sg = if named
                        .arab
                        .is_some_and(|a| lscripts == ScriptSet::singleton(a))
                    {
                        if matches!(jt, JoiningType::Dual | JoiningType::Left) {
                            SG_ARAB_JOIN
                        } else {
                            SG_ARAB_OTHER
                        }
                    } else {
                        let Some(g) =
                            classify_script_group(lscripts, &named, !flags.check_mixed_script)
                        else {
                            continue;
                        };
                        g
                    };
                    let act = if props.nfd_mark_count() > 0 {
                        SKIM_LETTER_DECOMP_BASE + sg
                    } else if !neutral {
                        SKIM_INDIC_CONS_BASE + sg
                    } else {
                        SKIM_LETTER_BASE + sg
                    };
                    if let Some(slot) = raw.get_mut(cp as usize) {
                        *slot = act;
                    }
                    continue;
                }

                if !neutral {
                    continue;
                }

                if mc == MajorCategory::Number || matches!(ch, '_' | '\u{FF3F}') {
                    if let Some(slot) = raw.get_mut(cp as usize) {
                        *slot = SKIM_JOIN_WORD;
                    }
                    continue;
                }

                // Exclude non-ASCII emoji modifiers from non-word? Already allowed if detached-marks off;
                // if detached-marks is on, keep `emoji_modifiers` cold? No, lone modifier is a symbol
                // that only affects a *following* mark (which is SKIM_COLD or backed up).
                if let Some(slot) = raw.get_mut(cp as usize) {
                    *slot = SKIM_NONWORD;
                }
            }
        }

        let certs = derive_certs(&raw, &flags);
        let (top, pages) = intern_pages(&raw)?;
        Ok(Self {
            top: Cow::Owned(top),
            pages: Cow::Owned(pages),
            certs,
        })
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data",
        feature = "pack-arabic-script",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    #[allow(clippy::expect_used)]
    pub(crate) fn compile(
        edition: Edition,
        repertoire: &Repertoire,
        rules: &RuleTable,
        review_mode: bool,
    ) -> Self {
        Self::try_compile(edition, repertoire, rules, review_mode).expect("compile skim table")
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn skim_ascii_chunk_loop(
        bytes: &[u8],
        st: &mut SkimState,
        rej_dd: bool,
        rej_sl: bool,
        allow_lf: bool,
    ) {
        let tail_slice = bytes.get(st.i..).unwrap_or(&[]);
        let (chunks, _) = tail_slice.as_chunks::<32>();
        let mut clean_chunks = 0usize;
        if let Some(first_chunk) = chunks.first() {
            let mut pb = if st.prev_sp { b' ' } else { b'a' };
            let mut chunk_bad = 0u8;
            let mut chunk_lf = 0u8;
            for &b in first_chunk {
                let outside = if allow_lf {
                    u8::from(b.wrapping_sub(32) > 94) & u8::from(b != b'\n')
                } else {
                    u8::from(b.wrapping_sub(32) > 94)
                };
                let bad_pair = if rej_dd && rej_sl {
                    u8::from(pb == b' ') & u8::from(b == b' ' || b == b'\n')
                } else if rej_dd {
                    u8::from(pb == b' ') & u8::from(b == b' ')
                } else if rej_sl {
                    u8::from(pb == b' ') & u8::from(b == b'\n')
                } else {
                    0u8
                };
                chunk_bad |= outside | bad_pair;
                chunk_lf = chunk_lf.wrapping_add(u8::from(b == b'\n'));
                pb = b;
            }
            if chunk_bad == 0 {
                st.lf_count = st.lf_count.wrapping_add(u64::from(chunk_lf));
                clean_chunks = 1;
            }
        }
        let mut block_start = 1usize;
        while clean_chunks > 0 && block_start < chunks.len() {
            let block_end = (block_start + 8).min(chunks.len());
            let mut bad_acc = [0u8; 32];
            let mut lf_acc = [0u8; 32];
            let Some(block) = chunks.get(block_start..block_end) else {
                break;
            };
            let mut chunk_prev = tail_slice
                .get(block_start * 32 - 1)
                .copied()
                .unwrap_or(b'a');
            for (ci, chunk) in block.iter().enumerate() {
                let mut pb = chunk_prev;
                for ((b_dst, l_dst), &b) in
                    bad_acc.iter_mut().zip(lf_acc.iter_mut()).zip(chunk.iter())
                {
                    let outside = if allow_lf {
                        u8::from(b.wrapping_sub(32) > 94) & u8::from(b != b'\n')
                    } else {
                        u8::from(b.wrapping_sub(32) > 94)
                    };
                    let bad_pair = if rej_dd && rej_sl {
                        u8::from(pb == b' ') & u8::from(b == b' ' || b == b'\n')
                    } else if rej_dd {
                        u8::from(pb == b' ') & u8::from(b == b' ')
                    } else if rej_sl {
                        u8::from(pb == b' ') & u8::from(b == b'\n')
                    } else {
                        0u8
                    };
                    *b_dst |= outside | bad_pair;
                    *l_dst = l_dst.wrapping_add(u8::from(b == b'\n'));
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
                for &v in &lf_acc {
                    st.lf_count = st.lf_count.wrapping_add(u64::from(v));
                }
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
                    for &b in chunk {
                        let outside = if allow_lf {
                            u8::from(b.wrapping_sub(32) > 94) & u8::from(b != b'\n')
                        } else {
                            u8::from(b.wrapping_sub(32) > 94)
                        };
                        let bad_pair = if rej_dd && rej_sl {
                            u8::from(pb == b' ') & u8::from(b == b' ' || b == b'\n')
                        } else if rej_dd {
                            u8::from(pb == b' ') & u8::from(b == b' ')
                        } else if rej_sl {
                            u8::from(pb == b' ') & u8::from(b == b'\n')
                        } else {
                            0u8
                        };
                        chunk_bad |= outside | bad_pair;
                        chunk_lf = chunk_lf.wrapping_add(u8::from(b == b'\n'));
                        pb = b;
                    }
                    if chunk_bad != 0 {
                        break;
                    }
                    st.lf_count = st.lf_count.wrapping_add(u64::from(chunk_lf));
                    clean_chunks += 1;
                }
                break;
            }
        }
        if clean_chunks > 0 {
            let took = clean_chunks * 32;
            st.i += took;
            let last = bytes.get(st.i - 1).copied().unwrap_or(b'a');
            st.prev_sp = last == b' ';
            st.seen_non_ws = true;
            st.last_was_base_letter = last.is_ascii_alphabetic();
            st.mark_run = 0;
            st.prev_ccc = 0;
            st.in_indic_cons = false;
            st.cluster_start = st.i - 1;
            st.ascii_bulk_dirty = true;
        }
    }

    /// Tight, register-lean inner loop for general 2-level BMP table lookups.
    /// Returns `true` to exit the entire skim, `false` to retry the fast byte-range loops.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn skim_bmp_loop(
        &self,
        edition: Edition,
        bytes: &[u8],
        st: &mut SkimState,
        at_start: bool,
        base_dec: usize,
    ) -> bool {
        let certs = &self.certs;
        let check_mixed = certs.check_mixed_script;
        let rej_dd = certs.reject_double_space;
        let rej_sl = certs.reject_space_lf;
        let rej_lf = certs.reject_lf;
        let rej_outer = certs.reject_outer_ws;
        let check_marks = certs.check_excessive_marks;
        let allow_ascii_sp = certs.ascii_label || certs.ascii_prose;
        let allow_ascii_lf = certs.ascii_prose && !rej_lf;
        let bmp_start_i = st.i;
        let mut i = st.i;
        let mut scalars = st.scalars;
        let mut graphemes = st.graphemes;
        let mut lf_count = st.lf_count;
        let mut seen_non_ws = st.seen_non_ws;
        let mut prev_sp = st.prev_sp;
        let mut last_was_base_letter = st.last_was_base_letter;
        let mut mark_run = st.mark_run;
        let mut prev_ccc = st.prev_ccc;
        let mut in_indic_cons = st.in_indic_cons;
        let mut indic_saw_linker = st.indic_saw_linker;
        let mut has_virama = st.has_virama;
        let mut last_greek_dual = st.last_greek_dual;
        let mut cluster_start = st.cluster_start;
        let mut word = st.word;
        let mut exit_outer = true;

        macro_rules! save_and_return {
            ($ret:expr) => {{
                st.i = i;
                st.scalars = scalars;
                st.graphemes = graphemes;
                st.lf_count = lf_count;
                st.seen_non_ws = seen_non_ws;
                st.prev_sp = prev_sp;
                st.last_was_base_letter = last_was_base_letter;
                st.mark_run = mark_run;
                st.prev_ccc = prev_ccc;
                st.in_indic_cons = in_indic_cons;
                st.indic_saw_linker = indic_saw_linker;
                st.has_virama = has_virama;
                st.last_greek_dual = last_greek_dual;
                st.cluster_start = cluster_start;
                st.word = word;
                return $ret;
            }};
        }

        loop {
            if i > bmp_start_i {
                let Some(&nb0) = bytes.get(i) else {
                    break;
                };
                if nb0 < 0x80 && allow_ascii_sp {
                    if nb0 == b' ' {
                        if indic_saw_linker || last_greek_dual {
                            break;
                        }
                        if (at_start && i == 0 && rej_outer) || (rej_dd && prev_sp) {
                            break;
                        }
                        prev_sp = true;
                        word = None;
                        last_was_base_letter = false;
                        mark_run = 0;
                        prev_ccc = 0;
                        in_indic_cons = false;
                        scalars = scalars.saturating_add(1);
                        graphemes = graphemes.saturating_add(1);
                        i += 1;
                        continue;
                    }
                    if nb0 == b'\n' && allow_ascii_lf {
                        if indic_saw_linker || last_greek_dual {
                            break;
                        }
                        if (at_start && i == 0 && rej_outer) || (rej_sl && prev_sp) {
                            break;
                        }
                        prev_sp = false;
                        word = None;
                        last_was_base_letter = false;
                        mark_run = 0;
                        prev_ccc = 0;
                        in_indic_cons = false;
                        lf_count = lf_count.saturating_add(1);
                        scalars = scalars.saturating_add(1);
                        graphemes = graphemes.saturating_add(1);
                        i += 1;
                        continue;
                    }
                    if !indic_saw_linker
                        && !last_greek_dual
                        && let Some(head4) = bytes.get(i..i + 4)
                        && let Ok(head4_arr) = <[u8; 4]>::try_from(head4)
                        && (u32::from_ne_bytes(head4_arr) & 0x8080_8080) == 0
                    {
                        exit_outer = false;
                        break;
                    }
                } else if !indic_saw_linker
                    && !last_greek_dual
                    && ((certs.cyrillic_2b && (nb0 == 0xD0 || nb0 == 0xD1))
                        || (certs.arabic_2b && matches!(nb0, 0xD8..=0xDB))
                        || (certs.cjk_han_3b && matches!(nb0, 0xE3..=0xE9))
                        || (certs.hangul_3b && matches!(nb0, 0xEA..=0xED)))
                {
                    exit_outer = false;
                    break;
                }
            }
            let Some((ch, clen)) = decode_utf8_bmp(bytes, i) else {
                break;
            };
            let act = self.lookup_bmp(u32::from(ch));
            match act {
                SKIM_COLD => break,
                SKIM_SPACE => {
                    if indic_saw_linker
                        || last_greek_dual
                        || (at_start && i == 0 && rej_outer)
                        || (rej_dd && prev_sp)
                    {
                        break;
                    }
                    prev_sp = true;
                    word = None;
                    last_was_base_letter = false;
                    mark_run = 0;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    i += clen;
                }
                SKIM_LF => {
                    if indic_saw_linker
                        || last_greek_dual
                        || rej_lf
                        || (at_start && i == 0 && rej_outer)
                        || (rej_sl && prev_sp)
                    {
                        break;
                    }
                    prev_sp = false;
                    word = None;
                    last_was_base_letter = false;
                    mark_run = 0;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    lf_count = lf_count.saturating_add(1);
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    i += clen;
                }
                SKIM_TAB => {
                    if indic_saw_linker
                        || last_greek_dual
                        || (at_start && i == 0 && rej_outer)
                        || (rej_dd && prev_sp)
                    {
                        break;
                    }
                    prev_sp = true;
                    word = None;
                    last_was_base_letter = false;
                    mark_run = 0;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    i += clen;
                }
                SKIM_NONWORD => {
                    if indic_saw_linker || last_greek_dual {
                        break;
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    word = None;
                    last_was_base_letter = false;
                    mark_run = 0;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    cluster_start = i;
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    i += clen;
                }
                SKIM_JOIN_WORD => {
                    if indic_saw_linker || last_greek_dual {
                        break;
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    last_was_base_letter = false;
                    mark_run = 0;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    cluster_start = i;
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    i += clen;
                }
                SKIM_HANGUL_SYL => {
                    if indic_saw_linker || last_greek_dual {
                        break;
                    }
                    if check_mixed {
                        if let Some(w) = &mut word {
                            if w.sg != SG_HANG {
                                break;
                            }
                            w.last_end = base_dec + i + clen;
                        } else {
                            word = Some(BoringWord::simple(
                                base_dec + i,
                                base_dec + i + clen,
                                SG_HANG,
                            ));
                        }
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    last_was_base_letter = true;
                    mark_run = 0;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    cluster_start = i;
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    i += clen;
                }
                SKIM_GREEK_DUAL => {
                    if indic_saw_linker {
                        break;
                    }
                    if check_mixed {
                        let Some(w) = word.as_mut() else {
                            break;
                        };
                        if w.sg != SG_GREEK && w.sg != SG_LATIN {
                            break;
                        }
                        w.last_end = base_dec + i + clen;
                        last_greek_dual = true;
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    last_was_base_letter = true;
                    mark_run = 0;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    cluster_start = i;
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    i += clen;
                }
                SKIM_NEUTRAL_MARK => {
                    if !(last_was_base_letter || mark_run > 0)
                        || indic_saw_linker
                        || last_greek_dual
                        || (check_marks && mark_run >= 6)
                    {
                        break;
                    }
                    if check_mixed {
                        let Some(w) = word.as_mut() else {
                            break;
                        };
                        if !word_sg_compat(w.sg, SG_MYMR) {
                            break;
                        }
                        w.last_end = base_dec + i + clen;
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    prev_ccc = 0;
                    mark_run = mark_run.saturating_add(1);
                    in_indic_cons = false;
                    cluster_start = i;
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    i += clen;
                }
                32..=127 => {
                    let sg = act & 31;
                    let is_decomp = act >= SKIM_LETTER_DECOMP_BASE;
                    let is_cons = (SKIM_INDIC_CONS_BASE..SKIM_LETTER_DECOMP_BASE).contains(&act)
                        || (is_decomp && !edition.unicode().scalar_props(ch).is_grapheme_neutral());
                    if last_greek_dual && sg != SG_GREEK && sg != SG_LATIN {
                        break;
                    }
                    if check_mixed
                        && !step_boring_word(
                            &mut word,
                            sg,
                            base_dec + i,
                            base_dec + i + clen,
                            edition,
                            ch,
                        )
                    {
                        break;
                    }
                    last_greek_dual = false;
                    seen_non_ws = true;
                    prev_sp = false;
                    last_was_base_letter = true;
                    mark_run = if is_decomp { 3 } else { 0 };
                    prev_ccc = 0;
                    if is_cons && indic_saw_linker {
                        indic_saw_linker = false;
                        in_indic_cons = true;
                    } else {
                        indic_saw_linker = false;
                        in_indic_cons = is_cons;
                        cluster_start = i;
                        graphemes = graphemes.saturating_add(1);
                    }
                    scalars = scalars.saturating_add(1);
                    i += clen;
                }
                128..=159 => {
                    if !(last_was_base_letter || mark_run > 0)
                        || indic_saw_linker
                        || last_greek_dual
                        || (check_marks && mark_run >= 6)
                    {
                        break;
                    }
                    let msg = act & 31;
                    if check_mixed {
                        let Some(w) = word.as_mut() else {
                            break;
                        };
                        if !word_sg_compat(w.sg, msg) {
                            break;
                        }
                        w.last_end = base_dec + i + clen;
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    prev_ccc = 0;
                    mark_run = mark_run.saturating_add(1);
                    scalars = scalars.saturating_add(1);
                    i += clen;
                }
                160..=191 => {
                    if !(last_was_base_letter || mark_run > 0)
                        || indic_saw_linker
                        || last_greek_dual
                        || (check_marks && mark_run >= 6)
                    {
                        break;
                    }
                    let cur_ccc = edition.unicode().combining_class(ch);
                    if cur_ccc < prev_ccc {
                        break;
                    }
                    let msg = act & 31;
                    if check_mixed {
                        let Some(w) = word.as_mut() else {
                            break;
                        };
                        if !word_sg_compat(w.sg, msg) {
                            break;
                        }
                        w.last_end = base_dec + i + clen;
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    prev_ccc = cur_ccc;
                    mark_run = mark_run.saturating_add(1);
                    scalars = scalars.saturating_add(1);
                    i += clen;
                }
                192..=223 => {
                    if !(last_was_base_letter || mark_run > 0)
                        || indic_saw_linker
                        || last_greek_dual
                        || prev_ccc > 9
                        || (check_marks && mark_run >= 6)
                    {
                        break;
                    }
                    let msg = act & 31;
                    if check_mixed {
                        let Some(w) = word.as_mut() else {
                            break;
                        };
                        if !word_sg_compat(w.sg, msg) {
                            break;
                        }
                        w.last_end = base_dec + i + clen;
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    prev_ccc = 9;
                    mark_run = mark_run.saturating_add(1);
                    // Matches bounded-unicode's grapheme DFA transition, which sets `link = true`
                    // unconditionally on any `InCB=Linker` regardless of whether a consonant
                    // preceded it.
                    indic_saw_linker = true;
                    has_virama = true;
                    scalars = scalars.saturating_add(1);
                    i += clen;
                }
                224..=255 => {
                    if !last_was_base_letter || mark_run != 0 || indic_saw_linker || last_greek_dual
                    {
                        break;
                    }
                    // Because `mark_run == 0`, the immediately preceding scalar is the starter.
                    let Some((prev_ch, _)) = prev_utf8_char(bytes, i) else {
                        break;
                    };
                    let u = edition.unicode();
                    if u.scalar_props(prev_ch).can_compose_first() {
                        break;
                    }
                    let msg = act & 31;
                    if check_mixed {
                        let Some(w) = word.as_mut() else {
                            break;
                        };
                        if !word_sg_compat(w.sg, msg) {
                            break;
                        }
                        w.last_end = base_dec + i + clen;
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    prev_ccc = u.combining_class(ch);
                    mark_run = 1;
                    scalars = scalars.saturating_add(1);
                    i += clen;
                }
                _ => break,
            }
        }
        save_and_return!(exit_outer)
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn finalize_boring_run(
        &self,
        edition: Edition,
        bytes: &[u8],
        st: SkimState,
        at_eof: bool,
        base_dec: usize,
        prior_word: Option<BoringWord>,
    ) -> BoringRunResult {
        if st.i == 0 {
            return BoringRunResult::EMPTY;
        }
        let certs = &self.certs;
        let check_mixed = certs.check_mixed_script;
        let raw_end = st.i;
        let mut end = raw_end;
        let mut need_fixup = false;
        let mut scalars = st.scalars;
        let mut graphemes = st.graphemes;
        let mut lf_count = st.lf_count;
        let mut seen_non_ws = st.seen_non_ws;
        let mut word = st.word;

        if !at_eof {
            if (st.mark_run > 0 || st.indic_saw_linker || st.last_greek_dual)
                && end > st.cluster_start
            {
                end = st.cluster_start;
                need_fixup = true;
            }
            if end > 0
                && let Some((_, prev_start)) = prev_utf8_char(bytes, end)
            {
                end = prev_start;
                need_fixup = true;
            }
            while end > 0 {
                let Some(&last_b) = bytes.get(end - 1) else {
                    break;
                };
                if last_b == b' ' || last_b == b'\n' || last_b == b'\t' {
                    end -= 1;
                    need_fixup = true;
                    continue;
                }
                if certs.backup_emoji_ascii && matches!(last_b, b'0'..=b'9' | b'#' | b'*') {
                    end -= 1;
                    need_fixup = true;
                    continue;
                }
                if let Some((ch, start_pos)) = prev_utf8_char(bytes, end) {
                    let act = self.lookup_bmp(u32::from(ch));
                    if act >= SKIM_LETTER_DECOMP_BASE
                        || act == SKIM_GREEK_DUAL
                        || act == SKIM_NEUTRAL_MARK
                    {
                        end = start_pos;
                        need_fixup = true;
                        continue;
                    }
                    if st.has_virama
                        && (SKIM_INDIC_CONS_BASE..SKIM_LETTER_DECOMP_BASE).contains(&act)
                        && let Some((prev_ch, _)) = prev_utf8_char(bytes, start_pos)
                        && (SKIM_VIRAMA_BASE..SKIM_COMPOSE_MARK_BASE)
                            .contains(&self.lookup_bmp(u32::from(prev_ch)))
                    {
                        end = start_pos;
                        need_fixup = true;
                        continue;
                    }
                }
                break;
            }
        }

        if end == 0 {
            return BoringRunResult::EMPTY;
        }

        if need_fixup {
            if st.has_virama {
                let mut pos = end;
                let mut gb = edition.unicode().grapheme_boundaries();
                if let Some((prev_ch, _)) = prev_utf8_char(bytes, end) {
                    let _ = gb.starts_cluster(prev_ch);
                }
                while pos < raw_end {
                    let Some((ch, clen)) = decode_utf8_bmp(bytes, pos) else {
                        break;
                    };
                    scalars = scalars.saturating_sub(1);
                    if gb.starts_cluster(ch) {
                        graphemes = graphemes.saturating_sub(1);
                    }
                    if ch == '\n' {
                        lf_count = lf_count.saturating_sub(1);
                    }
                    pos += clen;
                }
            } else {
                let mut pos = end;
                while pos < raw_end {
                    let Some((ch, clen)) = decode_utf8_bmp(bytes, pos) else {
                        break;
                    };
                    let act = self.lookup_bmp(u32::from(ch));
                    scalars = scalars.saturating_sub(1);
                    if act < SKIM_SIMPLE_MARK_BASE {
                        graphemes = graphemes.saturating_sub(1);
                    }
                    if ch == '\n' {
                        lf_count = lf_count.saturating_sub(1);
                    }
                    pos += clen;
                }
            }
            if check_mixed {
                word = self.recompute_word_at_end(edition, bytes, base_dec, end, prior_word);
            }
        }

        if !at_eof {
            seen_non_ws = true;
        }

        let _ = st.used_fast_script;
        let tail = compute_tail_ctx(self, bytes, end);
        BoringRunResult {
            consumed: end,
            scalars,
            graphemes,
            lf_count,
            seen_non_ws,
            tail,
            word,
        }
    }

    /// Skim a boring prefix of valid UTF-8 `bytes` starting at decoded offset `base_dec`.
    ///
    /// When `at_eof` is `false`, exit backs up over trailing whitespace, trailing combining-mark
    /// or decomposing-letter clusters, trailing ASCII emoji bases (if `certs.backup_emoji_ascii`),
    /// and one boundary scalar before the cold scalar or chunk edge so downstream machines receive
    /// exact state on hand-off.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn skim_boring_run(
        &self,
        edition: Edition,
        bytes: &[u8],
        at_start: bool,
        base_dec: usize,
        prev_char: Option<char>,
        prior_word: Option<BoringWord>,
        at_eof: bool,
    ) -> BoringRunResult {
        if bytes.is_empty() {
            return BoringRunResult::EMPTY;
        }
        let certs = &self.certs;
        let check_mixed = certs.check_mixed_script;
        let rej_dd = certs.reject_double_space;
        let rej_sl = certs.reject_space_lf;
        let rej_lf = certs.reject_lf;
        let rej_outer = certs.reject_outer_ws;

        let mut st = SkimState {
            i: 0,
            scalars: 0,
            graphemes: 0,
            lf_count: 0,
            prev_sp: prev_char.is_some_and(|c| c == ' ' || c == '\t'),
            seen_non_ws: !at_start,
            last_was_base_letter: false,
            mark_run: 0,
            prev_ccc: 0,
            in_indic_cons: false,
            indic_saw_linker: false,
            has_virama: false,
            last_greek_dual: false,
            cluster_start: 0,
            word: if check_mixed { prior_word } else { None },
            ascii_bulk_dirty: false,
            used_fast_script: false,
        };

        // Shorthand references synced back into `st` around outlined helpers.
        let mut i = st.i;
        let mut scalars = st.scalars;
        let mut graphemes = st.graphemes;
        let mut lf_count = st.lf_count;
        let mut prev_sp = st.prev_sp;
        let mut seen_non_ws = st.seen_non_ws;
        let mut last_was_base_letter = st.last_was_base_letter;
        let mut mark_run = st.mark_run;
        let mut prev_ccc = st.prev_ccc;
        let mut in_indic_cons = st.in_indic_cons;
        let mut indic_saw_linker = st.indic_saw_linker;
        let mut last_greek_dual = st.last_greek_dual;
        let mut cluster_start = st.cluster_start;
        let mut word = st.word;
        let mut ascii_bulk_dirty = st.ascii_bulk_dirty;
        let mut used_fast_script = st.used_fast_script;

        'outer: while let Some(&b0) = bytes.get(i) {
            // 1. Fast ASCII byte-range inner loop when printable ASCII is certified.
            if b0 < 0x80 && (certs.ascii_label || certs.ascii_prose) {
                if indic_saw_linker || last_greek_dual {
                    break;
                }
                if check_mixed && word.is_some_and(|w| w.sg != SG_LATIN) {
                    break;
                }
                let allow_lf = certs.ascii_prose && !rej_lf;
                let allow_tab = certs.ascii_source;
                let start_i = i;
                // Guard against entering the 32-byte loop for single ASCII spaces between
                // non-ASCII words; probe chunk 0 alone before ramping to 256-byte blocks.
                if !allow_tab
                    && let Some(head4) = bytes.get(i..i + 4)
                    && let Ok(head4_arr) = <[u8; 4]>::try_from(head4)
                    && (u32::from_ne_bytes(head4_arr) & 0x8080_8080) == 0
                    && bytes.len() - i >= 32
                    && !(at_start && i == 0 && rej_outer && matches!(b0, b' ' | b'\n' | b'\t'))
                    && !(prev_sp && ((rej_dd && b0 == b' ') || (rej_sl && b0 == b'\n')))
                    && (b0.wrapping_sub(32) <= 94 || (allow_lf && b0 == b'\n'))
                {
                    st.i = i;
                    st.lf_count = lf_count;
                    st.prev_sp = prev_sp;
                    st.seen_non_ws = seen_non_ws;
                    st.last_was_base_letter = last_was_base_letter;
                    st.mark_run = mark_run;
                    st.prev_ccc = prev_ccc;
                    st.in_indic_cons = in_indic_cons;
                    st.cluster_start = cluster_start;
                    st.ascii_bulk_dirty = ascii_bulk_dirty;
                    Self::skim_ascii_chunk_loop(bytes, &mut st, rej_dd, rej_sl, allow_lf);
                    i = st.i;
                    lf_count = st.lf_count;
                    prev_sp = st.prev_sp;
                    seen_non_ws = st.seen_non_ws;
                    last_was_base_letter = st.last_was_base_letter;
                    mark_run = st.mark_run;
                    prev_ccc = st.prev_ccc;
                    in_indic_cons = st.in_indic_cons;
                    cluster_start = st.cluster_start;
                    ascii_bulk_dirty = st.ascii_bulk_dirty;
                }
                while let Some(&b) = bytes.get(i) {
                    if b >= 0x80 {
                        break;
                    }
                    if b == b' ' {
                        if (at_start && i == 0 && rej_outer) || (rej_dd && prev_sp) {
                            break;
                        }
                        prev_sp = true;
                        last_was_base_letter = false;
                        mark_run = 0;
                        prev_ccc = 0;
                        in_indic_cons = false;
                        word = None;
                        ascii_bulk_dirty = false;
                        i += 1;
                        continue;
                    }
                    if b == b'\n' {
                        if !allow_lf || (at_start && i == 0 && rej_outer) || (rej_sl && prev_sp) {
                            break;
                        }
                        prev_sp = false;
                        last_was_base_letter = false;
                        mark_run = 0;
                        prev_ccc = 0;
                        in_indic_cons = false;
                        word = None;
                        ascii_bulk_dirty = false;
                        lf_count = lf_count.saturating_add(1);
                        i += 1;
                        continue;
                    }
                    if b == b'\t' {
                        if !allow_tab || (at_start && i == 0 && rej_outer) || (rej_dd && prev_sp) {
                            break;
                        }
                        prev_sp = true;
                        last_was_base_letter = false;
                        mark_run = 0;
                        prev_ccc = 0;
                        in_indic_cons = false;
                        word = None;
                        ascii_bulk_dirty = false;
                        i += 1;
                        continue;
                    }
                    if b.wrapping_sub(33) > 93 {
                        break;
                    }
                    if check_mixed && !ascii_bulk_dirty {
                        let is_alpha = b.is_ascii_alphabetic();
                        if is_alpha {
                            if let Some(w) = &mut word {
                                if w.sg != SG_LATIN {
                                    break;
                                }
                                w.last_end = base_dec + i + 1;
                            } else {
                                word = Some(BoringWord::simple(
                                    base_dec + i,
                                    base_dec + i + 1,
                                    SG_LATIN,
                                ));
                            }
                            last_was_base_letter = true;
                        } else if !(b.is_ascii_digit() || b == b'_') {
                            word = None;
                            last_was_base_letter = false;
                        } else {
                            last_was_base_letter = false;
                        }
                    } else if check_mixed && !b.is_ascii_alphanumeric() && b != b'_' {
                        word = None;
                        ascii_bulk_dirty = false;
                        last_was_base_letter = false;
                    } else {
                        last_was_base_letter = b.is_ascii_alphabetic();
                    }
                    seen_non_ws = true;
                    prev_sp = false;
                    mark_run = 0;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    cluster_start = i;
                    i += 1;
                }
                let took = (i - start_i) as u64;
                if took > 0 {
                    scalars = scalars.saturating_add(took);
                    graphemes = graphemes.saturating_add(took);
                    if check_mixed && ascii_bulk_dirty {
                        word = self.recompute_word_at_end(edition, bytes, base_dec, i, prior_word);
                        ascii_bulk_dirty = false;
                    }
                    continue;
                }
                break;
            }

            // 2. Fast 2-byte Cyrillic inner loop.
            if certs.cyrillic_2b
                && !indic_saw_linker
                && !last_greek_dual
                && (b0 == 0xD0 || b0 == 0xD1)
                && (!check_mixed || word.is_none_or(|w| w.sg == SG_CYRILLIC))
            {
                let mut take_s = 0u64;
                while let Some(&x0) = bytes.get(i) {
                    if x0 == 0xD0 || x0 == 0xD1 {
                        let Some(&x1) = bytes.get(i + 1) else {
                            break;
                        };
                        let ok = (x0 == 0xD0 && ((0x90..=0xBF).contains(&x1) || x1 == 0x81))
                            || (x0 == 0xD1 && ((0x80..=0x8F).contains(&x1) || x1 == 0x91));
                        if !ok {
                            break;
                        }
                        if check_mixed {
                            if let Some(w) = &mut word {
                                w.last_end = base_dec + i + 2;
                            } else {
                                word = Some(BoringWord::simple(
                                    base_dec + i,
                                    base_dec + i + 2,
                                    SG_CYRILLIC,
                                ));
                            }
                        }
                        seen_non_ws = true;
                        prev_sp = false;
                        last_was_base_letter = true;
                        mark_run = 0;
                        cluster_start = i;
                        i += 2;
                        take_s += 1;
                        continue;
                    }
                    if x0 < 0x80 && certs.ascii_label {
                        if x0 == b' ' {
                            if (at_start && i == 0 && rej_outer) || (rej_dd && prev_sp) {
                                break;
                            }
                            prev_sp = true;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                        if x0 == b'\n' && certs.ascii_prose && !rej_lf {
                            if (at_start && i == 0 && rej_outer) || (rej_sl && prev_sp) {
                                break;
                            }
                            prev_sp = false;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            lf_count = lf_count.saturating_add(1);
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                        if matches!(
                            x0,
                            b'.' | b','
                                | b':'
                                | b';'
                                | b'!'
                                | b'?'
                                | b'('
                                | b')'
                                | b'-'
                                | b'"'
                                | b'\''
                        ) {
                            seen_non_ws = true;
                            prev_sp = false;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            cluster_start = i;
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                    }
                    break;
                }
                if take_s > 0 {
                    used_fast_script = true;
                    scalars = scalars.saturating_add(take_s);
                    graphemes = graphemes.saturating_add(take_s);
                    if let Some((last_ch, _)) = prev_utf8_char(bytes, i) {
                        let act = self.lookup_bmp(u32::from(last_ch));
                        if (SKIM_LETTER_DECOMP_BASE..SKIM_SIMPLE_MARK_BASE).contains(&act) {
                            mark_run = 3;
                        }
                    }
                    continue;
                }
            }

            // 3. Fast 2-byte Arabic/Persian inner loop.
            if certs.arabic_2b
                && !indic_saw_linker
                && !last_greek_dual
                && matches!(b0, 0xD8..=0xDB)
                && (!check_mixed
                    || word.is_none_or(|w| matches!(w.sg, SG_ARAB_JOIN | SG_ARAB_OTHER)))
            {
                let mut take_s = 0u64;
                while let Some(&x0) = bytes.get(i) {
                    if matches!(x0, 0xD8..=0xDB) {
                        let Some(&x1) = bytes.get(i + 1) else {
                            break;
                        };
                        let ok = (x0 == 0xD8 && (0xA1..=0xBA).contains(&x1))
                            || (x0 == 0xD9 && ((0x81..=0x8A).contains(&x1) || x1 == 0xBE))
                            || (x0 == 0xDA && matches!(x1, 0x86 | 0x98 | 0xA9 | 0xAF))
                            || (x0 == 0xDB && x1 == 0x8C);
                        if !ok {
                            break;
                        }
                        if check_mixed {
                            if let Some(w) = &mut word {
                                w.last_end = base_dec + i + 2;
                            } else {
                                word = Some(BoringWord::simple(
                                    base_dec + i,
                                    base_dec + i + 2,
                                    SG_ARAB_JOIN,
                                ));
                            }
                        }
                        seen_non_ws = true;
                        prev_sp = false;
                        last_was_base_letter = true;
                        mark_run = 0;
                        cluster_start = i;
                        i += 2;
                        take_s += 1;
                        continue;
                    }
                    if x0 < 0x80 && certs.ascii_label {
                        if x0 == b' ' {
                            if (at_start && i == 0 && rej_outer) || (rej_dd && prev_sp) {
                                break;
                            }
                            prev_sp = true;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                        if x0 == b'\n' && certs.ascii_prose && !rej_lf {
                            if (at_start && i == 0 && rej_outer) || (rej_sl && prev_sp) {
                                break;
                            }
                            prev_sp = false;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            lf_count = lf_count.saturating_add(1);
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                        if matches!(
                            x0,
                            b'.' | b','
                                | b':'
                                | b';'
                                | b'!'
                                | b'?'
                                | b'('
                                | b')'
                                | b'-'
                                | b'"'
                                | b'\''
                        ) {
                            seen_non_ws = true;
                            prev_sp = false;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            cluster_start = i;
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                    }
                    break;
                }
                if take_s > 0 {
                    used_fast_script = true;
                    scalars = scalars.saturating_add(take_s);
                    graphemes = graphemes.saturating_add(take_s);
                    if let Some((last_ch, _)) = prev_utf8_char(bytes, i) {
                        let act = self.lookup_bmp(u32::from(last_ch));
                        if (SKIM_LETTER_DECOMP_BASE..SKIM_SIMPLE_MARK_BASE).contains(&act) {
                            mark_run = 3;
                        }
                    }
                    continue;
                }
            }

            // 4. Fast 3-byte CJK Han/Kana inner loop.
            if certs.cjk_han_3b
                && !indic_saw_linker
                && !last_greek_dual
                && matches!(b0, 0xE3..=0xE9)
                && (!check_mixed || word.is_none_or(|w| matches!(w.sg, SG_HAN | SG_KANA)))
            {
                let allow_kana = certs.cjk_kana_3b;
                let mut take_s = 0u64;
                while let Some(&x0) = bytes.get(i) {
                    if matches!(x0, 0xE4..=0xE9) {
                        let (Some(&x1), Some(&x2)) = (bytes.get(i + 1), bytes.get(i + 2)) else {
                            break;
                        };
                        let ok = ((0xE5..=0xE9).contains(&x0) && (0x80..=0xBF).contains(&x1))
                            || (x0 == 0xE4 && (0xB8..=0xBF).contains(&x1));
                        if !ok || (x2 & 0xC0) != 0x80 {
                            break;
                        }
                        if check_mixed {
                            word = Some(match word {
                                Some(w) => BoringWord::cjk(
                                    w.start,
                                    base_dec + i + 3,
                                    SG_HAN,
                                    w.cjk_ps & 4,
                                    w.cjk_groups_jpn_only,
                                    4,
                                ),
                                None => BoringWord::cjk(
                                    base_dec + i,
                                    base_dec + i + 3,
                                    SG_HAN,
                                    4,
                                    false,
                                    4,
                                ),
                            });
                        }
                        seen_non_ws = true;
                        prev_sp = false;
                        last_was_base_letter = true;
                        mark_run = 0;
                        cluster_start = i;
                        i += 3;
                        take_s += 1;
                        continue;
                    }
                    if allow_kana && x0 == 0xE3 {
                        let (Some(&x1), Some(&x2)) = (bytes.get(i + 1), bytes.get(i + 2)) else {
                            break;
                        };
                        let is_hira = (x1 == 0x81 && (0x81..=0xBF).contains(&x2))
                            || (x1 == 0x82 && (0x80..=0x96).contains(&x2));
                        let is_kata = !is_hira
                            && ((x1 == 0x82 && (0xA1..=0xBF).contains(&x2))
                                || (x1 == 0x83 && (0x80..=0xBA).contains(&x2)));
                        if !is_hira && !is_kata {
                            break;
                        }
                        let bit = if is_hira { 1u8 } else { 2u8 };
                        if check_mixed {
                            word = Some(match word {
                                Some(w) => BoringWord::cjk(
                                    w.start,
                                    base_dec + i + 3,
                                    SG_KANA,
                                    w.cjk_ps & bit,
                                    true,
                                    bit,
                                ),
                                None => BoringWord::cjk(
                                    base_dec + i,
                                    base_dec + i + 3,
                                    SG_KANA,
                                    bit,
                                    true,
                                    bit,
                                ),
                            });
                        }
                        seen_non_ws = true;
                        prev_sp = false;
                        last_was_base_letter = true;
                        mark_run = 0;
                        cluster_start = i;
                        i += 3;
                        take_s += 1;
                        continue;
                    }
                    if x0 < 0x80 && certs.ascii_label {
                        if x0 == b' ' {
                            if (at_start && i == 0 && rej_outer) || (rej_dd && prev_sp) {
                                break;
                            }
                            prev_sp = true;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                        if x0 == b'\n' && certs.ascii_prose && !rej_lf {
                            if (at_start && i == 0 && rej_outer) || (rej_sl && prev_sp) {
                                break;
                            }
                            prev_sp = false;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            lf_count = lf_count.saturating_add(1);
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                    }
                    break;
                }
                if take_s > 0 {
                    used_fast_script = true;
                    scalars = scalars.saturating_add(take_s);
                    graphemes = graphemes.saturating_add(take_s);
                    continue;
                }
            }

            // 5. Fast 3-byte Hangul syllable inner loop (U+AC00..=U+D7A3).
            if certs.hangul_3b
                && !indic_saw_linker
                && !last_greek_dual
                && matches!(b0, 0xEA..=0xED)
                && (!check_mixed || word.is_none_or(|w| w.sg == SG_HANG))
            {
                let mut take_s = 0u64;
                while let Some(&x0) = bytes.get(i) {
                    if matches!(x0, 0xEA..=0xED) {
                        let (Some(&x1), Some(&x2)) = (bytes.get(i + 1), bytes.get(i + 2)) else {
                            break;
                        };
                        if (x1 & 0xC0) != 0x80 || (x2 & 0xC0) != 0x80 {
                            break;
                        }
                        let ok = (x0 == 0xEA && x1 >= 0xB0)
                            || x0 == 0xEB
                            || x0 == 0xEC
                            || (x0 == 0xED && (x1 < 0x9E || (x1 == 0x9E && x2 <= 0xA3)));
                        if !ok {
                            break;
                        }
                        if check_mixed {
                            if let Some(w) = &mut word {
                                w.last_end = base_dec + i + 3;
                            } else {
                                word = Some(BoringWord::simple(
                                    base_dec + i,
                                    base_dec + i + 3,
                                    SG_HANG,
                                ));
                            }
                        }
                        seen_non_ws = true;
                        prev_sp = false;
                        last_was_base_letter = true;
                        mark_run = 0;
                        cluster_start = i;
                        i += 3;
                        take_s += 1;
                        continue;
                    }
                    if x0 < 0x80 && certs.ascii_label {
                        if x0 == b' ' {
                            if (at_start && i == 0 && rej_outer) || (rej_dd && prev_sp) {
                                break;
                            }
                            prev_sp = true;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                        if x0 == b'\n' && certs.ascii_prose && !rej_lf {
                            if (at_start && i == 0 && rej_outer) || (rej_sl && prev_sp) {
                                break;
                            }
                            prev_sp = false;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            lf_count = lf_count.saturating_add(1);
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                    }
                    break;
                }
                if take_s > 0 {
                    used_fast_script = true;
                    scalars = scalars.saturating_add(take_s);
                    graphemes = graphemes.saturating_add(take_s);
                    continue;
                }
            }

            // 6. Outlined tight inner loop for general 2-level BMP table lookups.
            st.i = i;
            st.scalars = scalars;
            st.graphemes = graphemes;
            st.lf_count = lf_count;
            st.seen_non_ws = seen_non_ws;
            st.prev_sp = prev_sp;
            st.last_was_base_letter = last_was_base_letter;
            st.mark_run = mark_run;
            st.prev_ccc = prev_ccc;
            st.in_indic_cons = in_indic_cons;
            st.indic_saw_linker = indic_saw_linker;
            st.last_greek_dual = last_greek_dual;
            st.cluster_start = cluster_start;
            st.word = word;
            st.ascii_bulk_dirty = ascii_bulk_dirty;
            st.used_fast_script = used_fast_script;
            let exit_outer = self.skim_bmp_loop(edition, bytes, &mut st, at_start, base_dec);
            i = st.i;
            scalars = st.scalars;
            graphemes = st.graphemes;
            lf_count = st.lf_count;
            seen_non_ws = st.seen_non_ws;
            prev_sp = st.prev_sp;
            last_was_base_letter = st.last_was_base_letter;
            mark_run = st.mark_run;
            prev_ccc = st.prev_ccc;
            in_indic_cons = st.in_indic_cons;
            indic_saw_linker = st.indic_saw_linker;
            last_greek_dual = st.last_greek_dual;
            cluster_start = st.cluster_start;
            word = st.word;
            ascii_bulk_dirty = st.ascii_bulk_dirty;
            used_fast_script = st.used_fast_script;
            if exit_outer {
                break 'outer;
            }
        }

        st.i = i;
        st.scalars = scalars;
        st.graphemes = graphemes;
        st.lf_count = lf_count;
        st.seen_non_ws = seen_non_ws;
        st.prev_sp = prev_sp;
        st.last_was_base_letter = last_was_base_letter;
        st.mark_run = mark_run;
        st.prev_ccc = prev_ccc;
        st.in_indic_cons = in_indic_cons;
        st.indic_saw_linker = indic_saw_linker;
        st.last_greek_dual = last_greek_dual;
        st.cluster_start = cluster_start;
        st.word = word;
        st.ascii_bulk_dirty = ascii_bulk_dirty;
        st.used_fast_script = used_fast_script;
        self.finalize_boring_run(edition, bytes, st, at_eof, base_dec, prior_word)
    }

    /// Reconstruct the exact `BoringWord` ending at `end` in `bytes[..end]` after exit backup.
    fn recompute_word_at_end(
        &self,
        edition: Edition,
        bytes: &[u8],
        base_dec: usize,
        end: usize,
        prior_word: Option<BoringWord>,
    ) -> Option<BoringWord> {
        let mut pos = end;
        let mut word_start = end;
        let mut last_letter_end: Option<usize> = None;
        while pos > 0 {
            let (ch, start_pos) = prev_utf8_char(bytes, pos)?;
            let act = self.lookup_bmp(u32::from(ch));
            match act {
                SKIM_NEUTRAL_MARK | SKIM_HANGUL_SYL | 32..=255 => {
                    word_start = start_pos;
                    if act != SKIM_NEUTRAL_MARK
                        && act < SKIM_SIMPLE_MARK_BASE
                        && last_letter_end.is_none()
                    {
                        last_letter_end = Some(pos);
                    }
                    pos = start_pos;
                }
                SKIM_JOIN_WORD => {
                    word_start = start_pos;
                    pos = start_pos;
                }
                SKIM_GREEK_DUAL => {
                    // Caller never leaves a trailing Greek dual; treat it as transparent inside word.
                    word_start = start_pos;
                    pos = start_pos;
                }
                _ => break,
            }
        }
        if pos == 0 && prior_word.is_some() {
            let mut w = prior_word;
            let mut fwd = 0usize;
            while fwd < end {
                let (ch, clen) = decode_utf8_bmp(bytes, fwd)?;
                let act = self.lookup_bmp(u32::from(ch));
                if act == SKIM_HANGUL_SYL {
                    if let Some(bw) = &mut w {
                        bw.last_end = base_dec + fwd + clen;
                    }
                } else if (32..=127).contains(&act) {
                    let sg = act & 31;
                    let _ = step_boring_word(
                        &mut w,
                        sg,
                        base_dec + fwd,
                        base_dec + fwd + clen,
                        edition,
                        ch,
                    );
                } else if (act >= SKIM_SIMPLE_MARK_BASE
                    || act == SKIM_GREEK_DUAL
                    || act == SKIM_NEUTRAL_MARK)
                    && let Some(bw) = &mut w
                {
                    bw.last_end = base_dec + fwd + clen;
                }
                fwd += clen;
            }
            return w;
        }
        let _ = last_letter_end?;
        let mut w: Option<BoringWord> = None;
        let mut fwd = word_start;
        while fwd < end {
            let (ch, clen) = decode_utf8_bmp(bytes, fwd)?;
            let act = self.lookup_bmp(u32::from(ch));
            if act == SKIM_HANGUL_SYL {
                w = Some(match w {
                    Some(mut bw) => {
                        bw.last_end = base_dec + fwd + clen;
                        bw
                    }
                    None => BoringWord::simple(base_dec + fwd, base_dec + fwd + clen, SG_HANG),
                });
            } else if (32..=127).contains(&act) {
                let sg = act & 31;
                let _ = step_boring_word(
                    &mut w,
                    sg,
                    base_dec + fwd,
                    base_dec + fwd + clen,
                    edition,
                    ch,
                );
            } else if (act >= SKIM_SIMPLE_MARK_BASE || act == SKIM_GREEK_DUAL)
                && let Some(bw) = &mut w
            {
                bw.last_end = base_dec + fwd + clen;
            }
            fwd += clen;
        }
        w
    }

    /// Stack-only whole-text clean pass check. Returns `Some(counts)` iff the entire decoded text
    /// passes with zero repairs, zero refusals, and satisfies all configured length limits and
    /// `output_limit`.
    pub(crate) fn skim_whole_clean(
        &self,
        plan: &crate::profile::CompiledPlan,
        decoded: &str,
        output_limit: u64,
    ) -> Result<Option<WholeCleanCounts>, crate::Exhaustion> {
        let total_bytes = u64::try_from(decoded.len()).unwrap_or(u64::MAX);
        if plan
            .max_limits
            .get(crate::Unit::Bytes as usize)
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
            crate::accounting::require_output_bytes(0, output_limit)?;
            return Ok(Some(WholeCleanCounts {
                bytes: 0,
                scalars: 0,
                utf16_units: 0,
                graphemes: 0,
            }));
        }

        let bytes = decoded.as_bytes();
        let certs = &self.certs;
        // The source scan passes CR before LF, where CR is cold in the table, so it runs only
        // where `cr@1` is off.
        let (scalars, utf16_units, graphemes) = if certs.ascii_source
            && !certs.check_cr
            && !certs.reject_outer_ws
            && !certs.reject_double_space
            && !certs.reject_space_lf
            && !certs.reject_lf
            && !certs.reject_blank
        {
            // Fast source@1 scan allowing printable ASCII, LF, TAB, and CRLF pairs
            // using 32-byte blocked loops (256 B = 8 x 32 B) for auto-vectorization.
            let mut i = 0usize;
            let mut crlf_count = 0usize;
            if let Some(&b0) = bytes.first()
                && b0 < 0x80
                && (b0.wrapping_sub(32) <= 94 || b0 == b'\n' || b0 == b'\t' || b0 == b'\r')
            {
                let tail_slice = bytes.get(1..).unwrap_or(&[]);
                let (c_chunks, _) = tail_slice.as_chunks::<32>();
                let mut clean_chunks = 0usize;
                let mut block_start = 0usize;
                while block_start < c_chunks.len() {
                    let block_end = (block_start + 8).min(c_chunks.len());
                    let mut bad_acc = [0u8; 32];
                    let mut cr_acc = [0u8; 32];
                    let Some(block) = c_chunks.get(block_start..block_end) else {
                        break;
                    };
                    for (ci, chunk) in block.iter().enumerate() {
                        let p_start = (block_start + ci) * 32;
                        let Some(p_arr) = bytes.get(p_start..p_start + 32) else {
                            break;
                        };
                        for (((dst, cr_dst), &p), &x) in bad_acc
                            .iter_mut()
                            .zip(cr_acc.iter_mut())
                            .zip(p_arr.iter())
                            .zip(chunk.iter())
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
                    let mut block_bad = 0u8;
                    for &v in &bad_acc {
                        block_bad |= v;
                    }
                    if block_bad == 0 {
                        for &cr in &cr_acc {
                            crlf_count = crlf_count.wrapping_add(usize::from(cr));
                        }
                        clean_chunks = block_end;
                        block_start = block_end;
                    } else {
                        break;
                    }
                }
                i = 1 + clean_chunks * 32;
            }
            let mut prev_cr = i > 0 && bytes.get(i - 1) == Some(&b'\r');
            while let Some(&b) = bytes.get(i) {
                if b >= 0x80 {
                    break;
                }
                if prev_cr {
                    if b != b'\n' {
                        return Ok(None);
                    }
                    prev_cr = false;
                    crlf_count += 1;
                    i += 1;
                    continue;
                }
                if b == b'\r' {
                    prev_cr = true;
                    i += 1;
                    continue;
                }
                if b.wrapping_sub(32) > 94 && b != b'\n' && b != b'\t' {
                    return Ok(None);
                }
                i += 1;
            }
            if prev_cr {
                return Ok(None);
            }
            if i == bytes.len() {
                (
                    bytes.len(),
                    bytes.len(),
                    bytes.len().saturating_sub(crlf_count),
                )
            } else {
                let tail = bytes.get(i..).unwrap_or(&[]);
                let prev_ch = prev_utf8_char(bytes, i).map(|(c, _)| c);
                let prior_word = if certs.check_mixed_script && i > 0 {
                    self.recompute_word_at_end(plan.edition, bytes, 0, i, None)
                } else {
                    None
                };
                let res =
                    self.skim_boring_run(plan.edition, tail, i == 0, i, prev_ch, prior_word, true);
                if res.consumed != tail.len() {
                    return Ok(None);
                }
                let s = i.saturating_add(usize::try_from(res.scalars).unwrap_or(usize::MAX));
                let g = i
                    .saturating_sub(crlf_count)
                    .saturating_add(usize::try_from(res.graphemes).unwrap_or(usize::MAX));
                (s, s, g)
            }
        } else {
            if (certs.reject_outer_ws || certs.reject_space_lf)
                && matches!(bytes.last(), Some(b' ' | b'\t'))
            {
                return Ok(None);
            }
            if certs.reject_outer_ws
                && (bytes.last() == Some(&b'\n')
                    || matches!(bytes.first(), Some(b' ' | b'\t' | b'\n')))
            {
                return Ok(None);
            }
            let res = self.skim_boring_run(plan.edition, bytes, true, 0, None, None, true);
            if res.consumed != bytes.len() || (certs.reject_blank && !res.seen_non_ws) {
                return Ok(None);
            }
            let s = usize::try_from(res.scalars).unwrap_or(usize::MAX);
            let g = usize::try_from(res.graphemes).unwrap_or(usize::MAX);
            (s, s, g)
        };

        let vals = [
            total_bytes,
            u64::try_from(scalars).unwrap_or(u64::MAX),
            u64::try_from(utf16_units).unwrap_or(u64::MAX),
            u64::try_from(graphemes).unwrap_or(u64::MAX),
        ];
        for (idx, &val) in vals.iter().enumerate() {
            if plan
                .max_limits
                .get(idx)
                .copied()
                .flatten()
                .is_some_and(|max| val > max)
            {
                return Ok(None);
            }
            if plan
                .min_limits
                .get(idx)
                .copied()
                .flatten()
                .is_some_and(|min| val < min)
            {
                return Ok(None);
            }
        }
        crate::accounting::require_output_bytes(total_bytes, output_limit)?;
        Ok(Some(WholeCleanCounts {
            bytes: decoded.len(),
            scalars,
            utf16_units,
            graphemes,
        }))
    }
}

#[inline(always)]
fn decode_utf8_bmp(bytes: &[u8], pos: usize) -> Option<(char, usize)> {
    let &b0 = bytes.get(pos)?;
    if b0 < 0x80 {
        return Some((char::from(b0), 1));
    }
    if b0 < 0xE0 {
        let &b1 = bytes.get(pos + 1)?;
        let cp = (u32::from(b0 & 0x1F) << 6) | u32::from(b1 & 0x3F);
        return char::from_u32(cp).map(|c| (c, 2));
    }
    if b0 < 0xF0 {
        let (&b1, &b2) = (bytes.get(pos + 1)?, bytes.get(pos + 2)?);
        let cp = (u32::from(b0 & 0x0F) << 12) | (u32::from(b1 & 0x3F) << 6) | u32::from(b2 & 0x3F);
        return char::from_u32(cp).map(|c| (c, 3));
    }
    None
}

#[inline]
fn prev_utf8_char(bytes: &[u8], end: usize) -> Option<(char, usize)> {
    if end == 0 {
        return None;
    }
    let mut s = end - 1;
    while s > 0 && (bytes.get(s).copied().unwrap_or(0) & 0xC0) == 0x80 {
        s -= 1;
    }
    let (ch, _) = decode_utf8_bmp(bytes, s)?;
    Some((ch, s))
}

#[inline]
fn word_sg_compat(word_sg: u8, next_sg: u8) -> bool {
    if usize::from(word_sg) >= SG_COUNT || usize::from(next_sg) >= SG_COUNT {
        return false;
    }
    SCRIPT_COMPAT
        .get(usize::from(word_sg))
        .is_some_and(|&mask| (mask & (1u32 << next_sg)) != 0)
}

#[inline]
fn classify_kana_bits(edition: Edition, ch: char) -> u8 {
    let cp = u32::from(ch);
    if (0x3041..=0x3096).contains(&cp) {
        return 1;
    }
    if (0x30A1..=0x30FA).contains(&cp) {
        return 2;
    }
    let u = edition.unicode();
    let Some(scripts) = u.letter_scripts(ch) else {
        return 0;
    };
    let mut bits = 0u8;
    if let Some(h) = u.script_from_name("Hira")
        && scripts.intersects(ScriptSet::singleton(h))
    {
        bits |= 1;
    }
    if let Some(k) = u.script_from_name("Kana")
        && scripts.intersects(ScriptSet::singleton(k))
    {
        bits |= 2;
    }
    bits
}

#[inline]
fn step_boring_word(
    word: &mut Option<BoringWord>,
    sg: u8,
    start: usize,
    end: usize,
    edition: Edition,
    ch: char,
) -> bool {
    if let Some(w) = word.as_mut() {
        if !word_sg_compat(w.sg, sg) {
            return false;
        }
        if matches!(sg, SG_HAN | SG_KANA) {
            if sg == SG_HAN {
                w.sg = SG_HAN;
                w.last_end = end;
                w.cjk_ps &= 4;
                w.cjk_last = 4;
            } else {
                let bits = classify_kana_bits(edition, ch);
                if bits == 0 {
                    return false;
                }
                w.sg = SG_KANA;
                w.last_end = end;
                w.cjk_ps &= bits;
                w.cjk_groups_jpn_only = true;
                w.cjk_last = bits;
            }
        } else {
            w.last_end = end;
        }
        true
    } else {
        *word = if sg == SG_HAN {
            Some(BoringWord::cjk(start, end, SG_HAN, 4, false, 4))
        } else if sg == SG_KANA {
            let bits = classify_kana_bits(edition, ch);
            if bits == 0 {
                return false;
            }
            Some(BoringWord::cjk(start, end, SG_KANA, bits, true, bits))
        } else {
            Some(BoringWord::simple(start, end, sg))
        };
        true
    }
}

/// Compute exact [`BoringTailCtx`] for the non-empty slice `bytes[..end]`.
fn compute_tail_ctx(skim: &CompiledSkim, bytes: &[u8], end: usize) -> Option<BoringTailCtx> {
    let (last_char, mut pos) = prev_utf8_char(bytes, end)?;
    let mut last3 = [None, None, Some(last_char)];
    let mut prev_before_non_mark: Option<char> = None;
    let mut count = 1usize;
    while pos > 0 && (count < 3 || prev_before_non_mark.is_none()) {
        let Some((ch, start_pos)) = prev_utf8_char(bytes, pos) else {
            break;
        };
        if count == 1 {
            last3[1] = Some(ch);
        } else if count == 2 {
            last3[0] = Some(ch);
        }
        count += 1;
        if prev_before_non_mark.is_none() {
            let act = skim.lookup_bmp(u32::from(ch));
            if act < SKIM_SIMPLE_MARK_BASE && act != SKIM_NEUTRAL_MARK {
                prev_before_non_mark = Some(ch);
            }
        }
        pos = start_pos;
    }
    Some(BoringTailCtx {
        last3,
        prev_before_non_mark,
        last_char,
    })
}

#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "ivd-data",
    feature = "pack-arabic-script",
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
))]
mod tests {
    #![allow(clippy::panic, clippy::unwrap_used)]

    use super::*;
    use crate::{Admission, Input, Options, Policy, PolicyBuilder};

    fn assert_skim_matches_runtime(policy: &Policy) {
        let compiled = CompiledSkim::compile(
            policy.edition(),
            policy.repertoire(),
            &policy.rules_table(),
            false,
        );
        let static_skim =
            CompiledSkim::for_policy(policy.edition(), policy.repertoire(), &policy.rules_table());
        for cp in 0u32..0x10000 {
            assert_eq!(
                static_skim.lookup_bmp(cp),
                compiled.lookup_bmp(cp),
                "policy {} mismatch at U+{cp:04X}",
                policy.as_str()
            );
        }
        assert_eq!(
            static_skim.certs,
            compiled.certs,
            "certs mismatch for {}",
            policy.as_str()
        );
    }

    #[test]
    fn static_preset_and_review_tables_equal_runtime_compile() {
        let ed = Edition::U18_0_2026;
        for name in ["prose@1", "label@1", "source@1"] {
            let p = Policy::parse_or_expand(name, ed).unwrap();
            assert_skim_matches_runtime(&p);
        }
        let mut rules = [Action::Permit; crate::policy::RULE_COUNT];
        for r in crate::inspection::review::RULES {
            if let Some(s) = rules.get_mut(r.index()) {
                *s = Action::Reject;
            }
        }
        let runtime_rev = CompiledSkim::compile(ed, &Repertoire::unrestricted(), &rules, true);
        let static_rev = CompiledSkim::for_review(ed);
        for cp in 0u32..0x10000 {
            assert_eq!(
                static_rev.lookup_bmp(cp),
                runtime_rev.lookup_bmp(cp),
                "review mismatch at U+{cp:04X}"
            );
        }
        assert_eq!(static_rev.certs, runtime_rev.certs, "review certs mismatch");
    }

    #[test]
    fn bmp_soundness_across_presets_and_custom_policies() {
        let ed = Edition::U18_0_2026;
        let opts = Options::for_max_input(64);
        let mut policies: Vec<Policy> = [
            "prose@1",
            "label@1",
            "source@1",
            "prose@1:latin-text@1",
            "prose@1:cyrillic-text@1",
            "prose@1:arabic-script@1",
            "prose@1:east-asian-text@1",
        ]
        .iter()
        .map(|s| Policy::parse_or_expand(s, ed).unwrap())
        .collect();
        policies.push(
            PolicyBuilder::new(ed)
                .preset(PresetId::PROSE_V1)
                .refuse_hidden_deletions()
                .build()
                .unwrap(),
        );
        policies.push(
            PolicyBuilder::new(ed)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::EMOJI_V1, Action::Reject)
                .action(RuleId::WIDTH_FORMS_V1, Action::Reject)
                .build()
                .unwrap(),
        );
        policies.push(
            PolicyBuilder::new(ed)
                .repertoire_scalar_range('a', 'z')
                .action(RuleId::NON_NFC_V1, Action::Repair)
                .build()
                .unwrap(),
        );

        let mut buf = [0u8; 8];
        for policy in &policies {
            let skim = CompiledSkim::for_policy(
                policy.edition(),
                policy.repertoire(),
                &policy.rules_table(),
            );
            for cp in 0u32..0x10000 {
                let act = skim.lookup_bmp(cp);
                if act == SKIM_COLD {
                    continue;
                }
                let ch = char::from_u32(cp).unwrap();
                if matches!(act, SKIM_SPACE | SKIM_LF | SKIM_TAB) {
                    continue;
                }
                if act == SKIM_NEUTRAL_MARK {
                    let s = format!("\u{1000}{ch}");
                    match policy.admit(Input::str(&s), &opts).unwrap() {
                        Admission::Pass(acc) => {
                            assert!(
                                acc.repairs().is_empty(),
                                "{} repaired neutral mark U+{cp:04X}",
                                policy.as_str()
                            );
                            assert_eq!(
                                acc.counts().graphemes,
                                2,
                                "{} neutral mark U+{cp:04X} merged cluster",
                                policy.as_str()
                            );
                        }
                        Admission::Refuse(r) => panic!(
                            "{} refused neutral mark U+{cp:04X}: {:?}",
                            policy.as_str(),
                            r.violations()
                        ),
                    }
                    continue;
                }
                if act >= SKIM_SIMPLE_MARK_BASE {
                    let base = match act & 31 {
                        SG_BENG => '\u{0995}',
                        SG_TAML => '\u{0B95}',
                        SG_MLYM => '\u{0D15}',
                        SG_KNDA => '\u{0C95}',
                        SG_TELU => '\u{0C15}',
                        SG_SINH => '\u{0D9A}',
                        SG_GUJR => '\u{0A95}',
                        SG_GURU => '\u{0A15}',
                        SG_ORYA => '\u{0B15}',
                        SG_THAI => '\u{0E01}',
                        SG_LAOO => '\u{0E81}',
                        SG_KHMR => '\u{1780}',
                        SG_MYMR => '\u{1000}',
                        SG_TIBT => '\u{0F40}',
                        SG_HEBR => '\u{05D0}',
                        SG_ARAB_JOIN | SG_ARAB_OTHER => '\u{0628}',
                        SG_CYRILLIC => '\u{0430}',
                        SG_GREEK => '\u{03B3}',
                        SG_HAN => '\u{4E00}',
                        SG_HANG => '\u{AC00}',
                        _ => '\u{0915}',
                    };
                    let s = format!("{base}{ch}");
                    match policy.admit(Input::str(&s), &opts).unwrap() {
                        Admission::Pass(acc) => {
                            assert!(
                                acc.repairs().is_empty(),
                                "{} repaired mark U+{cp:04X} (act={act})",
                                policy.as_str()
                            );
                            assert_eq!(
                                acc.counts().graphemes,
                                1,
                                "{} mark U+{cp:04X} (act={act}) broke cluster",
                                policy.as_str()
                            );
                        }
                        Admission::Refuse(r) => panic!(
                            "{} refused mark U+{cp:04X} (act={act}): {:?}",
                            policy.as_str(),
                            r.violations()
                        ),
                    }
                    continue;
                }
                let s = ch.encode_utf8(&mut buf);
                match policy.admit(Input::str(s), &opts).unwrap() {
                    Admission::Pass(acc) => {
                        assert!(
                            acc.repairs().is_empty(),
                            "{} repaired U+{cp:04X} (act={act})",
                            policy.as_str()
                        );
                        assert_eq!(
                            acc.counts().graphemes,
                            1,
                            "{} U+{cp:04X} (act={act}) graphemes != 1",
                            policy.as_str()
                        );
                    }
                    Admission::Refuse(r) => panic!(
                        "{} refused U+{cp:04X} (act={act}): {:?}",
                        policy.as_str(),
                        r.violations()
                    ),
                }
            }
        }
    }
}
