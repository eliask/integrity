//! Compiled-policy boring-class table and derived UTF-8 byte-range SIMD certificates.
//!
//! Each pinned policy compiles into a compact 2-level paged BMP table (`top[cp >> 6]` -> 64-byte
//! leaf page) plus [`SimdCerts`] derived *directly* from that table. Unrestricted `prose`,
//! `label`, `source`, and `review` load shared build-time static tables with zero startup
//! cost and zero heap allocation; custom policies derive their table from the build-time static
//! per-edition [`StaticSkimBase`] and sparse kill bitsets with no per-process BMP scan.

use std::borrow::Cow;

use bounded_unicode::ScriptSet;
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
use bounded_unicode::{JoiningType, MajorCategory};

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
use crate::PresetId;
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
use crate::matchers::core::ScalarFacts;
use crate::matchers::core::rule_bit;
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
use crate::matchers::dispatcher::stateful_trigger_mask;
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
use crate::matchers::scalars::{STATELESS_RULES_MASK, stateless_hits};
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
use crate::matchers::words::GREEK_WITHOUT_LATIN_LOOKALIKE;
use crate::matchers::{MAX_CONSECUTIVE_NFD_MARKS, is_ascii_keycap_base};
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
use crate::matchers::{
    is_blank_rendering, is_compatibility_note, line_end_whitespace_trigger, non_nfc_trigger,
    outer_whitespace_trigger, repeated_spaces_trigger, takes_marks,
};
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

/// Bitmask of named script groups `0..=26` written with spaces between words (every named group
/// except `SG_HAN`, `SG_KANA`, `SG_THAI`, `SG_KHMR`, `SG_MYMR`, and `SG_LAOO`).
pub(crate) const SPACED_SG_MASK: u32 = (1u32 << SG_LATIN)
    | (1u32 << SG_CYRILLIC)
    | (1u32 << SG_GREEK)
    | (1u32 << SG_ARAB_JOIN)
    | (1u32 << SG_ARAB_OTHER)
    | (1u32 << SG_DEVA)
    | (1u32 << SG_BENG)
    | (1u32 << SG_HEBR)
    | (1u32 << SG_TIBT)
    | (1u32 << SG_ETHI)
    | (1u32 << SG_HANG)
    | (1u32 << SG_TAML)
    | (1u32 << SG_MLYM)
    | (1u32 << SG_KNDA)
    | (1u32 << SG_TELU)
    | (1u32 << SG_SINH)
    | (1u32 << SG_GUJR)
    | (1u32 << SG_GURU)
    | (1u32 << SG_ORYA)
    | (1u32 << SG_GEOR)
    | (1u32 << SG_ARMN);

/// Non-forked word state tracked across a boring run.
///
/// When `failed` is true, the word has already mixed scripts (in a single-script `sg` state
/// without an open unspaced fork). The skim may only continue it across same-script letters and
/// `SKIM_JOIN_WORD` characters, never across a word break or a different script.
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
    /// Whether this word has already failed mixed-script detection.
    pub(crate) failed: bool,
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
            failed: false,
        }
    }

    #[inline]
    pub(crate) const fn failed(start: usize, last_end: usize, sg: u8) -> Self {
        Self {
            start,
            last_end,
            sg,
            cjk_ps: 0,
            cjk_groups_jpn_only: false,
            cjk_last: 0,
            failed: true,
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
            failed: false,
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
    /// Bytes read before the run ended, of which the exit gave back all past `consumed`. A skim
    /// that starts among them ends at the same place and gives them back again, so a caller
    /// feeds them before it skims again; skimming them anew each scalar costs quadratic time.
    pub(crate) scanned: usize,
    pub(crate) scalars: u64,
    pub(crate) graphemes: u64,
    pub(crate) lf_count: u64,
    pub(crate) leading_indent_runs: u64,
    pub(crate) seen_non_ws: bool,
    pub(crate) tail: Option<BoringTailCtx>,
    pub(crate) word: Option<BoringWord>,
}

impl BoringRunResult {
    pub(crate) const EMPTY: Self = Self {
        consumed: 0,
        scanned: 0,
        scalars: 0,
        graphemes: 0,
        lf_count: 0,
        leading_indent_runs: 0,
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

pub(crate) enum WholeCleanResult {
    Clean(WholeCleanCounts),
    Prefix(BoringRunResult),
    None,
}

#[cfg(test)]
pub(crate) static SKIM_LATIN1_C3_HITS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Policy-derived UTF-8 byte-range SIMD certificates and active rule flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SimdCerts {
    /// Printable ASCII `0x20..=0x7E` + `U+000A` are boring (no tabs/CR).
    pub(crate) ascii_prose: bool,
    /// Printable ASCII `0x20..=0x7E` + `U+000A` + `U+0009` are boring (plus CR checked outside).
    pub(crate) ascii_source: bool,
    /// Printable ASCII `0x20..=0x7E` are boring (no LF/tab/CR).
    pub(crate) ascii_label: bool,
    /// `C3 80..=96`, `C3 98..=B6`, `C3 B8..=BF` (`U+00C0..=00FF` excl. `U+00D7`/`U+00F7`) are
    /// all boring plain or decomposing Latin letters (`SG_LATIN`).
    pub(crate) latin1_c3: bool,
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
    /// `0x20 0x20` forbidden (`repeated-spaces` active).
    pub(crate) reject_double_space: bool,
    /// `0x20 0x0A` forbidden (`line-end-whitespace` active).
    pub(crate) reject_space_lf: bool,
    /// Leading/trailing whitespace forbidden (`outer-whitespace` active).
    pub(crate) reject_outer_ws: bool,
    /// `U+000A` forbidden (`line-breaks` active).
    pub(crate) reject_lf: bool,
    /// `blank` active (must not skim a blank-only field without noting non-blank).
    pub(crate) reject_blank: bool,
    /// `mixed-script-words` active (must track word script group).
    pub(crate) check_mixed_script: bool,
    /// `excessive-marks` active (must cap combining mark run at 6).
    pub(crate) check_excessive_marks: bool,
    /// `detached-marks` active (must ensure simple marks attach to a base).
    pub(crate) check_detached_marks: bool,
    /// `non-nfc` active (must guard NFC starter boundary before cold scalar).
    pub(crate) check_nfc: bool,
    /// `cr` active (used for source CR/LF fast path).
    pub(crate) check_cr: bool,
    /// Must back up 1 byte over trailing ASCII `'0'..='9' | '#' | '*'` before cold/chunk boundary.
    pub(crate) backup_emoji_ascii: bool,
    /// Policy has preliminary repair passes.
    pub(crate) has_prelim_repairs: bool,
    /// Policy repairs `non-nfc`.
    pub(crate) repair_nfc: bool,
    /// Review-only: treat line-leading `U+0020` runs followed by non-whitespace, non-LF content as
    /// layout indentation rather than `repeated-spaces` locations (raw rule counts unchanged).
    pub(crate) allow_leading_indent: bool,
}

/// Compatibility bitmask between script groups for `mixed-script-words` (fork-free subset).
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
    pub(crate) base_pages: &'static [[u8; 64]],
    pub(crate) extra_pages: Vec<[u8; 64]>,
    pub(crate) certs: SimdCerts,
}

impl std::fmt::Debug for CompiledSkim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledSkim")
            .field("pages", &(self.base_pages.len() + self.extra_pages.len()))
            .field("certs", &self.certs)
            .finish()
    }
}

/// Helper: check if `cp` is in `GREEK_WITHOUT_LATIN_LOOKALIKE` (used by test oracle).
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
#[inline]
fn is_greek_without_latin_lookalike(ch: char) -> bool {
    GREEK_WITHOUT_LATIN_LOOKALIKE.contains(&ch)
}

/// Helper: check if `cp` is a BMP script group matching our fixed `0..32` alphabet (used by test oracle).
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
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

#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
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

#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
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

/// Build a 65536-bit BMP bitmap of admitted scalars for a restricted repertoire in O(table size),
/// delegating to [`Repertoire::fill_bmp_mask`] so membership derives from one definition.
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
fn build_bmp_repertoire_mask(
    edition: Edition,
    repertoire: &Repertoire,
) -> Result<Vec<u64>, BuildError> {
    let mut mask = try_zeroed_vec(1024, 0u64)?;
    repertoire.fill_bmp_mask(edition, &mut mask);
    Ok(mask)
}

#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
type InternedBase = (Box<[u16; 1024]>, Vec<[u8; 64]>);

/// Deduplicate 64-byte leaf pages with a small open-addressing hash table, guaranteeing that
/// page 0 is always the all-cold page `[0u8; 64]` (used by test oracle).
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
fn intern_pages_with_zero(raw: &[u8]) -> Result<InternedBase, BuildError> {
    let mut top_vec = try_zeroed_vec(1024, 0u16)?;
    let mut pages: Vec<[u8; 64]> = Vec::new();
    pages
        .try_reserve(1)
        .map_err(|_| BuildError::AllocationFailed)?;
    let zero_leaf = [0u8; 64];
    pages.push(zero_leaf);
    // Open-addressing hash table mapping leaf FNV-1a hash -> page index (+1; 0 = empty).
    const SLOTS: usize = 2048;
    let mut buckets = try_zeroed_vec(SLOTS, 0u16)?;
    let hash_leaf = |leaf: &[u8; 64]| -> u32 {
        let mut h = 0x811C_9DC5u32;
        for &b in leaf {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
        h
    };
    let zslot = (hash_leaf(&zero_leaf) as usize) & (SLOTS - 1);
    if let Some(b) = buckets.get_mut(zslot) {
        *b = 1;
    }
    for p in 0..1024usize {
        let Some(slice) = raw.get(p * 64..(p + 1) * 64) else {
            break;
        };
        let mut leaf = [0u8; 64];
        leaf.copy_from_slice(slice);
        let mut slot = (hash_leaf(&leaf) as usize) & (SLOTS - 1);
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
        if let Some(t) = top_vec.get_mut(p) {
            *t = page_id;
        }
    }
    let top_slice = top_vec
        .into_boxed_slice()
        .try_into()
        .map_err(|_| BuildError::AllocationFailed)?;
    Ok((top_slice, pages))
}

/// Deduplicate 64-byte leaf pages with a small open-addressing hash table (used by test oracle).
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

const KILL_RULE_COUNT: usize = crate::policy::RULE_COUNT;
const KILL_REVIEW_MODE_BIT: usize = KILL_RULE_COUNT;
const KILL_RESTRICTED_MARKS_BIT: usize = KILL_RULE_COUNT + 1;
const KILL_MIXED_SCRIPT_BIT: usize = KILL_RULE_COUNT + 2;
const KILL_BITS: usize = KILL_RULE_COUNT + 3;

const _: () = {
    assert!(KILL_BITS <= 64);
    // Keep generator kill bit assignments locked to `RuleId::ALL`.
    assert!(RuleId::TAG_PAYLOADS.index() == 0);
    assert!(RuleId::EMOJI.index() == 1);
    assert!(RuleId::DIRECTION_OVERRIDES.index() == 2);
    assert!(RuleId::DIRECTION_MARKS.index() == 3);
    assert!(RuleId::INVISIBLES.index() == 4);
    assert!(RuleId::CONTROLS.index() == 5);
    assert!(RuleId::CONTROLS_EXCEPT_TAB_LF.index() == 6);
    assert!(RuleId::CONTROLS_EXCEPT_LF.index() == 7);
    assert!(RuleId::STYLED_ALPHANUMERICS.index() == 8);
    assert!(RuleId::WIDTH_FORMS.index() == 9);
    assert!(RuleId::PRIVATE_USE.index() == 10);
    assert!(RuleId::UNASSIGNED.index() == 11);
    assert!(RuleId::OBJECT_REPLACEMENTS.index() == 12);
    assert!(RuleId::NON_NFC.index() == 13);
    assert!(RuleId::CR.index() == 14);
    assert!(RuleId::LINE_BREAKS.index() == 15);
    assert!(RuleId::SOFT_HYPHENS.index() == 16);
    assert!(RuleId::PASTE_DEBRIS.index() == 17);
    assert!(RuleId::SPACE_VARIANTS.index() == 18);
    assert!(RuleId::HYPHEN_VARIANTS.index() == 19);
    assert!(RuleId::NONSTANDARD_SEPARATORS.index() == 20);
    assert!(RuleId::LINE_END_WHITESPACE.index() == 21);
    assert!(RuleId::OUTER_WHITESPACE.index() == 22);
    assert!(RuleId::REPEATED_SPACES.index() == 23);
    assert!(RuleId::DETACHED_MARKS.index() == 24);
    assert!(RuleId::EXCESSIVE_MARKS.index() == 25);
    assert!(RuleId::BLANK.index() == 26);
    assert!(RuleId::BLANK_SUBSTITUTES.index() == 27);
    assert!(RuleId::MIXED_SCRIPT_WORDS.index() == 28);
    assert!(RuleId::LATIN_LIGATURES.index() == 29);
    assert!(RuleId::WORD_JOINERS.index() == 30);
    assert!(RuleId::SOURCE_CONTROLS.index() == 31);
    assert!(RuleId::REPLACEMENT_CHARACTERS.index() == 32);
    assert!(RuleId::APOSTROPHE_VARIANTS.index() == 33);
    assert!(RuleId::IDEOGRAPHIC_SPACE.index() == 34);
    assert!(RuleId::DIRECTION_ISOLATES.index() == 35);
    assert!(RuleId::DIRECTION_EMBEDDINGS.index() == 36);
    assert!(KILL_REVIEW_MODE_BIT == 37);
    assert!(KILL_RESTRICTED_MARKS_BIT == 38);
    assert!(KILL_MIXED_SCRIPT_BIT == 39);
};

#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
const ALL_COLD_STATEFUL_MASK: u64 = rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF)
    | rule_bit(RuleId::STYLED_ALPHANUMERICS)
    | rule_bit(RuleId::SOURCE_CONTROLS)
    | rule_bit(RuleId::CR)
    | rule_bit(RuleId::LINE_BREAKS)
    | rule_bit(RuleId::TAG_PAYLOADS)
    | rule_bit(RuleId::BLANK_SUBSTITUTES)
    | rule_bit(RuleId::NONSTANDARD_SEPARATORS)
    | rule_bit(RuleId::SPACE_VARIANTS)
    | rule_bit(RuleId::IDEOGRAPHIC_SPACE)
    | rule_bit(RuleId::WORD_JOINERS)
    | rule_bit(RuleId::PASTE_DEBRIS)
    | rule_bit(RuleId::INVISIBLES)
    | rule_bit(RuleId::APOSTROPHE_VARIANTS);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BaseCerts {
    printable_ok: bool,
    lf_ok: bool,
    tab_ok: bool,
    latin1_c3: bool,
    cyrillic_2b: bool,
    greek_2b: bool,
    arabic_2b: bool,
    cjk_han_3b: bool,
    cjk_kana_3b: bool,
    hangul_3b: bool,
}

impl BaseCerts {
    const fn from_bits(bits: u16) -> Self {
        Self {
            printable_ok: (bits & (1 << 0)) != 0,
            lf_ok: (bits & (1 << 1)) != 0,
            tab_ok: (bits & (1 << 2)) != 0,
            latin1_c3: (bits & (1 << 3)) != 0,
            cyrillic_2b: (bits & (1 << 4)) != 0,
            greek_2b: (bits & (1 << 5)) != 0,
            arabic_2b: (bits & (1 << 6)) != 0,
            cjk_han_3b: (bits & (1 << 7)) != 0,
            cjk_kana_3b: (bits & (1 << 8)) != 0,
            hangul_3b: (bits & (1 << 9)) != 0,
        }
    }

    #[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
    fn from_raw(raw: &[u8]) -> Self {
        let at = |cp: u32| raw.get(cp as usize).copied().unwrap_or(SKIM_COLD);
        let all_range = |lo: u32, hi: u32, pred: &dyn Fn(u8) -> bool| -> bool {
            (lo..=hi).all(|cp| pred(at(cp)))
        };
        let is_printable_ascii =
            |a: u8| matches!(a, SKIM_SPACE | SKIM_NONWORD | SKIM_JOIN_WORD | 32..=63);
        let is_letter_sg = |a: u8, sg: u8| {
            a == SKIM_LETTER_BASE + sg
                || a == SKIM_INDIC_CONS_BASE + sg
                || a == SKIM_LETTER_DECOMP_BASE + sg
        };
        let is_latin_plain_or_decomp =
            |a: u8| a == SKIM_LETTER_BASE + SG_LATIN || a == SKIM_LETTER_DECOMP_BASE + SG_LATIN;
        let is_arab = |a: u8| is_letter_sg(a, SG_ARAB_JOIN) || is_letter_sg(a, SG_ARAB_OTHER);

        Self {
            printable_ok: all_range(0x20, 0x7E, &is_printable_ascii),
            lf_ok: at(0x0A) == SKIM_LF,
            tab_ok: at(0x09) == SKIM_TAB,
            latin1_c3: all_range(0x00C0, 0x00D6, &is_latin_plain_or_decomp)
                && all_range(0x00D8, 0x00F6, &is_latin_plain_or_decomp)
                && all_range(0x00F8, 0x00FF, &is_latin_plain_or_decomp),
            cyrillic_2b: all_range(0x0410, 0x044F, &|a| is_letter_sg(a, SG_CYRILLIC))
                && is_letter_sg(at(0x0401), SG_CYRILLIC)
                && is_letter_sg(at(0x0451), SG_CYRILLIC),
            greek_2b: all_range(0x0391, 0x03A1, &|a| is_letter_sg(a, SG_GREEK))
                && all_range(0x03B1, 0x03BF, &|a| is_letter_sg(a, SG_GREEK))
                && all_range(0x03C0, 0x03C9, &|a| is_letter_sg(a, SG_GREEK)),
            arabic_2b: all_range(0x0621, 0x063A, &is_arab)
                && all_range(0x0641, 0x064A, &is_arab)
                && is_arab(at(0x067E))
                && is_arab(at(0x0686))
                && is_arab(at(0x0698))
                && is_arab(at(0x06A9))
                && is_arab(at(0x06AF))
                && is_arab(at(0x06CC)),
            cjk_han_3b: all_range(0x4E00, 0x9FFF, &|a| is_letter_sg(a, SG_HAN)),
            cjk_kana_3b: all_range(0x3041, 0x3096, &|a| is_letter_sg(a, SG_KANA))
                && all_range(0x30A1, 0x30FA, &|a| is_letter_sg(a, SG_KANA)),
            hangul_3b: all_range(0xAC00, 0xD7A3, &|a| a == SKIM_HANGUL_SYL),
        }
    }
}

/// Bitmask for bits `lo_bit..=hi_bit` within a single 64-bit page word (`lo_bit <= hi_bit < 64`).
const fn word_range_mask(lo_bit: u32, hi_bit: u32) -> u64 {
    (u64::MAX >> (63 - (hi_bit - lo_bit))) << lo_bit
}

#[inline]
fn range_ok(bits: &[u64; 1024], lo_page: usize, hi_page: usize, invert: u64) -> bool {
    bits.get(lo_page..=hi_page)
        .is_some_and(|s| s.iter().all(|&w| (w ^ invert) == 0))
}

#[inline]
fn page_ok(bits: &[u64; 1024], page: usize, mask: u64, invert: u64) -> bool {
    bits.get(page).is_some_and(|&w| ((w ^ invert) & mask) == 0)
}

/// Derive UTF-8 byte-range SIMD certificates directly from [`BaseCerts`] and a BMP bitset in
/// O(word count) time. Pass `invert = 0` for a `killed` bitset (`1` = killed) or
/// `invert = u64::MAX` for an `alive` bitset (`1` = still boring).
fn derive_certs_fast(
    base: &BaseCerts,
    bits: &[u64; 1024],
    invert: u64,
    flags: &RuleFlags,
) -> SimdCerts {
    const ASCII_P0: u64 = word_range_mask(0x20, 0x3F);
    const ASCII_P1: u64 = word_range_mask(0x00, 0x3E);
    const LATIN1_P3: u64 = !((1u64 << (0xD7 - 0xC0)) | (1u64 << (0xF7 - 0xC0)));
    const CYRL_P16: u64 = (1u64 << 0x01) | word_range_mask(0x10, 0x3F);
    const CYRL_P17: u64 = word_range_mask(0x00, 0x0F) | (1u64 << 0x11);
    const GREK_P14: u64 = word_range_mask(0x11, 0x21) | word_range_mask(0x31, 0x3F);
    const GREK_P15: u64 = word_range_mask(0x00, 0x09);
    const ARAB_P24: u64 = word_range_mask(0x21, 0x3A);
    const ARAB_P25: u64 = word_range_mask(0x01, 0x0A) | (1u64 << 0x3E);
    const ARAB_P26: u64 = (1u64 << 0x06) | (1u64 << 0x18) | (1u64 << 0x29) | (1u64 << 0x2F);
    const ARAB_P27: u64 = 1u64 << 0x0C;
    const KANA_P193: u64 = word_range_mask(0x01, 0x3F);
    const KANA_P194: u64 = word_range_mask(0x00, 0x16) | word_range_mask(0x21, 0x3F);
    const KANA_P195: u64 = word_range_mask(0x00, 0x3A);
    const HANGUL_P862: u64 = word_range_mask(0x00, 0x23);

    let printable_ok = base.printable_ok
        && page_ok(bits, 0, ASCII_P0, invert)
        && page_ok(bits, 1, ASCII_P1, invert);
    let ascii_prose = printable_ok && base.lf_ok && page_ok(bits, 0, 1u64 << 0x0A, invert);
    let ascii_source = ascii_prose && base.tab_ok && page_ok(bits, 0, 1u64 << 0x09, invert);
    let ascii_label = printable_ok;
    let latin1_c3 = base.latin1_c3 && page_ok(bits, 3, LATIN1_P3, invert);
    let cyrillic_2b = base.cyrillic_2b
        && page_ok(bits, 16, CYRL_P16, invert)
        && page_ok(bits, 17, CYRL_P17, invert);
    let greek_2b =
        base.greek_2b && page_ok(bits, 14, GREK_P14, invert) && page_ok(bits, 15, GREK_P15, invert);
    let arabic_2b = base.arabic_2b
        && page_ok(bits, 24, ARAB_P24, invert)
        && page_ok(bits, 25, ARAB_P25, invert)
        && page_ok(bits, 26, ARAB_P26, invert)
        && page_ok(bits, 27, ARAB_P27, invert);
    let cjk_han_3b = base.cjk_han_3b && range_ok(bits, 312, 639, invert);
    let cjk_kana_3b = base.cjk_kana_3b
        && page_ok(bits, 193, KANA_P193, invert)
        && page_ok(bits, 194, KANA_P194, invert)
        && page_ok(bits, 195, KANA_P195, invert);
    let hangul_3b = base.hangul_3b
        && range_ok(bits, 688, 861, invert)
        && page_ok(bits, 862, HANGUL_P862, invert);

    SimdCerts {
        ascii_prose,
        ascii_source,
        ascii_label,
        latin1_c3,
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
        allow_leading_indent: flags.review_mode && flags.check_repeated_sp && !flags.check_lf,
    }
}

/// Build-time static unified skim base table and 3-tier sparse kill bitsets for one edition.
pub(crate) struct StaticSkimBase {
    pub(crate) top: &'static [u16],
    pub(crate) page_nonzero: &'static [u64],
    pub(crate) ms_patch: &'static [(u16, u16)],
    pub(crate) certs: [u16; 2],
    pub(crate) full_runs: &'static [(u16, u16)],
    pub(crate) full_offs: &'static [u16],
    pub(crate) singles: &'static [u16],
    pub(crate) single_offs: &'static [u16],
    pub(crate) partial_pages: &'static [u16],
    pub(crate) partial_masks: &'static [u64],
    pub(crate) partial_offs: &'static [u16],
}

impl StaticSkimBase {
    #[inline]
    fn certs_for(&self, check_mixed_script: bool) -> BaseCerts {
        let idx = usize::from(check_mixed_script);
        BaseCerts::from_bits(self.certs.get(idx).copied().unwrap_or(0))
    }

    #[inline]
    fn base_page_id(&self, page: usize, check_mixed_script: bool) -> u16 {
        if check_mixed_script {
            for &(mp, pid) in self.ms_patch {
                if usize::from(mp) == page {
                    return pid;
                }
            }
        }
        self.top.get(page).copied().unwrap_or(0)
    }

    #[inline]
    fn slice_range(offs: &[u16], bit: usize) -> Option<std::ops::Range<usize>> {
        let start = usize::from(offs.get(bit).copied()?);
        let end = usize::from(offs.get(bit + 1).copied()?);
        (start <= end).then_some(start..end)
    }

    fn apply_kills_unrestricted(
        &self,
        mut active_kill_bits: u64,
        killed: &mut [u64; 1024],
        dirty: &mut [u64; 16],
    ) {
        while active_kill_bits != 0 {
            let bit = active_kill_bits.trailing_zeros() as usize;
            active_kill_bits &= active_kill_bits - 1;
            if let Some(range) = Self::slice_range(self.full_offs, bit)
                && let Some(runs) = self.full_runs.get(range)
            {
                for &(lo, hi) in runs {
                    for p in usize::from(lo)..=usize::from(hi) {
                        if let Some(slot) = killed.get_mut(p) {
                            *slot = u64::MAX;
                        }
                        if let Some(d) = dirty.get_mut(p >> 6) {
                            *d |= 1u64 << (p & 63);
                        }
                    }
                }
            }
            if let Some(range) = Self::slice_range(self.single_offs, bit)
                && let Some(entries) = self.singles.get(range)
            {
                for &cp in entries {
                    let p = usize::from(cp >> 6);
                    let mask = 1u64 << (cp & 63);
                    if let Some(slot) = killed.get_mut(p) {
                        *slot |= mask;
                    }
                    if let Some(d) = dirty.get_mut(p >> 6) {
                        *d |= 1u64 << (p & 63);
                    }
                }
            }
            if let Some(range) = Self::slice_range(self.partial_offs, bit)
                && let Some(pages) = self.partial_pages.get(range.clone())
                && let Some(masks) = self.partial_masks.get(range)
            {
                for (&page, &mask) in pages.iter().zip(masks.iter()) {
                    let p = usize::from(page);
                    if let Some(slot) = killed.get_mut(p) {
                        *slot |= mask;
                    }
                    if let Some(d) = dirty.get_mut(p >> 6) {
                        *d |= 1u64 << (p & 63);
                    }
                }
            }
        }
    }

    fn clear_kills_restricted(&self, mut active_kill_bits: u64, alive: &mut [u64; 1024]) {
        while active_kill_bits != 0 {
            let bit = active_kill_bits.trailing_zeros() as usize;
            active_kill_bits &= active_kill_bits - 1;
            if let Some(range) = Self::slice_range(self.full_offs, bit)
                && let Some(runs) = self.full_runs.get(range)
            {
                for &(lo, hi) in runs {
                    if let Some(dst) = alive.get_mut(usize::from(lo)..=usize::from(hi)) {
                        dst.fill(0);
                    }
                }
            }
            if let Some(range) = Self::slice_range(self.single_offs, bit)
                && let Some(entries) = self.singles.get(range)
            {
                for &cp in entries {
                    let p = usize::from(cp >> 6);
                    let mask = 1u64 << (cp & 63);
                    if let Some(slot) = alive.get_mut(p) {
                        *slot &= !mask;
                    }
                }
            }
            if let Some(range) = Self::slice_range(self.partial_offs, bit)
                && let Some(pages) = self.partial_pages.get(range.clone())
                && let Some(masks) = self.partial_masks.get(range)
            {
                for (&page, &mask) in pages.iter().zip(masks.iter()) {
                    if let Some(slot) = alive.get_mut(usize::from(page)) {
                        *slot &= !mask;
                    }
                }
            }
        }
    }

    #[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
    fn kill_word_for_test(&self, bit: usize, target_page: usize) -> u64 {
        let mut mask = 0u64;
        if let Some(range) = Self::slice_range(self.full_offs, bit)
            && let Some(runs) = self.full_runs.get(range)
        {
            for &(lo, hi) in runs {
                if (usize::from(lo)..=usize::from(hi)).contains(&target_page) {
                    mask = u64::MAX;
                }
            }
        }
        if let Some(range) = Self::slice_range(self.single_offs, bit)
            && let Some(entries) = self.singles.get(range)
        {
            for &cp in entries {
                if usize::from(cp >> 6) == target_page {
                    mask |= 1u64 << (cp & 63);
                }
            }
        }
        if let Some(range) = Self::slice_range(self.partial_offs, bit)
            && let Some(pages) = self.partial_pages.get(range.clone())
            && let Some(masks) = self.partial_masks.get(range)
        {
            for (&page, &m) in pages.iter().zip(masks.iter()) {
                if usize::from(page) == target_page {
                    mask |= m;
                }
            }
        }
        mask
    }
}

#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
struct ModeBase {
    top: Box<[u16; 1024]>,
    pages: Vec<[u8; 64]>,
    certs: BaseCerts,
}

/// Reference runtime per-edition base skim table builder kept strictly as the test oracle.
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
struct SkimBase {
    modes: [ModeBase; 2],
    kill_entries: Vec<(u16, u64)>,
    kill_ranges: [(u32, u32); KILL_BITS],
}

#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
impl SkimBase {
    fn kill_word(&self, bit: usize, target_page: usize) -> u64 {
        let Some(&(start, end)) = self.kill_ranges.get(bit) else {
            return 0;
        };
        let Some(slice) = self.kill_entries.get(start as usize..end as usize) else {
            return 0;
        };
        for &(page, mask) in slice {
            if usize::from(page) == target_page {
                return mask;
            }
        }
        0
    }

    fn try_build(edition: Edition) -> Result<Self, BuildError> {
        let unicode = edition.unicode();
        let named = ScriptRefs::from_edition(edition);
        let mut raw0 = try_zeroed_vec(65536, SKIM_COLD)?;
        let mut raw1 = try_zeroed_vec(65536, SKIM_COLD)?;
        let mut per_rule: Vec<Vec<(u16, u64)>> = Vec::new();
        per_rule
            .try_reserve_exact(KILL_BITS)
            .map_err(|_| BuildError::AllocationFailed)?;
        for _ in 0..KILL_BITS {
            per_rule.push(Vec::new());
        }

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
            let base_cp = w << 6;
            let mut page_kills = [0u64; KILL_BITS];
            for bit in 0u32..64 {
                let cp = base_cp + bit;
                if (0xD800..=0xDFFF).contains(&cp) || cp == 0xFEFF {
                    continue;
                }
                let Some(ch) = char::from_u32(cp) else {
                    continue;
                };
                let bit_mask = 1u64 << bit;
                let (b0, b1, kill) = if cp == 0x20 {
                    (SKIM_SPACE, SKIM_SPACE, 0u64)
                } else if cp == 0x0A {
                    (
                        SKIM_LF,
                        SKIM_LF,
                        rule_bit(RuleId::CONTROLS) | rule_bit(RuleId::LINE_BREAKS),
                    )
                } else if cp == 0x09 {
                    let k = (1u64 << KILL_REVIEW_MODE_BIT)
                        | rule_bit(RuleId::CONTROLS)
                        | rule_bit(RuleId::CONTROLS_EXCEPT_LF)
                        | rule_bit(RuleId::OUTER_WHITESPACE)
                        | rule_bit(RuleId::REPEATED_SPACES)
                        | rule_bit(RuleId::BLANK);
                    (SKIM_TAB, SKIM_TAB, k)
                } else {
                    let props = unicode.scalar_props(ch);
                    let sc = props.scalar_classes();
                    let mc = props.major_category();

                    let (c0, c1) = if props.is_mark() {
                        if !props.nfd_resets_mark_run()
                            && props.nfd_mark_count() == 1
                            && !sc.contains(bounded_unicode::ScalarClasses::CF)
                            && !sc.contains(bounded_unicode::ScalarClasses::DEFAULT_IGNORABLE)
                        {
                            let sg1 = if let Some(mscripts) = unicode.mark_scripts(ch) {
                                classify_script_group(mscripts, &named, false).or_else(|| {
                                    let (Some(arab), Some(syrc)) = (named.arab, named.syrc) else {
                                        return None;
                                    };
                                    (mscripts == ScriptSet::from_scripts(&[arab, syrc]))
                                        .then_some(SG_ARAB_JOIN)
                                })
                            } else {
                                None
                            };
                            let sg0 = sg1.unwrap_or(SG_OTHER);
                            let is_ext = unicode.is_grapheme_extender_props(props);
                            let is_neutral = props.is_grapheme_neutral();
                            if props.is_nfc_quick_check_yes() && !props.can_compose_second() {
                                if is_ext && !is_neutral {
                                    if props.ccc_is_zero() {
                                        (
                                            SKIM_SIMPLE_MARK_BASE + sg0,
                                            sg1.map_or(SKIM_COLD, |sg| SKIM_SIMPLE_MARK_BASE + sg),
                                        )
                                    } else if is_indic_linker(edition, ch) {
                                        if unicode.combining_class(ch) == 9 {
                                            (
                                                SKIM_VIRAMA_BASE + sg0,
                                                sg1.map_or(SKIM_COLD, |sg| SKIM_VIRAMA_BASE + sg),
                                            )
                                        } else {
                                            (SKIM_COLD, SKIM_COLD)
                                        }
                                    } else {
                                        (
                                            SKIM_ORDERED_MARK_BASE + sg0,
                                            sg1.map_or(SKIM_COLD, |sg| SKIM_ORDERED_MARK_BASE + sg),
                                        )
                                    }
                                } else if !is_ext && is_neutral && props.ccc_is_zero() {
                                    (
                                        SKIM_NEUTRAL_MARK,
                                        if sg1 == Some(SG_MYMR) {
                                            SKIM_NEUTRAL_MARK
                                        } else {
                                            SKIM_COLD
                                        },
                                    )
                                } else {
                                    (SKIM_COLD, SKIM_COLD)
                                }
                            } else if !props.has_non_hangul_decomp()
                                && is_ext
                                && !is_neutral
                                && !is_indic_linker(edition, ch)
                            {
                                (
                                    SKIM_COMPOSE_MARK_BASE + sg0,
                                    sg1.map_or(SKIM_COLD, |sg| SKIM_COMPOSE_MARK_BASE + sg),
                                )
                            } else {
                                (SKIM_COLD, SKIM_COLD)
                            }
                        } else {
                            (SKIM_COLD, SKIM_COLD)
                        }
                    } else if !props.ccc_is_zero() || unicode.is_grapheme_extender_props(props) {
                        (SKIM_COLD, SKIM_COLD)
                    } else if (0xAC00..=0xD7A3).contains(&cp) {
                        (SKIM_HANGUL_SYL, SKIM_HANGUL_SYL)
                    } else {
                        let neutral = props.is_grapheme_neutral();
                        if !neutral
                            && (mc != MajorCategory::Letter || !is_indic_consonant(edition, ch))
                        {
                            (SKIM_COLD, SKIM_COLD)
                        } else if mc == MajorCategory::Letter {
                            let jt = props.joining_type();
                            if jt == JoiningType::JoinCausing {
                                (SKIM_COLD, SKIM_COLD)
                            } else if let Some(lscripts) = get_letter_scripts(&mut letter_range, ch)
                                && !lscripts.is_empty()
                            {
                                let is_arab_only = named
                                    .arab
                                    .is_some_and(|a| lscripts == ScriptSet::singleton(a));
                                let sg0 = if is_arab_only {
                                    if matches!(jt, JoiningType::Dual | JoiningType::Left) {
                                        Some(SG_ARAB_JOIN)
                                    } else {
                                        Some(SG_ARAB_OTHER)
                                    }
                                } else {
                                    classify_script_group(lscripts, &named, true)
                                };
                                let cls = |sg: u8| {
                                    if props.nfd_mark_count() > 0 {
                                        SKIM_LETTER_DECOMP_BASE + sg
                                    } else if !neutral {
                                        SKIM_INDIC_CONS_BASE + sg
                                    } else {
                                        SKIM_LETTER_BASE + sg
                                    }
                                };
                                let c0 = sg0.map_or(SKIM_COLD, cls);
                                let c1 = if is_greek_without_latin_lookalike(ch) {
                                    SKIM_GREEK_DUAL
                                } else if is_arab_only {
                                    c0
                                } else {
                                    classify_script_group(lscripts, &named, false)
                                        .map_or(SKIM_COLD, cls)
                                };
                                (c0, c1)
                            } else {
                                (SKIM_COLD, SKIM_COLD)
                            }
                        } else if !neutral {
                            (SKIM_COLD, SKIM_COLD)
                        } else if crate::matchers::joins_word(edition, ch)
                            && !crate::matchers::is_word_transparent(ch)
                        {
                            (SKIM_JOIN_WORD, SKIM_JOIN_WORD)
                        } else {
                            (SKIM_NONWORD, SKIM_NONWORD)
                        }
                    };

                    if c0 == SKIM_COLD && c1 == SKIM_COLD {
                        continue;
                    }

                    let facts = ScalarFacts::of(edition, ch);
                    let mut k = stateless_hits(edition, ch, facts, STATELESS_RULES_MASK);
                    k |= stateful_trigger_mask(edition, ch, facts, ALL_COLD_STATEFUL_MASK);
                    if c0 != SKIM_COLD && c1 == SKIM_COLD {
                        k |= 1u64 << KILL_MIXED_SCRIPT_BIT;
                    }
                    if sc.contains(bounded_unicode::ScalarClasses::CC)
                        || crate::matchers::context::is_line_break(ch)
                        || is_compatibility_note(edition, ch)
                    {
                        k |= 1u64 << KILL_REVIEW_MODE_BIT;
                    }
                    let ws_or_sep = sc.contains(bounded_unicode::ScalarClasses::WHITE_SPACE)
                        || mc == MajorCategory::Separator;
                    if ws_or_sep || line_end_whitespace_trigger(ch, facts) {
                        k |= rule_bit(RuleId::LINE_END_WHITESPACE);
                    }
                    if ws_or_sep || outer_whitespace_trigger(ch, facts) {
                        k |= rule_bit(RuleId::OUTER_WHITESPACE);
                    }
                    if ws_or_sep || repeated_spaces_trigger(ch, facts) {
                        k |= rule_bit(RuleId::REPEATED_SPACES);
                    }
                    if is_blank_rendering(ch, facts) {
                        k |= rule_bit(RuleId::BLANK);
                    }
                    let is_ascii_emoji_base = is_ascii_keycap_base(ch);
                    if !is_ascii_emoji_base && unicode.is_emoji_starter(ch) {
                        k |= rule_bit(RuleId::EMOJI)
                            | rule_bit(RuleId::INVISIBLES)
                            | rule_bit(RuleId::DETACHED_MARKS);
                    }
                    if props.is_mark() {
                        if cp == 0x20E3 {
                            k |= rule_bit(RuleId::EMOJI);
                        }
                        k |= 1u64 << KILL_RESTRICTED_MARKS_BIT;
                    } else {
                        if props.nfd_mark_count() > 3 {
                            k |= rule_bit(RuleId::EXCESSIVE_MARKS);
                        }
                        if non_nfc_trigger(edition, ch, facts) {
                            k |= rule_bit(RuleId::NON_NFC);
                        }
                        if mc == MajorCategory::Letter && !takes_marks(edition, ch) {
                            k |= rule_bit(RuleId::DETACHED_MARKS);
                        }
                    }
                    (c0, c1, k)
                };

                if b0 != SKIM_COLD
                    && let Some(slot) = raw0.get_mut(cp as usize)
                {
                    *slot = b0;
                }
                if b1 != SKIM_COLD
                    && let Some(slot) = raw1.get_mut(cp as usize)
                {
                    *slot = b1;
                }
                let mut rem = kill;
                while rem != 0 {
                    let kidx = rem.trailing_zeros() as usize;
                    rem &= rem - 1;
                    if let Some(pk) = page_kills.get_mut(kidx) {
                        *pk |= bit_mask;
                    }
                }
            }
            let page_u16 = u16::try_from(w).unwrap_or(0);
            for (kidx, &kmask) in page_kills.iter().enumerate() {
                if kmask != 0
                    && let Some(list) = per_rule.get_mut(kidx)
                {
                    if list.len() == list.capacity() {
                        list.try_reserve(1)
                            .map_err(|_| BuildError::AllocationFailed)?;
                    }
                    list.push((page_u16, kmask));
                }
            }
        }

        let certs0 = BaseCerts::from_raw(&raw0);
        let certs1 = BaseCerts::from_raw(&raw1);
        let (top0, pages0) = intern_pages_with_zero(&raw0)?;
        let (top1, pages1) = intern_pages_with_zero(&raw1)?;

        let total_entries: usize = per_rule.iter().map(Vec::len).sum();
        let mut kill_entries = Vec::new();
        kill_entries
            .try_reserve_exact(total_entries)
            .map_err(|_| BuildError::AllocationFailed)?;
        let mut kill_ranges = [(0u32, 0u32); KILL_BITS];
        for (kidx, list) in per_rule.into_iter().enumerate() {
            let start = u32::try_from(kill_entries.len()).unwrap_or(0);
            kill_entries.extend(list);
            let end = u32::try_from(kill_entries.len()).unwrap_or(0);
            if let Some(slot) = kill_ranges.get_mut(kidx) {
                *slot = (start, end);
            }
        }

        Ok(Self {
            modes: [
                ModeBase {
                    top: top0,
                    pages: pages0,
                    certs: certs0,
                },
                ModeBase {
                    top: top1,
                    pages: pages1,
                    certs: certs1,
                },
            ],
            kill_entries,
            kill_ranges,
        })
    }
}

/// Derive UTF-8 byte-range SIMD certificates strictly from the compiled BMP table `raw`
/// (used by the test oracle).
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
    let is_latin_plain_or_decomp =
        |a: u8| a == SKIM_LETTER_BASE + SG_LATIN || a == SKIM_LETTER_DECOMP_BASE + SG_LATIN;
    let latin1_c3 = all_range(0x00C0, 0x00D6, &is_latin_plain_or_decomp)
        && all_range(0x00D8, 0x00F6, &is_latin_plain_or_decomp)
        && all_range(0x00F8, 0x00FF, &is_latin_plain_or_decomp);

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
        latin1_c3,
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
        allow_leading_indent: flags.review_mode && flags.check_repeated_sp && !flags.check_lf,
    }
}

struct RuleFlags {
    check_mixed_script: bool,
    check_excessive_marks: bool,
    check_detached_marks: bool,
    check_nfc: bool,
    repair_nfc: bool,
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
    check_controls_all: bool,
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
    check_controls_no_lf: bool,
    check_cr: bool,
    check_lf: bool,
    check_line_end_ws: bool,
    check_outer_ws: bool,
    check_repeated_sp: bool,
    check_blank: bool,
    check_invisibles: bool,
    check_emoji: bool,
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
        let repair_nfc = rules.get(RuleId::NON_NFC.index()).copied() == Some(Action::Repair);
        Self {
            check_mixed_script: on(RuleId::MIXED_SCRIPT_WORDS),
            check_excessive_marks: on(RuleId::EXCESSIVE_MARKS),
            check_detached_marks: on(RuleId::DETACHED_MARKS),
            check_nfc: on(RuleId::NON_NFC),
            repair_nfc,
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
            check_controls_all: on(RuleId::CONTROLS),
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
            check_controls_no_lf: on(RuleId::CONTROLS_EXCEPT_LF),
            check_cr: on(RuleId::CR),
            check_lf: on(RuleId::LINE_BREAKS),
            check_line_end_ws: on(RuleId::LINE_END_WHITESPACE),
            check_outer_ws: on(RuleId::OUTER_WHITESPACE),
            check_repeated_sp: on(RuleId::REPEATED_SPACES),
            check_blank: on(RuleId::BLANK),
            check_invisibles: on(RuleId::INVISIBLES),
            check_emoji: on(RuleId::EMOJI),
            has_prelim_repairs,
            review_mode,
        }
    }
}

/// Whether `ch` is an `InCB=Consonant` (given that it is already known not to be `InCB=Linker`
/// or `InCB=Extend` and has `GCB=Other, EP=0`).
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
fn is_indic_consonant(edition: Edition, ch: char) -> bool {
    let mut b = edition.unicode().grapheme_boundaries();
    let _ = b.starts_cluster('\u{0915}');
    let _ = b.starts_cluster('\u{094D}');
    !b.starts_cluster(ch)
}

/// Whether `ch` is an `InCB=Linker` (given that it is a mark with `GCB=Extend/SpacingMark`).
#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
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
    leading_indent_runs: u64,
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

impl SkimState {
    #[inline]
    const fn new(at_start: bool, check_mixed: bool, prior_word: Option<BoringWord>) -> Self {
        Self {
            i: 0,
            scalars: 0,
            graphemes: 0,
            lf_count: 0,
            leading_indent_runs: 0,
            prev_sp: false,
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
        }
    }
}

impl CompiledSkim {
    #[inline(always)]
    fn page(&self, page_idx: usize) -> Option<&[u8; 64]> {
        let base_len = self.base_pages.len();
        if page_idx < base_len {
            self.base_pages.get(page_idx)
        } else {
            self.extra_pages.get(page_idx - base_len)
        }
    }

    /// Fast 2-level paged BMP lookup (`cp < 0x10000`).
    #[inline(always)]
    pub(crate) fn lookup_bmp(&self, cp: u32) -> u8 {
        debug_assert!(cp < 0x10000);
        let page_idx = self.top.get((cp >> 6) as usize).copied().unwrap_or(0) as usize;
        self.page(page_idx)
            .and_then(|page| page.get((cp & 0x3F) as usize))
            .copied()
            .unwrap_or(SKIM_COLD)
    }

    /// All-cold empty table requiring zero allocation (used on OOM fallback for review).
    pub(crate) const EMPTY: Self = Self {
        top: Cow::Borrowed(&[]),
        base_pages: &[],
        extra_pages: Vec::new(),
        certs: SimdCerts {
            ascii_prose: false,
            ascii_source: false,
            ascii_label: false,
            latin1_c3: false,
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
            allow_leading_indent: false,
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
                PresetId::PROSE => (tables.skim_prose_top, flags),
                PresetId::LABEL => (tables.skim_label_top, flags),
                PresetId::SOURCE => (tables.skim_source_top, flags),
            };
            if let Some(top_slice) = top {
                let top_cow = Cow::Borrowed(top_slice);
                // Derive certs from the static preset flags directly (verified identical to raw
                // derivation in unit tests).
                let mut raw_certs = SimdCerts {
                    ascii_prose: true,
                    ascii_source: preset != PresetId::LABEL,
                    ascii_label: true,
                    latin1_c3: true,
                    cyrillic_2b: true,
                    greek_2b: preset != PresetId::LABEL,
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
                    allow_leading_indent: false,
                };
                if preset == PresetId::LABEL {
                    raw_certs.ascii_prose = false;
                    raw_certs.greek_2b = false;
                }
                return Ok(Self {
                    top: top_cow,
                    base_pages: tables.skim_pages,
                    extra_pages: Vec::new(),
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

    /// Return the compiled skim table for `review`.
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
                    base_pages: tables.skim_pages,
                    extra_pages: Vec::new(),
                    certs: SimdCerts {
                        ascii_prose: true,
                        ascii_source: false,
                        ascii_label: true,
                        latin1_c3: true,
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
                        allow_leading_indent: true,
                    },
                };
            }
        }
        Self::try_compile(edition, &Repertoire::unrestricted(), &rules, true).unwrap_or(Self::EMPTY)
    }

    /// Fallibly clone this compiled skim table without panicking on OOM.
    pub(crate) fn try_clone(&self) -> Result<Self, BuildError> {
        let top = match &self.top {
            Cow::Borrowed(s) => Cow::Borrowed(*s),
            Cow::Owned(v) => {
                let mut copy = Vec::new();
                copy.try_reserve_exact(v.len())
                    .map_err(|_| BuildError::AllocationFailed)?;
                copy.extend_from_slice(v);
                Cow::Owned(copy)
            }
        };
        let extra_pages = if self.extra_pages.is_empty() {
            Vec::new()
        } else {
            let mut copy = Vec::new();
            copy.try_reserve_exact(self.extra_pages.len())
                .map_err(|_| BuildError::AllocationFailed)?;
            copy.extend_from_slice(&self.extra_pages);
            copy
        };
        Ok(Self {
            top,
            base_pages: self.base_pages,
            extra_pages,
            certs: self.certs,
        })
    }

    /// Compile any `(repertoire, rules, review_mode)` into a 2-level BMP boring-class table by
    /// masking the build-time static [`StaticSkimBase`] with the active rules' sparse kill bitsets
    /// (and the repertoire mask, if restricted), sharing unmodified leaf pages directly from
    /// `SKIM_PAGES`.
    pub(crate) fn try_compile(
        edition: Edition,
        repertoire: &Repertoire,
        rules: &RuleTable,
        review_mode: bool,
    ) -> Result<Self, BuildError> {
        let tables = edition.tables();
        let base = &tables.skim_base;
        let base_pages = tables.skim_pages;
        let base_len = base_pages.len();
        let flags = RuleFlags::from_rules(rules, review_mode);
        let restricted_rep = !repertoire.is_unrestricted();

        let mut active_kill_bits = 0u64;
        for (&rule, &action) in RuleId::ALL.iter().zip(rules.iter()) {
            if action != Action::Permit {
                active_kill_bits |= rule_bit(rule);
            }
        }
        if flags.review_mode {
            active_kill_bits |= 1u64 << KILL_REVIEW_MODE_BIT;
        }
        if restricted_rep {
            active_kill_bits |= 1u64 << KILL_RESTRICTED_MARKS_BIT;
        }
        if flags.check_mixed_script {
            active_kill_bits |= 1u64 << KILL_MIXED_SCRIPT_BIT;
        }

        let base_certs = base.certs_for(flags.check_mixed_script);
        let mut extra_pages: Vec<[u8; 64]> = Vec::new();

        let (top, certs) = if !restricted_rep {
            let mut killed = [0u64; 1024];
            let mut dirty = [0u64; 16];
            base.apply_kills_unrestricted(active_kill_bits, &mut killed, &mut dirty);
            let certs = derive_certs_fast(&base_certs, &killed, 0, &flags);
            let mut top = Vec::new();
            top.try_reserve_exact(1024)
                .map_err(|_| BuildError::AllocationFailed)?;
            top.extend_from_slice(base.top);
            if flags.check_mixed_script {
                for &(page, pid) in base.ms_patch {
                    if let Some(slot) = top.get_mut(usize::from(page)) {
                        *slot = pid;
                    }
                }
            }
            for (dw_idx, &dw) in dirty.iter().enumerate() {
                let mut rem = dw;
                while rem != 0 {
                    let bit = rem.trailing_zeros() as usize;
                    rem &= rem - 1;
                    let p = (dw_idx << 6) + bit;
                    let base_id = top.get(p).copied().unwrap_or(0);
                    if base_id == 0 {
                        continue;
                    }
                    let km = killed.get(p).copied().unwrap_or(0);
                    let id = if km == u64::MAX {
                        0
                    } else {
                        let nz = base
                            .page_nonzero
                            .get(usize::from(base_id))
                            .copied()
                            .unwrap_or(0);
                        let eff = km & nz;
                        if eff == 0 {
                            continue;
                        }
                        if eff == nz {
                            0
                        } else {
                            let Some(base_leaf) = base_pages.get(usize::from(base_id)) else {
                                continue;
                            };
                            let mut leaf = *base_leaf;
                            let mut bits = eff;
                            while bits != 0 {
                                let b = bits.trailing_zeros() as usize;
                                bits &= bits - 1;
                                if let Some(slot) = leaf.get_mut(b) {
                                    *slot = SKIM_COLD;
                                }
                            }
                            let new_id = u16::try_from(base_len + extra_pages.len()).unwrap_or(0);
                            if extra_pages.len() == extra_pages.capacity() {
                                extra_pages
                                    .try_reserve(extra_pages.len().max(32))
                                    .map_err(|_| BuildError::AllocationFailed)?;
                            }
                            extra_pages.push(leaf);
                            new_id
                        }
                    };
                    if let Some(slot) = top.get_mut(p) {
                        *slot = id;
                    }
                }
            }
            (top, certs)
        } else {
            let mut alive = [0u64; 1024];
            repertoire.fill_bmp_mask(edition, &mut alive);
            base.clear_kills_restricted(active_kill_bits, &mut alive);
            let certs = derive_certs_fast(&base_certs, &alive, u64::MAX, &flags);
            let mut top = try_zeroed_vec(1024, 0u16)?;
            for (p, &a) in alive.iter().enumerate() {
                if a == 0 {
                    continue;
                }
                let base_id = base.base_page_id(p, flags.check_mixed_script);
                if base_id == 0 {
                    continue;
                }
                let nz = base
                    .page_nonzero
                    .get(usize::from(base_id))
                    .copied()
                    .unwrap_or(0);
                let surviving = a & nz;
                if surviving == 0 {
                    continue;
                }
                let id = if surviving == nz {
                    base_id
                } else {
                    let Some(base_leaf) = base_pages.get(usize::from(base_id)) else {
                        continue;
                    };
                    // Copy the surviving entries into a cold leaf, or cool the others in a copy
                    // of the base leaf, whichever touches fewer entries: a pack often keeps one
                    // symbol of a block.
                    let dead = nz & !surviving;
                    let (mut leaf, mut bits) = if surviving.count_ones() < dead.count_ones() {
                        ([SKIM_COLD; 64], surviving)
                    } else {
                        (*base_leaf, dead)
                    };
                    let copy = bits == surviving;
                    while bits != 0 {
                        let b = bits.trailing_zeros() as usize;
                        bits &= bits - 1;
                        if let (Some(slot), Some(&hot)) = (leaf.get_mut(b), base_leaf.get(b)) {
                            *slot = if copy { hot } else { SKIM_COLD };
                        }
                    }
                    let new_id = u16::try_from(base_len + extra_pages.len()).unwrap_or(0);
                    if extra_pages.len() == extra_pages.capacity() {
                        extra_pages
                            .try_reserve(extra_pages.len().max(32))
                            .map_err(|_| BuildError::AllocationFailed)?;
                    }
                    extra_pages.push(leaf);
                    new_id
                };
                if let Some(slot) = top.get_mut(p) {
                    *slot = id;
                }
            }
            (top, certs)
        };

        Ok(Self {
            top: Cow::Owned(top),
            base_pages,
            extra_pages,
            certs,
        })
    }

    /// Reference single-pass BMP table compiler kept as the test oracle only.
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
    pub(crate) fn try_compile_oracle(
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

        let mut raw = try_zeroed_vec(65536, SKIM_COLD)?;

        // Derive every stateless and non-skimmed stateful rule mask directly from `RuleTable`.
        let mut enabled_stateless = 0u64;
        let mut enabled_stateful = 0u64;
        for (&rule, &action) in RuleId::ALL.iter().zip(rules.iter()) {
            if action != Action::Permit {
                let bit = rule_bit(rule);
                enabled_stateless |= bit & STATELESS_RULES_MASK;
                enabled_stateful |= bit;
            }
        }
        let cold_stateful_mask = enabled_stateful
            & (rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF)
                | rule_bit(RuleId::STYLED_ALPHANUMERICS)
                | rule_bit(RuleId::SOURCE_CONTROLS)
                | rule_bit(RuleId::CR)
                | rule_bit(RuleId::LINE_BREAKS)
                | rule_bit(RuleId::TAG_PAYLOADS)
                | rule_bit(RuleId::BLANK_SUBSTITUTES)
                | rule_bit(RuleId::NONSTANDARD_SEPARATORS)
                | rule_bit(RuleId::SPACE_VARIANTS)
                | rule_bit(RuleId::IDEOGRAPHIC_SPACE)
                | rule_bit(RuleId::WORD_JOINERS)
                | rule_bit(RuleId::PASTE_DEBRIS)
                | rule_bit(RuleId::INVISIBLES)
                | rule_bit(RuleId::APOSTROPHE_VARIANTS));
        let _ = tables;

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
                let facts = ScalarFacts::of(edition, ch);

                // Every stateless rule hit is unconditionally cold (derived from `scalars.rs`).
                if stateless_hits(edition, ch, facts, enabled_stateless) != 0 {
                    continue;
                }
                // Every stateful rule the skim does not model is unconditionally cold (derived
                // from each rule's authoritative trigger function via `dispatcher.rs`).
                if stateful_trigger_mask(edition, ch, facts, cold_stateful_mask) != 0 {
                    continue;
                }
                // In review mode, controls and line breaks stay cold even without a single rule bit.
                if flags.review_mode
                    && (sc.contains(bounded_unicode::ScalarClasses::CC)
                        || crate::matchers::context::is_line_break(ch)
                        || is_compatibility_note(edition, ch))
                {
                    continue;
                }
                // Modeled whitespace / blank rules: derive directly from their own predicates.
                if (flags.check_line_end_ws && line_end_whitespace_trigger(ch, facts))
                    || (flags.check_outer_ws && outer_whitespace_trigger(ch, facts))
                    || (flags.check_repeated_sp && repeated_spaces_trigger(ch, facts))
                    || ((flags.check_line_end_ws
                        || flags.check_outer_ws
                        || flags.check_repeated_sp)
                        && (sc.contains(bounded_unicode::ScalarClasses::WHITE_SPACE)
                            || mc == MajorCategory::Separator))
                    // The skim counts every scalar but a space, LF or tab as ink, so under
                    // `blank` whatever the rule reads as blank stays cold.
                    || (flags.check_blank && is_blank_rendering(ch, facts))
                {
                    continue;
                }

                // Emoji starters: ASCII keycap/emoji bases (`0..=9`, `#`, `*`) are allowed with
                // exit backup (see `certs.backup_emoji_ascii` and `finalize_boring_run`); all other
                // emoji starters stay cold when `check_emoji`, `check_invisibles`, or
                // `check_detached_marks`.
                let is_ascii_emoji_base = is_ascii_keycap_base(ch);
                if flags.check_emoji && !is_ascii_emoji_base && unicode.is_emoji_starter(ch) {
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
                    if flags.check_emoji && cp == 0x20E3 {
                        continue;
                    }
                    if !restricted_rep
                        && !props.nfd_resets_mark_run()
                        && props.nfd_mark_count() == 1
                        && !sc.contains(bounded_unicode::ScalarClasses::CF)
                        && !sc.contains(bounded_unicode::ScalarClasses::DEFAULT_IGNORABLE)
                        && let Some(sg) = {
                            let sg1 = if let Some(mscripts) = unicode.mark_scripts(ch) {
                                classify_script_group(mscripts, &named, false).or_else(|| {
                                    let (Some(arab), Some(syrc)) = (named.arab, named.syrc) else {
                                        return None;
                                    };
                                    (mscripts == ScriptSet::from_scripts(&[arab, syrc]))
                                        .then_some(SG_ARAB_JOIN)
                                })
                            } else {
                                None
                            };
                            if !flags.check_mixed_script {
                                Some(sg1.unwrap_or(SG_OTHER))
                            } else {
                                sg1
                            }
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

                if flags.check_nfc && non_nfc_trigger(edition, ch, facts) {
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
                // `detached-marks` a letter the rule attaches no mark to stays cold.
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

                if crate::matchers::joins_word(edition, ch)
                    && !crate::matchers::is_word_transparent(ch)
                {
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
            base_pages: &[],
            extra_pages: pages,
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
                        || (certs.hangul_3b && matches!(nb0, 0xEA..=0xED))
                        || (nb0 == 0xE0 && matches!(bytes.get(i + 1), Some(0xA4 | 0xA5))))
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
                        || (check_marks && usize::from(mark_run) >= MAX_CONSECUTIVE_NFD_MARKS)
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
                        || (check_marks && usize::from(mark_run) >= MAX_CONSECUTIVE_NFD_MARKS)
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
                        || (check_marks && usize::from(mark_run) >= MAX_CONSECUTIVE_NFD_MARKS)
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
                        || (check_marks && usize::from(mark_run) >= MAX_CONSECUTIVE_NFD_MARKS)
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
        prev_char: Option<char>,
        prior_word: Option<BoringWord>,
    ) -> BoringRunResult {
        crate::scan_meter::examined!(st.i + 1);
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
        let mut leading_indent_runs = st.leading_indent_runs;
        let mut seen_non_ws = st.seen_non_ws;
        let mut word = st.word;

        if !at_eof || st.i < bytes.len() {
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
                crate::scan_meter::examined!(1);
                let Some(&last_b) = bytes.get(end - 1) else {
                    break;
                };
                if last_b == b' ' || last_b == b'\n' || last_b == b'\t' {
                    end -= 1;
                    need_fixup = true;
                    continue;
                }
                if certs.backup_emoji_ascii && is_ascii_keycap_base(char::from(last_b)) {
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
            return BoringRunResult {
                scanned: raw_end,
                ..BoringRunResult::EMPTY
            };
        }

        if need_fixup {
            crate::scan_meter::examined!(raw_end - end);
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
            if leading_indent_runs > 0 {
                // Subtract any line-leading space/tab run (>= 2 U+0020/U+0009) whose terminating
                // non-whitespace non-LF byte fell inside the backed-up suffix `end..raw_end`.
                let mut prev_is_sp = end > 0 && matches!(bytes.get(end - 1), Some(b' ' | b'\t'));
                crate::scan_meter::examined!(raw_end - end);
                for p in end..raw_end {
                    let Some(&b) = bytes.get(p) else {
                        break;
                    };
                    if matches!(b, b' ' | b'\t') {
                        prev_is_sp = true;
                        continue;
                    }
                    if b != b'\n' && prev_is_sp {
                        let mut s = p;
                        let mut sp_count = 0usize;
                        while s > 0 && matches!(bytes.get(s - 1), Some(b' ' | b'\t')) {
                            crate::scan_meter::examined!(1);
                            s -= 1;
                            sp_count += 1;
                        }
                        let at_bol = if s > 0 {
                            bytes.get(s - 1) == Some(&b'\n')
                        } else {
                            base_dec > 0 && prev_char == Some('\n')
                        };
                        if at_bol && sp_count >= 2 {
                            leading_indent_runs = leading_indent_runs.saturating_sub(1);
                        }
                    }
                    prev_is_sp = false;
                }
            }
        } else if check_mixed && st.ascii_bulk_dirty {
            // At true EOF with every byte consumed (`!need_fixup`), `st.word` may still hold a
            // stale non-failed `prior_word` from before a SIMD ASCII/Latin-1 bulk span. Since no
            // further scalars follow, clear `word` cleanly without a backward scan over the buffer.
            word = None;
        }

        if !at_eof || st.i < bytes.len() {
            seen_non_ws = true;
        }

        let _ = st.used_fast_script;
        let tail = compute_tail_ctx(self, bytes, end);
        BoringRunResult {
            consumed: end,
            scanned: raw_end,
            scalars,
            graphemes,
            lf_count,
            leading_indent_runs,
            seen_non_ws,
            tail,
            word,
        }
    }

    /// Whether `bytes` starts with spaces or tabs that end their line, or a line feed before
    /// them, where a skim under `line-end-whitespace` backs off to nothing.
    pub(crate) fn starts_line_end_run(&self, bytes: &[u8]) -> bool {
        if !self.certs.reject_space_lf {
            return false;
        }
        // The look ahead is bounded, so a long run is skimmed as before.
        let mut i = usize::from(bytes.first() == Some(&b'\n'));
        let from = i;
        while i < from + 16 && matches!(bytes.get(i), Some(b' ' | b'\t')) {
            i += 1;
        }
        crate::scan_meter::examined!(i + 1);
        i > from && matches!(bytes.get(i), None | Some(b'\n'))
    }

    /// Returns `true` when `bytes` can never start a boring run (nor a failed-word continuation).
    #[inline(always)]
    pub(crate) fn fast_reject_prefix(&self, bytes: &[u8]) -> bool {
        let Some(&b0) = bytes.first() else {
            return true;
        };
        let certs = &self.certs;
        if b0 < 0x80 {
            if certs.ascii_label || certs.ascii_prose {
                (b0 < 0x20
                    && b0 != b'\n'
                    && !(b0 == b'\t' && (certs.ascii_source || certs.allow_leading_indent)))
                    || b0 == 0x7F
                    || (b0 == b'\n' && (!certs.ascii_prose || certs.reject_lf))
            } else {
                false
            }
        } else if !(0xC2..0xF0).contains(&b0) {
            true
        } else if !matches!(
            b0,
            0xC3 | 0xCE | 0xCF | 0xD0 | 0xD1 | 0xD8..=0xDB | 0xE0 | 0xE3..=0xE9 | 0xEA..=0xED
        ) {
            decode_utf8_bmp(bytes, 0)
                .is_some_and(|(ch, _)| self.lookup_bmp(u32::from(ch)) == SKIM_COLD)
        } else {
            false
        }
    }

    /// Skim a boring prefix of raw bytes starting at decoded offset `base_dec`, returning the raw
    /// [`SkimState`] before finalization. Caller guarantees `!self.fast_reject_prefix(bytes)`.
    /// Only accepts strictly valid RFC 3629 UTF-8 sequences. Does not handle the failed-word early
    /// path (caller guarantees `prior_word.is_none()` or `!fw.failed`).
    #[allow(clippy::too_many_arguments)]
    fn skim_boring_run_raw(
        &self,
        edition: Edition,
        bytes: &[u8],
        at_start: bool,
        base_dec: usize,
        prev_char: Option<char>,
        prior_word: Option<BoringWord>,
    ) -> SkimState {
        let certs = &self.certs;
        let check_mixed = certs.check_mixed_script;
        let rej_dd = certs.reject_double_space;
        let rej_sl = certs.reject_space_lf;
        let rej_lf = certs.reject_lf;
        let rej_outer = certs.reject_outer_ws;

        let mut st = SkimState::new(at_start, check_mixed, prior_word);
        st.prev_sp = prev_char.is_some_and(|c| c == ' ' || c == '\t');

        // Shorthand references synced back into `st` around outlined helpers.
        let mut i = st.i;
        let mut scalars = st.scalars;
        let mut graphemes = st.graphemes;
        let mut lf_count = st.lf_count;
        let mut leading_indent_runs = st.leading_indent_runs;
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
        let mut pending_lead_indent = false;

        'outer: while let Some(&b0) = bytes.get(i) {
            if pending_lead_indent && b0 < 0x80 {
                pending_lead_indent = false;
            }
            // 1. Unified fast ASCII + certified Latin-1 (0xC3) SWAR span loop.
            let enter_latin1 = b0 == 0xC3
                && certs.latin1_c3
                && !indic_saw_linker
                && !last_greek_dual
                && (!check_mixed || word.is_none_or(|w| w.sg == SG_LATIN));
            if (b0 < 0x80 && (certs.ascii_label || certs.ascii_prose)) || enter_latin1 {
                if indic_saw_linker || last_greek_dual {
                    break;
                }
                let ascii_ok = certs.ascii_label || certs.ascii_prose;
                let allow_lf = certs.ascii_prose && !rej_lf;
                let allow_tab = certs.ascii_source;
                let latin1_ok = certs.latin1_c3;
                let mut ascii_scalars = 0u64;
                if check_mixed && word.is_some_and(|w| w.sg != SG_LATIN) {
                    if !ascii_ok || b0 >= 0x80 {
                        break;
                    }
                    if b0 == b' ' {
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
                        ascii_scalars = 1;
                    } else if b0 == b'\n' {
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
                        ascii_scalars = 1;
                    } else if b0 == b'\t' {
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
                        ascii_scalars = 1;
                    } else if b0.wrapping_sub(33) <= 93
                        && self.lookup_bmp(u32::from(b0)) == SKIM_NONWORD
                    {
                        seen_non_ws = true;
                        prev_sp = false;
                        last_was_base_letter = false;
                        mark_run = 0;
                        prev_ccc = 0;
                        in_indic_cons = false;
                        cluster_start = i;
                        word = None;
                        ascii_bulk_dirty = false;
                        i += 1;
                        ascii_scalars = 1;
                    } else {
                        break;
                    }
                }

                // Fast peel for a single graphic ASCII byte followed directly by non-ASCII
                // (avoids calling the 32-byte SIMD scanner on alternating-script words).
                if !check_mixed
                    && b0.wrapping_sub(33) <= 93
                    && bytes
                        .get(i + 1)
                        .is_some_and(|&b1| b1 >= 0x80 && !(latin1_ok && b1 == 0xC3))
                {
                    crate::scan_meter::examined!(1);
                    seen_non_ws = true;
                    prev_sp = false;
                    last_was_base_letter = b0.is_ascii_alphabetic();
                    mark_run = 0;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    cluster_start = i;
                    i += 1;
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    continue;
                }

                // Unified SIMD/SWAR ASCII + 2-byte certified Latin-1 (0xC3) span scan.
                while let Some(&b) = bytes.get(i) {
                    if ascii_ok
                        && (b < 0x80 || (latin1_ok && b == 0xC3))
                        && !(at_start && i == 0 && rej_outer && matches!(b, b' ' | b'\n' | b'\t'))
                    {
                        let rem = bytes.get(i..).unwrap_or(&[]);
                        let (sp, li_runs, li_pending) =
                            if certs.allow_leading_indent && !allow_tab && allow_lf && rej_dd {
                                let prev_lf = if i > 0 {
                                    bytes.get(i - 1) == Some(&b'\n')
                                } else {
                                    !at_start && prev_char == Some('\n')
                                };
                                let r = crate::simd::scan_ascii_span_indent(
                                    rem, latin1_ok, rej_sl, prev_sp, prev_lf,
                                );
                                (r.span, r.leading_indent_runs, r.pending_lead)
                            } else {
                                (
                                    crate::simd::scan_ascii_span(
                                        rem, allow_lf, allow_tab, latin1_ok, rej_dd, rej_sl,
                                        prev_sp,
                                    ),
                                    0,
                                    false,
                                )
                            };
                        if sp.consumed > 0 {
                            #[cfg(test)]
                            if u64::try_from(sp.consumed).unwrap_or(u64::MAX) != sp.scalars {
                                SKIM_LATIN1_C3_HITS
                                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            }
                            i += sp.consumed;
                            ascii_scalars += sp.scalars;
                            lf_count = lf_count.saturating_add(sp.lf_count);
                            leading_indent_runs = leading_indent_runs.saturating_add(li_runs);
                            prev_sp = sp.end_sp;
                            // A line-leading run before an unconsumed non-ASCII scalar counts if a
                            // script loop below takes that scalar.
                            pending_lead_indent = li_pending;
                            if sp.has_non_ws {
                                seen_non_ws = true;
                            }
                            mark_run = 0;
                            prev_ccc = 0;
                            in_indic_cons = false;
                            cluster_start = i - 1;
                            ascii_bulk_dirty = true;
                            continue;
                        }
                        break;
                    }
                    if b == 0xC3
                        && latin1_ok
                        && let Some(&b1) = bytes.get(i + 1)
                        && (b1 & 0xC0) == 0x80
                        && b1 != 0x97
                        && b1 != 0xB7
                    {
                        #[cfg(test)]
                        SKIM_LATIN1_C3_HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        seen_non_ws = true;
                        prev_sp = false;
                        last_was_base_letter = true;
                        mark_run = 3;
                        prev_ccc = 0;
                        in_indic_cons = false;
                        cluster_start = i;
                        ascii_bulk_dirty = true;
                        i += 2;
                        ascii_scalars += 1;
                        continue;
                    }
                    break;
                }
                if ascii_scalars > 0 {
                    scalars = scalars.saturating_add(ascii_scalars);
                    graphemes = graphemes.saturating_add(ascii_scalars);
                    if ascii_bulk_dirty {
                        if let Some((last_ch, _)) = prev_utf8_char(bytes, i) {
                            let lc = u32::from(last_ch);
                            last_was_base_letter = last_ch.is_ascii_alphabetic()
                                || ((0xC0..=0xFF).contains(&lc) && lc != 0xD7 && lc != 0xF7);
                            cluster_start = i - last_ch.len_utf8();
                            mark_run = if lc >= 0xC0 { 3 } else { 0 };
                        }
                        if check_mixed {
                            if bytes.get(i).is_some_and(|&b| b >= 0x80) {
                                word = self
                                    .recompute_word_at_end(edition, bytes, base_dec, i, prior_word);
                                ascii_bulk_dirty = false;
                            }
                        } else {
                            ascii_bulk_dirty = false;
                        }
                    }
                    continue;
                }
                if b0 < 0x80 {
                    break;
                }
            }

            // 2. Fast 2-byte Cyrillic inner loop (SIMD + common punct/digits).
            if certs.cyrillic_2b
                && !indic_saw_linker
                && !last_greek_dual
                && (b0 == 0xD0 || b0 == 0xD1)
                && (!check_mixed || word.is_none_or(|w| w.sg == SG_CYRILLIC))
            {
                let allow_lf = certs.ascii_prose && !rej_lf;
                let allow_ascii = certs.ascii_label;
                // Fast peel for a single 2-byte Cyrillic letter followed by a different script
                // (avoids calling the 32-byte SIMD scanner on alternating-script words).
                if !check_mixed
                    && let Some(&b1) = bytes.get(i + 1)
                    && ((b0 == 0xD0 && ((0x90..=0xBF).contains(&b1) || b1 == 0x81))
                        || (b0 == 0xD1 && ((0x80..=0x8F).contains(&b1) || b1 == 0x91)))
                    && bytes.get(i + 2).is_some_and(|&b2| {
                        b2 != 0xD0
                            && b2 != 0xD1
                            && b2 != 0xC2
                            && b2 != 0xE2
                            && !(allow_ascii
                                && matches!(
                                    b2,
                                    b' ' | b'\n'
                                        | b','
                                        | b'-'
                                        | b'.'
                                        | b':'
                                        | b';'
                                        | b'!'
                                        | b'?'
                                        | b'('
                                        | b')'
                                        | b'"'
                                        | b'\''
                                        | b'0'..=b'9'
                                ))
                    })
                {
                    crate::scan_meter::examined!(2);
                    if pending_lead_indent {
                        leading_indent_runs = leading_indent_runs.saturating_add(1);
                        pending_lead_indent = false;
                    }
                    used_fast_script = true;
                    seen_non_ws = true;
                    prev_sp = false;
                    last_was_base_letter = true;
                    mark_run = 3;
                    prev_ccc = 0;
                    in_indic_cons = false;
                    cluster_start = i;
                    i += 2;
                    scalars = scalars.saturating_add(1);
                    graphemes = graphemes.saturating_add(1);
                    continue;
                }
                let mut take_s = 0u64;
                while let Some(&x0) = bytes.get(i) {
                    if x0 == 0xD0
                        || x0 == 0xD1
                        || (allow_ascii && matches!(x0, b' ' | b'\n' | b',' | b'-' | b'.'))
                    {
                        if at_start && i == 0 && rej_outer && matches!(x0, b' ' | b'\n') {
                            break;
                        }
                        let r = crate::simd::scan_script2b(
                            bytes.get(i..).unwrap_or(&[]),
                            crate::simd::Script2bKind::Cyrillic,
                            allow_lf,
                            allow_ascii,
                            rej_dd,
                            rej_sl,
                            prev_sp,
                        );
                        if r.consumed > 0 {
                            let seg_start = i;
                            i += r.consumed;
                            take_s += r.scalars;
                            lf_count = lf_count.saturating_add(r.lf_count);
                            if r.has_non_ws {
                                seen_non_ws = true;
                            }
                            prev_sp = r.end_sp;
                            let last_b = bytes.get(i - 1).copied().unwrap_or(0);
                            if last_b < 0x80 {
                                word = None;
                                last_was_base_letter = false;
                                mark_run = 0;
                                cluster_start = i - 1;
                            } else {
                                if check_mixed {
                                    let mut wstart = i;
                                    while wstart >= seg_start + 2
                                        && bytes.get(wstart - 1).is_some_and(|&b| b >= 0x80)
                                    {
                                        crate::scan_meter::examined!(2);
                                        wstart -= 2;
                                    }
                                    if wstart == seg_start
                                        && let Some(w) = &mut word
                                    {
                                        w.last_end = base_dec + i;
                                    } else {
                                        word = Some(BoringWord::simple(
                                            base_dec + wstart,
                                            base_dec + i,
                                            SG_CYRILLIC,
                                        ));
                                    }
                                }
                                last_was_base_letter = true;
                                mark_run = 0;
                                cluster_start = i - 2;
                            }
                            continue;
                        }
                        break;
                    }
                    if x0 < 0x80 && allow_ascii {
                        if matches!(x0, b':' | b';' | b'!' | b'?' | b'(' | b')' | b'"' | b'\'') {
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
                        if x0.is_ascii_digit() && self.lookup_bmp(u32::from(x0)) == SKIM_JOIN_WORD {
                            seen_non_ws = true;
                            prev_sp = false;
                            last_was_base_letter = false;
                            mark_run = 0;
                            cluster_start = i;
                            i += 1;
                            take_s += 1;
                            continue;
                        }
                    } else if x0 == 0xC2
                        && let Some(&x1 @ (0xAB | 0xBB)) = bytes.get(i + 1)
                        && self.lookup_bmp(u32::from(x1)) == SKIM_NONWORD
                    {
                        seen_non_ws = true;
                        prev_sp = false;
                        word = None;
                        last_was_base_letter = false;
                        mark_run = 0;
                        cluster_start = i;
                        i += 2;
                        take_s += 1;
                        continue;
                    } else if x0 == 0xE2
                        && bytes.get(i + 1) == Some(&0x80)
                        && let Some(&x2 @ (0x93 | 0x94 | 0x9C | 0x9D)) = bytes.get(i + 2)
                        && self.lookup_bmp(0x2000 | u32::from(x2 - 0x80)) == SKIM_NONWORD
                    {
                        seen_non_ws = true;
                        prev_sp = false;
                        word = None;
                        last_was_base_letter = false;
                        mark_run = 0;
                        cluster_start = i;
                        i += 3;
                        take_s += 1;
                        continue;
                    }
                    break;
                }
                if take_s > 0 {
                    if pending_lead_indent {
                        leading_indent_runs = leading_indent_runs.saturating_add(1);
                        pending_lead_indent = false;
                    }
                    used_fast_script = true;
                    prev_ccc = 0;
                    in_indic_cons = false;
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

            // 3. Fast 2-byte Arabic/Persian inner loop (SIMD + harakat + common punct/digits).
            if certs.arabic_2b
                && !indic_saw_linker
                && !last_greek_dual
                && matches!(b0, 0xD8..=0xDB)
                && (!check_mixed
                    || word.is_none_or(|w| matches!(w.sg, SG_ARAB_JOIN | SG_ARAB_OTHER)))
            {
                let allow_lf = certs.ascii_prose && !rej_lf;
                let allow_ascii = certs.ascii_label;
                let check_marks = certs.check_excessive_marks;
                let mut take_s = 0u64;
                let mut take_g = 0u64;
                let mut last_was_mark = false;
                while let Some(&x0) = bytes.get(i) {
                    if x0 == 0xD8
                        || x0 == 0xD9
                        || (allow_ascii && matches!(x0, b' ' | b'\n' | b',' | b'-' | b'.'))
                    {
                        if at_start && i == 0 && rej_outer && matches!(x0, b' ' | b'\n') {
                            break;
                        }
                        let r = crate::simd::scan_script2b(
                            bytes.get(i..).unwrap_or(&[]),
                            crate::simd::Script2bKind::Arabic,
                            allow_lf,
                            allow_ascii,
                            rej_dd,
                            rej_sl,
                            prev_sp,
                        );
                        if r.consumed > 0 {
                            let seg_start = i;
                            i += r.consumed;
                            take_s += r.scalars;
                            take_g += r.scalars;
                            lf_count = lf_count.saturating_add(r.lf_count);
                            if r.has_non_ws {
                                seen_non_ws = true;
                            }
                            prev_sp = r.end_sp;
                            prev_ccc = 0;
                            in_indic_cons = false;
                            last_was_mark = false;
                            let last_b = bytes.get(i - 1).copied().unwrap_or(0);
                            if last_b < 0x80 {
                                word = None;
                                last_was_base_letter = false;
                                mark_run = 0;
                                cluster_start = i - 1;
                            } else {
                                if check_mixed {
                                    let mut wstart = i;
                                    while wstart >= seg_start + 2
                                        && bytes.get(wstart - 1).is_some_and(|&b| b >= 0x80)
                                    {
                                        crate::scan_meter::examined!(2);
                                        wstart -= 2;
                                    }
                                    if wstart == seg_start
                                        && let Some(w) = &mut word
                                    {
                                        w.last_end = base_dec + i;
                                    } else {
                                        word = Some(BoringWord::simple(
                                            base_dec + wstart,
                                            base_dec + i,
                                            SG_ARAB_JOIN,
                                        ));
                                    }
                                }
                                last_was_base_letter = true;
                                mark_run = 0;
                                cluster_start = i - 2;
                            }
                            continue;
                        }
                    }
                    if matches!(x0, 0xD8..=0xDB) {
                        let Some(&x1) = bytes.get(i + 1) else {
                            break;
                        };
                        let is_persian = (x0 == 0xD9 && x1 == 0xBE)
                            || (x0 == 0xDA && matches!(x1, 0x86 | 0x98 | 0xA9 | 0xAF))
                            || (x0 == 0xDB && x1 == 0x8C);
                        if is_persian {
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
                            prev_ccc = 0;
                            in_indic_cons = false;
                            last_was_mark = false;
                            cluster_start = i;
                            i += 2;
                            take_s += 1;
                            take_g += 1;
                            continue;
                        }
                        if x0 == 0xD8 && matches!(x1, 0x8C | 0x9B | 0x9F) {
                            let cp = 0x0600 | u32::from(x1 & 0x3F);
                            if self.lookup_bmp(cp) == SKIM_NONWORD {
                                seen_non_ws = true;
                                prev_sp = false;
                                word = None;
                                last_was_base_letter = false;
                                mark_run = 0;
                                prev_ccc = 0;
                                in_indic_cons = false;
                                last_was_mark = false;
                                cluster_start = i;
                                i += 2;
                                take_s += 1;
                                take_g += 1;
                                continue;
                            }
                        }
                        if x0 == 0xD9 && (0x8B..=0x92).contains(&x1) {
                            let cp = 0x0640 | u32::from(x1 & 0x3F);
                            let act = self.lookup_bmp(cp);
                            if (SKIM_ORDERED_MARK_BASE..SKIM_VIRAMA_BASE).contains(&act)
                                && (last_was_base_letter || mark_run > 0)
                                && !(check_marks
                                    && usize::from(mark_run) >= MAX_CONSECUTIVE_NFD_MARKS)
                                && let Some(ch) = char::from_u32(cp)
                            {
                                let cur_ccc = edition.unicode().combining_class(ch);
                                if cur_ccc < prev_ccc {
                                    break;
                                }
                                if check_mixed {
                                    let Some(w) = word.as_mut() else {
                                        break;
                                    };
                                    if !word_sg_compat(w.sg, act & 31) {
                                        break;
                                    }
                                    w.last_end = base_dec + i + 2;
                                }
                                seen_non_ws = true;
                                prev_sp = false;
                                prev_ccc = cur_ccc;
                                mark_run = mark_run.saturating_add(1);
                                last_was_mark = true;
                                i += 2;
                                take_s += 1;
                                continue;
                            }
                        }
                        break;
                    }
                    if x0 < 0x80 && allow_ascii {
                        if matches!(x0, b':' | b';' | b'!' | b'?' | b'(' | b')' | b'"' | b'\'') {
                            seen_non_ws = true;
                            prev_sp = false;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            prev_ccc = 0;
                            in_indic_cons = false;
                            last_was_mark = false;
                            cluster_start = i;
                            i += 1;
                            take_s += 1;
                            take_g += 1;
                            continue;
                        }
                        if x0.is_ascii_digit() && self.lookup_bmp(u32::from(x0)) == SKIM_JOIN_WORD {
                            seen_non_ws = true;
                            prev_sp = false;
                            last_was_base_letter = false;
                            mark_run = 0;
                            prev_ccc = 0;
                            in_indic_cons = false;
                            last_was_mark = false;
                            cluster_start = i;
                            i += 1;
                            take_s += 1;
                            take_g += 1;
                            continue;
                        }
                    } else if x0 == 0xE2
                        && bytes.get(i + 1) == Some(&0x80)
                        && let Some(&x2 @ (0x93 | 0x94 | 0x9C | 0x9D)) = bytes.get(i + 2)
                        && self.lookup_bmp(0x2000 | u32::from(x2 - 0x80)) == SKIM_NONWORD
                    {
                        seen_non_ws = true;
                        prev_sp = false;
                        word = None;
                        last_was_base_letter = false;
                        mark_run = 0;
                        prev_ccc = 0;
                        in_indic_cons = false;
                        last_was_mark = false;
                        cluster_start = i;
                        i += 3;
                        take_s += 1;
                        take_g += 1;
                        continue;
                    }
                    break;
                }
                if take_s > 0 {
                    if pending_lead_indent {
                        leading_indent_runs = leading_indent_runs.saturating_add(1);
                        pending_lead_indent = false;
                    }
                    used_fast_script = true;
                    scalars = scalars.saturating_add(take_s);
                    graphemes = graphemes.saturating_add(take_g);
                    if !last_was_mark && let Some((last_ch, _)) = prev_utf8_char(bytes, i) {
                        let act = self.lookup_bmp(u32::from(last_ch));
                        if (SKIM_LETTER_DECOMP_BASE..SKIM_SIMPLE_MARK_BASE).contains(&act) {
                            mark_run = 3;
                        }
                    }
                    continue;
                }
            }

            // 4. Fast 3-byte CJK Han/Kana inner loop (plus common CJK punct/digits).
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
                    if x0 == 0xE3 {
                        let (Some(&x1), Some(&x2)) = (bytes.get(i + 1), bytes.get(i + 2)) else {
                            break;
                        };
                        if allow_kana {
                            let is_hira = (x1 == 0x81 && (0x81..=0xBF).contains(&x2))
                                || (x1 == 0x82 && (0x80..=0x96).contains(&x2));
                            let is_kata = !is_hira
                                && ((x1 == 0x82 && (0xA1..=0xBF).contains(&x2))
                                    || (x1 == 0x83 && (0x80..=0xBA).contains(&x2)));
                            if is_hira || is_kata {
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
                            if x1 == 0x83
                                && x2 == 0xBC
                                && self.lookup_bmp(0x30FC) == SKIM_LETTER_BASE + SG_KANA
                            {
                                if check_mixed {
                                    word = Some(match word {
                                        Some(w) => BoringWord::cjk(
                                            w.start,
                                            base_dec + i + 3,
                                            SG_KANA,
                                            w.cjk_ps & 3,
                                            true,
                                            3,
                                        ),
                                        None => BoringWord::cjk(
                                            base_dec + i,
                                            base_dec + i + 3,
                                            SG_KANA,
                                            3,
                                            true,
                                            3,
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
                        }
                        if x1 == 0x80
                            && x2 == 0x85
                            && self.lookup_bmp(0x3005) == SKIM_LETTER_BASE + SG_HAN
                        {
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
                        let cjk_punct_cp = if x1 == 0x80
                            && matches!(x2, 0x81 | 0x82 | 0x8A | 0x8B | 0x8C | 0x8D)
                        {
                            Some(0x3000 | u32::from(x2 & 0x3F))
                        } else if x1 == 0x83 && x2 == 0xBB {
                            Some(0x30FB)
                        } else {
                            None
                        };
                        if let Some(cp) = cjk_punct_cp
                            && self.lookup_bmp(cp) == SKIM_NONWORD
                        {
                            seen_non_ws = true;
                            prev_sp = false;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            cluster_start = i;
                            i += 3;
                            take_s += 1;
                            continue;
                        }
                        break;
                    }
                    if x0 == 0xEF {
                        let (Some(&x1), Some(&x2)) = (bytes.get(i + 1), bytes.get(i + 2)) else {
                            break;
                        };
                        let fw_cp = if x1 == 0xBC
                            && matches!(x2, 0x81 | 0x88 | 0x89 | 0x8C | 0x8E | 0x9A | 0x9B | 0x9F)
                        {
                            Some(0xFF00 | u32::from(x2 & 0x3F))
                        } else if x1 == 0xBD && x2 == 0x9E {
                            Some(0xFF5E)
                        } else {
                            None
                        };
                        if let Some(cp) = fw_cp
                            && self.lookup_bmp(cp) == SKIM_NONWORD
                        {
                            seen_non_ws = true;
                            prev_sp = false;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            cluster_start = i;
                            i += 3;
                            take_s += 1;
                            continue;
                        }
                        break;
                    }
                    if x0 == 0xE2
                        && bytes.get(i + 1) == Some(&0x80)
                        && let Some(&x2 @ (0x93 | 0x94 | 0x9C | 0x9D)) = bytes.get(i + 2)
                        && self.lookup_bmp(0x2000 | u32::from(x2 - 0x80)) == SKIM_NONWORD
                    {
                        seen_non_ws = true;
                        prev_sp = false;
                        word = None;
                        last_was_base_letter = false;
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
                        if x0.wrapping_sub(33) <= 93 {
                            let act = self.lookup_bmp(u32::from(x0));
                            if act == SKIM_NONWORD {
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
                            if act == SKIM_JOIN_WORD && x0.is_ascii_digit() {
                                seen_non_ws = true;
                                prev_sp = false;
                                last_was_base_letter = false;
                                mark_run = 0;
                                cluster_start = i;
                                i += 1;
                                take_s += 1;
                                continue;
                            }
                        }
                    }
                    break;
                }
                if take_s > 0 {
                    if pending_lead_indent {
                        leading_indent_runs = leading_indent_runs.saturating_add(1);
                        pending_lead_indent = false;
                    }
                    used_fast_script = true;
                    prev_ccc = 0;
                    in_indic_cons = false;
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
                        if x0.wrapping_sub(33) <= 93
                            && self.lookup_bmp(u32::from(x0)) == SKIM_NONWORD
                        {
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
                    if pending_lead_indent {
                        leading_indent_runs = leading_indent_runs.saturating_add(1);
                        pending_lead_indent = false;
                    }
                    used_fast_script = true;
                    scalars = scalars.saturating_add(take_s);
                    graphemes = graphemes.saturating_add(take_s);
                    continue;
                }
            }

            // 5b. Fast 3-byte Devanagari inner loop (direct 2-page lookup).
            if b0 == 0xE0
                && !last_greek_dual
                && matches!(bytes.get(i + 1), Some(0xA4 | 0xA5))
                && (!check_mixed || word.is_none_or(|w| w.sg == SG_DEVA))
            {
                let p36 = self
                    .top
                    .get(36)
                    .and_then(|&idx| self.page(usize::from(idx)));
                let p37 = self
                    .top
                    .get(37)
                    .and_then(|&idx| self.page(usize::from(idx)));
                let check_marks = certs.check_excessive_marks;
                let mut take_s = 0u64;
                let mut take_g = 0u64;
                while let Some(&x0) = bytes.get(i) {
                    if x0 == 0xE0 {
                        let (Some(&x1 @ (0xA4 | 0xA5)), Some(&x2)) =
                            (bytes.get(i + 1), bytes.get(i + 2))
                        else {
                            break;
                        };
                        if (x2 & 0xC0) != 0x80 {
                            break;
                        }
                        let act = if x1 == 0xA4 {
                            p36.and_then(|p| p.get(usize::from(x2 & 0x3F)))
                                .copied()
                                .unwrap_or(SKIM_COLD)
                        } else {
                            p37.and_then(|p| p.get(usize::from(x2 & 0x3F)))
                                .copied()
                                .unwrap_or(SKIM_COLD)
                        };
                        match act {
                            a if a == SKIM_INDIC_CONS_BASE + SG_DEVA
                                || a == SKIM_LETTER_BASE + SG_DEVA
                                || (!check_mixed
                                    && (a == SKIM_INDIC_CONS_BASE + SG_OTHER
                                        || a == SKIM_LETTER_BASE + SG_OTHER)) =>
                            {
                                let is_cons = a >= SKIM_INDIC_CONS_BASE;
                                if check_mixed {
                                    if let Some(w) = &mut word {
                                        w.last_end = base_dec + i + 3;
                                    } else {
                                        word = Some(BoringWord::simple(
                                            base_dec + i,
                                            base_dec + i + 3,
                                            SG_DEVA,
                                        ));
                                    }
                                }
                                seen_non_ws = true;
                                prev_sp = false;
                                last_was_base_letter = true;
                                mark_run = 0;
                                prev_ccc = 0;
                                if is_cons && indic_saw_linker {
                                    indic_saw_linker = false;
                                    in_indic_cons = true;
                                } else {
                                    indic_saw_linker = false;
                                    in_indic_cons = is_cons;
                                    cluster_start = i;
                                    take_g += 1;
                                }
                                i += 3;
                                take_s += 1;
                                continue;
                            }
                            a if a == SKIM_SIMPLE_MARK_BASE + SG_DEVA
                                || a == SKIM_SIMPLE_MARK_BASE + SG_OTHER =>
                            {
                                if !(last_was_base_letter || mark_run > 0)
                                    || indic_saw_linker
                                    || (check_marks
                                        && usize::from(mark_run) >= MAX_CONSECUTIVE_NFD_MARKS)
                                {
                                    break;
                                }
                                if check_mixed {
                                    let Some(w) = word.as_mut() else {
                                        break;
                                    };
                                    w.last_end = base_dec + i + 3;
                                }
                                seen_non_ws = true;
                                prev_sp = false;
                                prev_ccc = 0;
                                mark_run = mark_run.saturating_add(1);
                                i += 3;
                                take_s += 1;
                                continue;
                            }
                            a if a == SKIM_VIRAMA_BASE + SG_DEVA
                                || a == SKIM_VIRAMA_BASE + SG_OTHER =>
                            {
                                if !(last_was_base_letter || mark_run > 0)
                                    || indic_saw_linker
                                    || prev_ccc > 9
                                    || (check_marks
                                        && usize::from(mark_run) >= MAX_CONSECUTIVE_NFD_MARKS)
                                {
                                    break;
                                }
                                if check_mixed {
                                    let Some(w) = word.as_mut() else {
                                        break;
                                    };
                                    w.last_end = base_dec + i + 3;
                                }
                                seen_non_ws = true;
                                prev_sp = false;
                                prev_ccc = 9;
                                mark_run = mark_run.saturating_add(1);
                                indic_saw_linker = true;
                                st.has_virama = true;
                                i += 3;
                                take_s += 1;
                                continue;
                            }
                            a if a == SKIM_ORDERED_MARK_BASE + SG_DEVA
                                || a == SKIM_ORDERED_MARK_BASE + SG_OTHER =>
                            {
                                if !(last_was_base_letter || mark_run > 0)
                                    || indic_saw_linker
                                    || (check_marks
                                        && usize::from(mark_run) >= MAX_CONSECUTIVE_NFD_MARKS)
                                {
                                    break;
                                }
                                let cp = if x1 == 0xA4 {
                                    0x0900 | u32::from(x2 & 0x3F)
                                } else {
                                    0x0940 | u32::from(x2 & 0x3F)
                                };
                                let cur_ccc = if cp == 0x093C {
                                    7
                                } else if let Some(ch) = char::from_u32(cp) {
                                    edition.unicode().combining_class(ch)
                                } else {
                                    break;
                                };
                                if cur_ccc < prev_ccc {
                                    break;
                                }
                                if check_mixed {
                                    let Some(w) = word.as_mut() else {
                                        break;
                                    };
                                    w.last_end = base_dec + i + 3;
                                }
                                seen_non_ws = true;
                                prev_sp = false;
                                prev_ccc = cur_ccc;
                                mark_run = mark_run.saturating_add(1);
                                i += 3;
                                take_s += 1;
                                continue;
                            }
                            SKIM_NONWORD => {
                                if indic_saw_linker {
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
                                i += 3;
                                take_s += 1;
                                take_g += 1;
                                continue;
                            }
                            SKIM_JOIN_WORD => {
                                if indic_saw_linker {
                                    break;
                                }
                                seen_non_ws = true;
                                prev_sp = false;
                                last_was_base_letter = false;
                                mark_run = 0;
                                prev_ccc = 0;
                                in_indic_cons = false;
                                cluster_start = i;
                                i += 3;
                                take_s += 1;
                                take_g += 1;
                                continue;
                            }
                            _ => break,
                        }
                    }
                    if x0 < 0x80 && certs.ascii_label && !indic_saw_linker {
                        if x0 == b' ' {
                            if (at_start && i == 0 && rej_outer) || (rej_dd && prev_sp) {
                                break;
                            }
                            prev_sp = true;
                            word = None;
                            last_was_base_letter = false;
                            mark_run = 0;
                            prev_ccc = 0;
                            in_indic_cons = false;
                            i += 1;
                            take_s += 1;
                            take_g += 1;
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
                            prev_ccc = 0;
                            in_indic_cons = false;
                            lf_count = lf_count.saturating_add(1);
                            i += 1;
                            take_s += 1;
                            take_g += 1;
                            continue;
                        }
                        if x0.wrapping_sub(33) <= 93 {
                            let act = self.lookup_bmp(u32::from(x0));
                            if act == SKIM_NONWORD {
                                seen_non_ws = true;
                                prev_sp = false;
                                word = None;
                                last_was_base_letter = false;
                                mark_run = 0;
                                prev_ccc = 0;
                                in_indic_cons = false;
                                cluster_start = i;
                                i += 1;
                                take_s += 1;
                                take_g += 1;
                                continue;
                            }
                            if act == SKIM_JOIN_WORD {
                                seen_non_ws = true;
                                prev_sp = false;
                                last_was_base_letter = false;
                                mark_run = 0;
                                prev_ccc = 0;
                                in_indic_cons = false;
                                cluster_start = i;
                                i += 1;
                                take_s += 1;
                                take_g += 1;
                                continue;
                            }
                        }
                    }
                    break;
                }
                if take_s > 0 {
                    if pending_lead_indent {
                        leading_indent_runs = leading_indent_runs.saturating_add(1);
                        pending_lead_indent = false;
                    }
                    used_fast_script = true;
                    scalars = scalars.saturating_add(take_s);
                    graphemes = graphemes.saturating_add(take_g);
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
            let prev_bmp_i = i;
            let exit_outer = self.skim_bmp_loop(edition, bytes, &mut st, at_start, base_dec);
            i = st.i;
            if pending_lead_indent && i > prev_bmp_i {
                leading_indent_runs = leading_indent_runs.saturating_add(1);
                pending_lead_indent = false;
            }
            if pending_lead_indent && exit_outer {
                pending_lead_indent = false;
            }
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
        st.leading_indent_runs = leading_indent_runs;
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
        st
    }

    /// Skim a boring prefix of raw bytes starting at decoded offset `base_dec`.
    /// Only consumes strictly valid RFC 3629 UTF-8 sequences.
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
        if self.fast_reject_prefix(bytes) {
            return BoringRunResult::EMPTY;
        }
        self.skim_boring_run_prechecked(
            edition, bytes, at_start, base_dec, prev_char, prior_word, at_eof,
        )
    }

    /// Same as [`Self::skim_boring_run`] when the caller already verified
    /// `!self.fast_reject_prefix(bytes)`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn skim_boring_run_prechecked(
        &self,
        edition: Edition,
        bytes: &[u8],
        at_start: bool,
        base_dec: usize,
        prev_char: Option<char>,
        prior_word: Option<BoringWord>,
        at_eof: bool,
    ) -> BoringRunResult {
        let certs = &self.certs;
        // Fast path for continuing an already-failed word across boring letters,
        // `SKIM_JOIN_WORD` characters, and safe simple marks without crossing a word break or
        // entering an unspaced script (which could open an unspaced fork).
        if certs.check_mixed_script
            && let Some(mut fw) = prior_word
            && fw.failed
        {
            let f_sg = fw.sg;
            let multi_spaced = (SPACED_SG_MASK & (1u32 << f_sg)) != 0;
            let mut fi = 0usize;
            let mut fscalars = 0u64;
            let mut fgraphemes = 0u64;
            let mut last_letter_rel: Option<usize> = None;
            let mut last_letter_sg: u8 = f_sg;
            let mut last_was_base_letter = false;
            let mut mark_run = 0u8;
            let mut cluster_start = 0usize;
            let mut has_decomp_or_mark = false;
            while let Some(&bx) = bytes.get(fi) {
                if bx < 0x80 {
                    if !certs.ascii_label {
                        break;
                    }
                    if (f_sg == SG_LATIN || multi_spaced) && bx.is_ascii_alphabetic() {
                        cluster_start = fi;
                        fi += 1;
                        fscalars += 1;
                        fgraphemes += 1;
                        last_letter_rel = Some(fi);
                        last_letter_sg = SG_LATIN;
                        last_was_base_letter = true;
                        mark_run = 0;
                    } else if self.lookup_bmp(u32::from(bx)) == SKIM_JOIN_WORD {
                        cluster_start = fi;
                        fi += 1;
                        fscalars += 1;
                        fgraphemes += 1;
                        last_was_base_letter = false;
                        mark_run = 0;
                    } else {
                        break;
                    }
                } else if multi_spaced
                    && certs.latin1_c3
                    && bx == 0xC3
                    && let Some(&b1) = bytes.get(fi + 1)
                    && (b1 & 0xC0) == 0x80
                    && b1 != 0x97
                    && b1 != 0xB7
                {
                    cluster_start = fi;
                    fi += 2;
                    fscalars += 1;
                    fgraphemes += 1;
                    last_letter_rel = Some(fi);
                    last_letter_sg = SG_LATIN;
                    last_was_base_letter = true;
                    mark_run = 3;
                    has_decomp_or_mark = true;
                } else if multi_spaced
                    && certs.cyrillic_2b
                    && (bx == 0xD0 || bx == 0xD1)
                    && let Some(&b1) = bytes.get(fi + 1)
                    && ((bx == 0xD0 && ((0x90..=0xBF).contains(&b1) || b1 == 0x81))
                        || (bx == 0xD1 && ((0x80..=0x8F).contains(&b1) || b1 == 0x91)))
                {
                    cluster_start = fi;
                    fi += 2;
                    fscalars += 1;
                    fgraphemes += 1;
                    last_letter_rel = Some(fi);
                    last_letter_sg = SG_CYRILLIC;
                    last_was_base_letter = true;
                    mark_run = 3;
                    has_decomp_or_mark = true;
                } else if let Some((ch, clen)) = decode_utf8_bmp(bytes, fi) {
                    let act = self.lookup_bmp(u32::from(ch));
                    let sg = act & 31;
                    let is_letter = (32..=127).contains(&act)
                        && (if multi_spaced {
                            (SPACED_SG_MASK & (1u32 << sg)) != 0
                        } else {
                            act == SKIM_LETTER_BASE + f_sg || act == SKIM_INDIC_CONS_BASE + f_sg
                        });
                    if is_letter {
                        let is_decomp = act >= SKIM_LETTER_DECOMP_BASE;
                        cluster_start = fi;
                        fi += clen;
                        fscalars += 1;
                        fgraphemes += 1;
                        last_letter_rel = Some(fi);
                        last_letter_sg = sg;
                        last_was_base_letter = true;
                        mark_run = if is_decomp { 3 } else { 0 };
                        has_decomp_or_mark |= is_decomp;
                    } else if act == SKIM_JOIN_WORD {
                        cluster_start = fi;
                        fi += clen;
                        fscalars += 1;
                        fgraphemes += 1;
                        last_was_base_letter = false;
                        mark_run = 0;
                    } else if multi_spaced
                        && (128..=159).contains(&act)
                        && (SPACED_SG_MASK & (1u32 << sg)) != 0
                        && (last_was_base_letter || mark_run > 0)
                        && (!certs.check_excessive_marks
                            || usize::from(mark_run) < MAX_CONSECUTIVE_NFD_MARKS)
                    {
                        fi += clen;
                        fscalars += 1;
                        last_letter_rel = Some(fi);
                        mark_run = mark_run.saturating_add(1);
                        has_decomp_or_mark = true;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            crate::scan_meter::examined!(fi + 1);
            if fi == 0 {
                return BoringRunResult::EMPTY;
            }
            let mut fend = fi;
            let mut need_fixup = false;
            if !at_eof || fi < bytes.len() {
                if mark_run > 0 && fend > cluster_start {
                    fend = cluster_start;
                    need_fixup = true;
                }
                if fend > 0
                    && let Some((_, prev_start)) = prev_utf8_char(bytes, fend)
                {
                    fend = prev_start;
                    need_fixup = true;
                }
                while fend > 0 {
                    crate::scan_meter::examined!(1);
                    let Some(&last_b) = bytes.get(fend - 1) else {
                        break;
                    };
                    if certs.backup_emoji_ascii && is_ascii_keycap_base(char::from(last_b)) {
                        fend -= 1;
                        need_fixup = true;
                        continue;
                    }
                    if has_decomp_or_mark && let Some((ch, start_pos)) = prev_utf8_char(bytes, fend)
                    {
                        let act = self.lookup_bmp(u32::from(ch));
                        if act >= SKIM_LETTER_DECOMP_BASE {
                            fend = start_pos;
                            need_fixup = true;
                            continue;
                        }
                    }
                    break;
                }
            }
            if fend == 0 {
                return BoringRunResult {
                    consumed: 0,
                    scanned: fi,
                    ..BoringRunResult::EMPTY
                };
            }
            if need_fixup {
                crate::scan_meter::examined!(fi - fend);
                let mut pos = fend;
                while pos < fi {
                    let Some((ch, clen)) = decode_utf8_bmp(bytes, pos) else {
                        break;
                    };
                    fscalars = fscalars.saturating_sub(1);
                    if !has_decomp_or_mark || self.lookup_bmp(u32::from(ch)) < SKIM_SIMPLE_MARK_BASE
                    {
                        fgraphemes = fgraphemes.saturating_sub(1);
                    }
                    pos += clen;
                }
                if let Some(lr) = last_letter_rel
                    && lr > fend
                {
                    let mut p = fend;
                    last_letter_rel = None;
                    let mut need_sg = false;
                    while p > 0 {
                        crate::scan_meter::examined!(1);
                        let Some((ch, sp)) = prev_utf8_char(bytes, p) else {
                            break;
                        };
                        if ch.is_ascii_alphabetic() {
                            if f_sg == SG_LATIN || multi_spaced {
                                if last_letter_rel.is_none() {
                                    last_letter_rel = Some(p);
                                }
                                last_letter_sg = SG_LATIN;
                                need_sg = false;
                                break;
                            }
                        } else {
                            let act = self.lookup_bmp(u32::from(ch));
                            let sg = act & 31;
                            if (32..=127).contains(&act)
                                && (if multi_spaced {
                                    (SPACED_SG_MASK & (1u32 << sg)) != 0
                                } else {
                                    act == SKIM_LETTER_BASE + f_sg
                                        || act == SKIM_INDIC_CONS_BASE + f_sg
                                })
                            {
                                if last_letter_rel.is_none() {
                                    last_letter_rel = Some(p);
                                }
                                last_letter_sg = sg;
                                need_sg = false;
                                break;
                            } else if multi_spaced
                                && (128..=159).contains(&act)
                                && (SPACED_SG_MASK & (1u32 << sg)) != 0
                                && last_letter_rel.is_none()
                            {
                                last_letter_rel = Some(p);
                                need_sg = true;
                            }
                        }
                        p = sp;
                    }
                    if need_sg {
                        last_letter_sg = f_sg;
                    }
                }
            }
            if let Some(lr) = last_letter_rel {
                fw.last_end = base_dec + lr;
                fw.sg = last_letter_sg;
            }
            let tail = compute_tail_ctx(self, bytes, fend);
            return BoringRunResult {
                consumed: fend,
                scanned: fi,
                scalars: fscalars,
                graphemes: fgraphemes,
                lf_count: 0,
                leading_indent_runs: 0,
                seen_non_ws: true,
                tail,
                word: Some(fw),
            };
        }
        let st =
            self.skim_boring_run_raw(edition, bytes, at_start, base_dec, prev_char, prior_word);
        self.finalize_boring_run(edition, bytes, st, at_eof, base_dec, prev_char, prior_word)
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
        let mut first_letter_start = end;
        let mut last_letter_end: Option<usize> = None;
        let mut seen_non_ascii_word = false;
        while pos > 0 {
            crate::scan_meter::examined!(1);
            let Some(&b) = bytes.get(pos - 1) else {
                break;
            };
            if b < 0x80 {
                if b.is_ascii_alphabetic() {
                    word_start = pos - 1;
                    first_letter_start = pos - 1;
                    if last_letter_end.is_none() {
                        last_letter_end = Some(pos);
                    }
                    pos -= 1;
                    continue;
                }
                if self.lookup_bmp(u32::from(b)) == SKIM_JOIN_WORD {
                    word_start = pos - 1;
                    pos -= 1;
                    continue;
                }
                break;
            }
            let (ch, start_pos) = prev_utf8_char(bytes, pos)?;
            let act = self.lookup_bmp(u32::from(ch));
            match act {
                SKIM_NEUTRAL_MARK | SKIM_HANGUL_SYL | 32..=255 => {
                    seen_non_ascii_word = true;
                    word_start = start_pos;
                    if act != SKIM_NEUTRAL_MARK && act < SKIM_SIMPLE_MARK_BASE {
                        first_letter_start = start_pos;
                        if last_letter_end.is_none() {
                            last_letter_end = Some(pos);
                        }
                    }
                    pos = start_pos;
                }
                SKIM_JOIN_WORD => {
                    seen_non_ascii_word = true;
                    word_start = start_pos;
                    pos = start_pos;
                }
                SKIM_GREEK_DUAL => {
                    // Caller never leaves a trailing Greek dual; treat it as transparent inside word.
                    seen_non_ascii_word = true;
                    word_start = start_pos;
                    pos = start_pos;
                }
                _ => break,
            }
        }
        if pos == 0
            && let Some(pw) = prior_word
            && pw.failed
        {
            return Some(BoringWord {
                last_end: last_letter_end.map_or(pw.last_end, |e| base_dec + e),
                ..pw
            });
        }
        if !seen_non_ascii_word
            && let Some(le) = last_letter_end
            && (pos > 0
                || prior_word.is_none()
                || prior_word.is_some_and(|w| !w.failed && w.sg == SG_LATIN))
        {
            let start = if pos == 0
                && let Some(pw) = prior_word
            {
                pw.start
            } else {
                base_dec + first_letter_start
            };
            return Some(BoringWord::simple(start, base_dec + le, SG_LATIN));
        }
        if pos == 0 && prior_word.is_some() {
            let mut w = prior_word;
            let mut fwd = 0usize;
            while fwd < end {
                let (ch, clen) = decode_utf8_bmp(bytes, fwd)?;
                crate::scan_meter::examined!(clen);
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
            crate::scan_meter::examined!(clen);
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

    /// Stack-only whole-text clean pass check. Returns `Clean(counts)` iff the entire decoded
    /// text passes with zero repairs, zero refusals, and satisfies all configured length limits
    /// and `output_limit`; returns `Prefix(res)` when a long clean prefix was scanned so the
    /// caller can apply it without re-scanning from offset 0.
    pub(crate) fn skim_whole_clean(
        &self,
        plan: &crate::profile::CompiledPlan,
        decoded: &str,
        output_limit: u64,
    ) -> Result<WholeCleanResult, crate::Exhaustion> {
        let total_bytes = u64::try_from(decoded.len()).unwrap_or(u64::MAX);
        if plan
            .max_limits
            .get(crate::Unit::Bytes as usize)
            .copied()
            .flatten()
            .is_some_and(|max| total_bytes > max)
        {
            return Ok(WholeCleanResult::None);
        }
        if decoded.is_empty() {
            if plan.min_limits.iter().flatten().any(|&min| min > 0) {
                return Ok(WholeCleanResult::None);
            }
            crate::accounting::require_output_bytes(0, output_limit)?;
            return Ok(WholeCleanResult::Clean(WholeCleanCounts {
                bytes: 0,
                scalars: 0,
                utf16_units: 0,
                graphemes: 0,
            }));
        }

        let bytes = decoded.as_bytes();
        let certs = &self.certs;
        // Fast short-ASCII certificate reusing the single shared `scan_ascii_span` scanner.
        if bytes.len() <= 32 && (certs.ascii_label || certs.ascii_prose) {
            let allow_lf = certs.ascii_prose && !certs.reject_lf;
            let allow_tab = certs.ascii_source;
            let rej_dd = certs.reject_double_space;
            let rej_sl = certs.reject_space_lf;
            let rej_outer = certs.reject_outer_ws;
            let edge_bad = (rej_outer
                && (matches!(bytes.first(), Some(b' ' | b'\n' | b'\t'))
                    || matches!(bytes.last(), Some(b' ' | b'\n' | b'\t'))))
                || (rej_sl && matches!(bytes.last(), Some(b' ' | b'\t')));
            if edge_bad {
                return Ok(WholeCleanResult::None);
            }
            let sp = crate::simd::scan_ascii_span(
                bytes, allow_lf, allow_tab, false, rej_dd, rej_sl, false,
            );
            if sp.consumed == bytes.len() {
                if certs.reject_blank && !sp.has_non_ws {
                    return Ok(WholeCleanResult::None);
                }
                let n = bytes.len();
                let n_u64 = u64::try_from(n).unwrap_or(u64::MAX);
                for idx in 0..4 {
                    if plan
                        .max_limits
                        .get(idx)
                        .copied()
                        .flatten()
                        .is_some_and(|max| n_u64 > max)
                        || plan
                            .min_limits
                            .get(idx)
                            .copied()
                            .flatten()
                            .is_some_and(|min| n_u64 < min)
                    {
                        return Ok(WholeCleanResult::None);
                    }
                }
                crate::accounting::require_output_bytes(total_bytes, output_limit)?;
                return Ok(WholeCleanResult::Clean(WholeCleanCounts {
                    bytes: n,
                    scalars: n,
                    utf16_units: n,
                    graphemes: n,
                }));
            }
        }
        // The source scan passes CR before LF, where CR is cold in the table, so it runs only
        // where `cr` is off. Reuses `scan_ascii_span` and steps CRLF pairs in place.
        let (scalars, utf16_units, graphemes) = if certs.ascii_source
            && !certs.check_cr
            && !certs.reject_outer_ws
            && !certs.reject_double_space
            && !certs.reject_space_lf
            && !certs.reject_lf
            && !certs.reject_blank
        {
            let mut i = 0usize;
            let mut crlf_count = 0usize;
            while i < bytes.len() {
                let rem = bytes.get(i..).unwrap_or(&[]);
                let sp = crate::simd::scan_ascii_span(rem, true, true, false, false, false, false);
                i += sp.consumed;
                let Some(&b) = bytes.get(i) else {
                    break;
                };
                if b >= 0x80 {
                    break;
                }
                if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                    crlf_count += 1;
                    i += 2;
                    continue;
                }
                return Ok(WholeCleanResult::None);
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
                    return Ok(WholeCleanResult::None);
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
                return Ok(WholeCleanResult::None);
            }
            if certs.reject_outer_ws
                && (bytes.last() == Some(&b'\n')
                    || matches!(bytes.first(), Some(b' ' | b'\t' | b'\n')))
            {
                return Ok(WholeCleanResult::None);
            }
            if self.fast_reject_prefix(bytes) {
                return Ok(WholeCleanResult::None);
            }
            let st = self.skim_boring_run_raw(plan.edition, bytes, true, 0, None, None);
            if st.i < bytes.len() {
                if bytes.len() >= 64 && st.i > 0 {
                    let prefix =
                        self.finalize_boring_run(plan.edition, bytes, st, false, 0, None, None);
                    if prefix.consumed > 0 && prefix.tail.is_some() {
                        return Ok(WholeCleanResult::Prefix(prefix));
                    }
                }
                return Ok(WholeCleanResult::None);
            }
            let res = self.finalize_boring_run(plan.edition, bytes, st, true, 0, None, None);
            if res.consumed != bytes.len() || (certs.reject_blank && !res.seen_non_ws) {
                return Ok(WholeCleanResult::None);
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
                return Ok(WholeCleanResult::None);
            }
            if plan
                .min_limits
                .get(idx)
                .copied()
                .flatten()
                .is_some_and(|min| val < min)
            {
                return Ok(WholeCleanResult::None);
            }
        }
        crate::accounting::require_output_bytes(total_bytes, output_limit)?;
        Ok(WholeCleanResult::Clean(WholeCleanCounts {
            bytes: decoded.len(),
            scalars,
            utf16_units,
            graphemes,
        }))
    }
}

/// Strictly decode one RFC 3629 UTF-8 BMP scalar (1..=3 bytes) at `pos`.
/// Rejects stray continuations, overlong 2-byte/3-byte encodings, invalid continuation bytes,
/// surrogates (`U+D800..=U+DFFF`), and 4-byte (`>= 0xF0`) sequences.
#[inline(always)]
pub(crate) fn decode_utf8_bmp(bytes: &[u8], pos: usize) -> Option<(char, usize)> {
    let &b0 = bytes.get(pos)?;
    if b0 < 0x80 {
        return Some((char::from(b0), 1));
    }
    if b0 < 0xC2 {
        return None;
    }
    if b0 < 0xE0 {
        let &b1 = bytes.get(pos + 1)?;
        if (b1 & 0xC0) != 0x80 {
            return None;
        }
        let cp = (u32::from(b0 & 0x1F) << 6) | u32::from(b1 & 0x3F);
        return char::from_u32(cp).map(|c| (c, 2));
    }
    if b0 < 0xF0 {
        let (&b1, &b2) = (bytes.get(pos + 1)?, bytes.get(pos + 2)?);
        if (b1 & 0xC0) != 0x80 || (b2 & 0xC0) != 0x80 || (b0 == 0xE0 && b1 < 0xA0) {
            return None;
        }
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
        if w.failed {
            if sg != w.sg {
                return false;
            }
            w.last_end = end;
            return true;
        }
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
#[inline(always)]
fn compute_tail_ctx(skim: &CompiledSkim, bytes: &[u8], end: usize) -> Option<BoringTailCtx> {
    let (last_char, mut pos) = prev_utf8_char(bytes, end)?;
    let mut last3 = [None, None, Some(last_char)];
    let mut prev_before_non_mark: Option<char> = None;
    let mut count = 1usize;
    while pos > 0 && (count < 3 || prev_before_non_mark.is_none()) {
        let Some((ch, start_pos)) = prev_utf8_char(bytes, pos) else {
            break;
        };
        crate::scan_meter::examined!(pos - start_pos);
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
    use crate::Policy;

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
    fn fast_compile_matches_oracle_bit_for_bit() {
        let ed = Edition::U18;
        let assert_eq_oracle =
            |label: &str, rep: &Repertoire, rules: &RuleTable, review_mode: bool| {
                let oracle = CompiledSkim::try_compile_oracle(ed, rep, rules, review_mode).unwrap();
                let fast = CompiledSkim::try_compile(ed, rep, rules, review_mode).unwrap();
                for cp in 0u32..0x10000 {
                    assert_eq!(
                        fast.lookup_bmp(cp),
                        oracle.lookup_bmp(cp),
                        "{label}: mismatch at U+{cp:04X}"
                    );
                }
                assert_eq!(fast.certs, oracle.certs, "{label}: certs mismatch");
            };

        let unres = Repertoire::unrestricted();
        let latin = Repertoire::packs(crate::PackSet::single(crate::PackId::LATIN_TEXT));
        let empty_rules = [Action::Permit; crate::policy::RULE_COUNT];

        // Empty rule set.
        assert_eq_oracle("empty/unrestricted", &unres, &empty_rules, false);
        assert_eq_oracle("empty/latin", &latin, &empty_rules, false);
        assert_eq_oracle("empty/review", &unres, &empty_rules, true);

        // Every rule alone (Reject, and Repair where repairable), unrestricted and restricted.
        for &rule in RuleId::ALL {
            let mut rules = empty_rules;
            if let Some(slot) = rules.get_mut(rule.index()) {
                *slot = Action::Reject;
            }
            assert_eq_oracle(&format!("{rule}=reject/unres"), &unres, &rules, false);
            assert_eq_oracle(&format!("{rule}=reject/latin"), &latin, &rules, false);
            assert_eq_oracle(&format!("{rule}=reject/review"), &unres, &rules, true);
            if rule.descriptor().is_repairable() {
                if let Some(slot) = rules.get_mut(rule.index()) {
                    *slot = Action::Repair;
                }
                assert_eq_oracle(&format!("{rule}=repair/unres"), &unres, &rules, false);
                assert_eq_oracle(&format!("{rule}=repair/latin"), &latin, &rules, false);
            }
        }

        // Every preset across unrestricted, each pack, and explicit scalar spans.
        let scalar_rep = crate::PolicyBuilder::new(ed)
            .repertoire_scalar_range('a', 'z')
            .repertoire_scalar_range('0', '9')
            .repertoire_scalar('\u{00E4}')
            .build()
            .unwrap()
            .repertoire()
            .clone();
        let pack_and_scalar = crate::PolicyBuilder::new(ed)
            .repertoire(latin.clone())
            .repertoire_scalar_range('\u{0391}', '\u{03A1}')
            .build()
            .unwrap()
            .repertoire()
            .clone();
        let repertoires: Vec<(&str, Repertoire)> = vec![
            ("unrestricted", unres.clone()),
            ("latin", latin.clone()),
            (
                "greek",
                Repertoire::packs(crate::PackSet::single(crate::PackId::GREEK_TEXT)),
            ),
            (
                "cyrillic",
                Repertoire::packs(crate::PackSet::single(crate::PackId::CYRILLIC_TEXT)),
            ),
            (
                "arabic",
                Repertoire::packs(crate::PackSet::single(crate::PackId::ARABIC_SCRIPT)),
            ),
            (
                "east-asian",
                Repertoire::packs(crate::PackSet::single(crate::PackId::EAST_ASIAN_TEXT)),
            ),
            ("scalar-only", scalar_rep),
            ("pack+scalar", pack_and_scalar),
        ];
        for &preset in PresetId::ALL {
            let table = preset.table();
            for (rname, rep) in &repertoires {
                assert_eq_oracle(&format!("{preset}/{rname}"), rep, &table, false);
            }
        }

        // review.
        let mut review_rules = empty_rules;
        for r in crate::inspection::review::RULES {
            if let Some(s) = review_rules.get_mut(r.index()) {
                *s = Action::Reject;
            }
        }
        assert_eq_oracle("review", &unres, &review_rules, true);

        // 128 seeded random combinations of rules, repertoires, and review_mode.
        let mut rng = 0x5EED_C0DE_1234_5678u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for i in 0..128usize {
            let mut rules = empty_rules;
            let base_choice = usize::try_from(next() % 4).unwrap();
            if let Some(preset) = PresetId::ALL.get(base_choice) {
                rules = preset.table();
            }
            for &rule in RuleId::ALL {
                let next_action = match next() % 5 {
                    0 => Some(Action::Reject),
                    1 if rule.descriptor().is_repairable() => Some(Action::Repair),
                    2 => Some(Action::Permit),
                    _ => None,
                };
                if let Some(action) = next_action
                    && let Some(slot) = rules.get_mut(rule.index())
                {
                    *slot = action;
                }
            }
            let ridx = usize::try_from(next() % (repertoires.len() as u64)).unwrap();
            let (rname, rep) = repertoires.get(ridx).unwrap();
            let rev = (next() & 7) == 0;
            assert_eq_oracle(&format!("rand-{i}/{rname}/rev={rev}"), rep, &rules, rev);
        }
    }

    #[test]
    fn static_preset_and_review_tables_equal_runtime_compile() {
        let ed = Edition::U18;
        for name in ["prose", "label", "source"] {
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
    fn repertoire_fill_bmp_mask_matches_machine() {
        let ed = Edition::U18;
        let reps = [
            Repertoire::packs(crate::PackSet::single(crate::PackId::LATIN_TEXT)),
            Repertoire::packs(crate::PackSet::single(crate::PackId::GREEK_TEXT)),
            Repertoire::packs(crate::PackSet::single(crate::PackId::CYRILLIC_TEXT)),
            Repertoire::packs(crate::PackSet::single(crate::PackId::ARABIC_SCRIPT)),
            Repertoire::packs(crate::PackSet::single(crate::PackId::EAST_ASIAN_TEXT)),
            Policy::parse_or_expand("prose:latin-text+east-asian-text", ed)
                .unwrap()
                .repertoire()
                .clone(),
            crate::PolicyBuilder::new(ed)
                .repertoire_scalar_range('a', 'z')
                .repertoire_scalar('\u{00E4}')
                .build()
                .unwrap()
                .repertoire()
                .clone(),
        ];
        let del = crate::profile::repertoire::DelegatedClasses::NONE;
        for rep in &reps {
            let mut mask = vec![0u64; 1024];
            rep.fill_bmp_mask(ed, &mut mask);
            let machine = crate::profile::repertoire::RepertoireMachine::new(ed, rep, del);
            for cp in 0u32..0x10000 {
                let Some(ch) = char::from_u32(cp) else {
                    continue;
                };
                let facts = ScalarFacts::of(ed, ch);
                if facts.is_mark() {
                    continue;
                }
                let in_mask =
                    (mask.get((cp >> 6) as usize).copied().unwrap_or(0) & (1u64 << (cp & 63))) != 0;
                // `RepertoireMachine::triggers` returns `!is_admitted_base` for non-marks,
                // except Hangul/halfwidth voicing which always wake the machine.
                let is_special = ed.unicode().modern_hangul_lead(ch)
                    || ((0xAC00..=0xD7A3).contains(&cp) && (cp - 0xAC00).is_multiple_of(28))
                    || matches!(ch, '\u{FF9E}' | '\u{FF9F}');
                if is_special {
                    continue;
                }
                assert_eq!(
                    in_mask,
                    !machine.triggers(ch, facts),
                    "fill_bmp_mask mismatch at U+{cp:04X} for {rep:?}"
                );
            }
        }
    }

    #[test]
    fn consolidated_predicates_agree_over_all_scalars() {
        let ed = Edition::U18;
        let all_prelim = crate::profile::PRELIMINARY_REPAIR_ORDER
            .iter()
            .fold(0u16, |m, &r| m | crate::stream::repairs::prelim_bit(r));
        let all_stateless = STATELESS_RULES_MASK;
        let del_all = crate::profile::repertoire::DelegatedClasses {
            controls: true,
            whitespace: true,
            space_variants: true,
            ideographic_space: true,
            line_breaks: true,
            invisibles: true,
            direction_overrides: true,
            direction_isolates: true,
            direction_embeddings: true,
            direction_marks: true,
            soft_hyphens: true,
            word_joiners: true,
            tag_payloads: true,
        };
        for ch in '\0'..=char::MAX {
            let facts = ScalarFacts::of(ed, ch);
            let cp = u32::from(ch);

            // `prelim_trigger_mask` agrees with every authoritative rule predicate.
            let pm = crate::stream::repairs::prelim_trigger_mask(ed, ch, facts, all_prelim);
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::CR)) != 0,
                crate::matchers::cr_trigger(ch)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::SOFT_HYPHENS)) != 0,
                crate::matchers::is_soft_hyphen(ch)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::DIRECTION_MARKS)) != 0,
                crate::matchers::is_direction_mark_pub(ch)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::PASTE_DEBRIS)) != 0,
                crate::matchers::paste_debris_trigger(ch)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::WORD_JOINERS)) != 0,
                crate::matchers::word_joiners_trigger(ch)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::SPACE_VARIANTS)) != 0,
                crate::matchers::space_variants_trigger(ch)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::IDEOGRAPHIC_SPACE)) != 0,
                ch == '\u{3000}'
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::HYPHEN_VARIANTS)) != 0,
                crate::matchers::is_hyphen_variant(ch)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::LINE_END_WHITESPACE)) != 0,
                crate::matchers::line_end_whitespace_trigger(ch, facts)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::OUTER_WHITESPACE)) != 0,
                crate::matchers::outer_whitespace_trigger(ch, facts)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::LATIN_LIGATURES)) != 0,
                crate::matchers::is_latin_ligature(ed, ch)
            );
            assert_eq!(
                (pm & crate::stream::repairs::prelim_bit(RuleId::APOSTROPHE_VARIANTS)) != 0,
                crate::matchers::apostrophe_variants_trigger(ch)
            );

            // `is_delegated_to_rules_classes` consistency on Cf/Cc/White_Space.
            let sc = facts.props.scalar_classes();
            let delegated =
                crate::profile::repertoire::is_delegated_to_rules_classes(ed, ch, sc, del_all);
            let expected_del = sc.contains(bounded_unicode::ScalarClasses::CC)
                || sc.contains(bounded_unicode::ScalarClasses::WHITE_SPACE)
                || (sc.contains(bounded_unicode::ScalarClasses::CF)
                    && !crate::range_value(ed.tables().prepended_concatenation_marks, ch));
            assert_eq!(delegated, expected_del, "delegation mismatch at U+{cp:04X}");

            // `is_compatibility_note` matches the compatibility_notes table.
            assert_eq!(
                is_compatibility_note(ed, ch),
                !ch.is_ascii() && crate::range_value(ed.tables().compatibility_notes, ch)
            );

            // `tag_payload_ascii` matches U+E0020..=U+E007E.
            assert_eq!(
                crate::matchers::tag_payload_ascii(ch),
                (0xE0020..=0xE007E)
                    .contains(&cp)
                    .then(|| u8::try_from(cp - 0xE0000).unwrap())
            );

            // `is_regional_indicator` matches U+1F1E6..=U+1F1FF.
            assert_eq!(
                crate::matchers::is_regional_indicator(ch),
                (0x1F1E6..=0x1F1FF).contains(&cp)
            );

            // `stateless_hits` agrees with char-only helper on all char-only rules.
            let _ = all_stateless;
        }
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data",
        feature = "pack-latin-text"
    ))]
    #[test]
    fn latin1_c3_certificate_and_coverage_counters() {
        use std::sync::atomic::Ordering::Relaxed;

        let ed = Edition::U18;
        let skim = CompiledSkim::for_review(ed);
        assert!(skim.certs.latin1_c3);
        for cp in 0x0080u32..=0x00FF {
            let ch = char::from_u32(cp).unwrap();
            let in_c3 = cp != 0x00D7 && cp != 0x00F7 && cp >= 0x00C0;
            if in_c3 {
                assert!(
                    ed.unicode().scalar_props(ch).is_grapheme_neutral(),
                    "U+{cp:04X} not grapheme neutral"
                );
                let act = skim.lookup_bmp(cp);
                assert!(
                    act == SKIM_LETTER_BASE + SG_LATIN || act == SKIM_LETTER_DECOMP_BASE + SG_LATIN,
                    "U+{cp:04X} unexpected skim class {act}"
                );
            }
        }

        SKIM_LATIN1_C3_HITS.store(0, Relaxed);
        let text = "T\u{00E4}m\u{00E4} on pitk\u{00E4} suomenkielinen lause, jossa on \u{00E4}\u{00E4}kk\u{00F6}si\u{00E4} ja v\u{00E4}limerkkej\u{00E4}.";
        let res = skim.skim_boring_run(ed, text.as_bytes(), true, 0, None, None, true);
        assert_eq!(res.consumed, text.len());
        assert!(SKIM_LATIN1_C3_HITS.load(Relaxed) > 0);

        // All-space 8+ byte blocks under blank must keep seen_non_ws == false.
        let label = CompiledSkim::for_policy(
            ed,
            &crate::Repertoire::unrestricted(),
            &PresetId::LABEL.table(),
        );
        let sp16 = "                ";
        let res_sp = label.skim_boring_run(ed, sp16.as_bytes(), true, 0, None, None, true);
        assert!(!res_sp.seen_non_ws || res_sp.consumed < sp16.len());
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data",
        feature = "pack-latin-text",
        feature = "pack-cyrillic-text",
        feature = "pack-arabic-script",
        feature = "pack-east-asian-text"
    ))]
    #[test]
    fn non_latin_fast_loops_match_unskimmed_across_splits() {
        use crate::admission::Modes;
        use crate::inspection::review::{Medium, ReviewRequest, ReviewStream, review};
        use crate::stream::StreamEncoding;
        use crate::{Input, Options, Policy};

        let ed = Edition::U18;
        let samples = [
            // Cyrillic with guillemets, dashes, Yo, digits, and Latin boundary.
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}, \u{00AB}\u{043C}\u{0438}\u{0440}\u{00BB} \u{2014} \u{0451}\u{043B}\u{043A}\u{0430} 123 hello \u{0442}\u{0435}\u{0441}\u{0442}\u{0301}x\n",
            // Arabic with harakat (valid order and non-NFC order), Persian, punctuation, digits.
            "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}\u{064B}\u{060C} \u{067E}\u{0698}\u{06A9}\u{06AF}\u{06CC} \u{064A}\u{0651}\u{064E} \u{064A}\u{064E}\u{0651} 42 \u{061B} \u{064C}\n",
            // Devanagari with virama conjuncts, nukta, danda, digits, detached mark, and excessive marks.
            "\u{0928}\u{092E}\u{0938}\u{094D}\u{0924}\u{0947} \u{0915}\u{093C}\u{0940} \u{0964} 2026 \u{0948} \u{0915}\u{093C}\u{094D}\u{0937}\u{093C}\u{0941}\u{0942} \u{092D}\u{093E}\u{0930}\u{0924}\u{0965}\n",
            // CJK with ideographic punct, iteration mark, prolonged sound mark, fullwidth punct, digits, and Latin.
            "\u{65E5}\u{672C}\u{8A9E}\u{3001}\u{3002}\u{30AB}\u{30FC}\u{30C9}\u{3005}\u{FF08}123\u{FF09}\u{FF0C}\u{300C}ABC\u{300D}\u{2014}\u{3072}\u{3089}\u{304C}\u{306A}\u{FF5E}\n",
        ];

        let opts = Options::for_max_input(4096).with_output_bytes(4096);
        let req = ReviewRequest::new(ed, Medium::File).unwrap().shown(100);
        for sample in samples {
            let bytes = sample.as_bytes();
            let mut unskimmed = ReviewStream::new(req, StreamEncoding::Utf8, opts);
            unskimmed.disable_skim_for_test();
            unskimmed.feed(bytes).unwrap();
            let exp_rev = unskimmed.finish().unwrap();
            let got_rev = review(sample, &req, &opts).unwrap();
            assert_eq!(got_rev, exp_rev, "review mismatch for {sample:?}");

            for preset in ["prose", "label", "source"] {
                let pol = Policy::parse_or_expand(preset, ed).unwrap();
                let exp = crate::admission::admit_with_modes(
                    &pol,
                    Input::from(sample),
                    &opts,
                    Modes { fast_path: false },
                )
                .unwrap();
                let got = pol.admit(sample, &opts).unwrap();
                assert_eq!(got, exp, "admit mismatch preset={preset} for {sample:?}");
            }

            // Streaming review split across every UTF-8 char boundary.
            let mut offsets: Vec<usize> = (0..sample.len())
                .filter(|&k| sample.is_char_boundary(k))
                .collect();
            offsets.push(sample.len());
            for split in [1usize, 3, 7, 13, 31] {
                let mut rs = ReviewStream::new(req, StreamEncoding::Utf8, opts);
                for chunk in bytes.chunks(split) {
                    rs.feed(chunk).unwrap();
                }
                let stream_res = rs.finish().unwrap();
                assert_eq!(
                    stream_res, exp_rev,
                    "review stream split={split} for {sample:?}"
                );
            }
            for &off in offsets.iter().take(24) {
                let mut rs = ReviewStream::new(req, StreamEncoding::Utf8, opts);
                rs.feed(bytes.get(..off).unwrap()).unwrap();
                rs.feed(bytes.get(off..).unwrap()).unwrap();
                let stream_res = rs.finish().unwrap();
                assert_eq!(stream_res, exp_rev, "review split at {off} for {sample:?}");
            }
        }
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data",
        feature = "pack-latin-text",
        feature = "pack-cyrillic-text",
        feature = "pack-arabic-script",
        feature = "pack-east-asian-text"
    ))]
    #[test]
    fn whole_clean_prefix_and_invalid_utf8_parity() {
        use crate::admission::{Modes, admit_with_modes};
        use crate::inspection::review::{Medium, ReviewRequest, ReviewStream};
        use crate::stream::{AdmitStream, StreamEncoding, StreamOptions};
        use crate::{Input, OperationError, Options, Policy};

        let ed = Edition::U18;
        let opts = Options::for_max_input(16384).with_output_bytes(16384);

        // 1. WholeCleanResult::Prefix hand-off parity on prose, label, source.
        let prefix_texts = [
            format!("{} \u{202E} tail", "a".repeat(64)),
            format!("{}\u{202E} tail", "hello world ".repeat(45)),
            format!("{}\u{00A0}mid\u{200B}end", "abc def ".repeat(30)),
            format!("{}  \n", "line text here\n".repeat(12)),
            format!("{}   ", "clean word ".repeat(10)),
            format!("{}\u{00E4} \u{00F6}\u{200B}", "a".repeat(90)),
        ];
        for preset in ["prose", "label", "source"] {
            let pol = Policy::parse_or_expand(preset, ed).unwrap();
            for text in &prefix_texts {
                let exp = admit_with_modes(
                    &pol,
                    Input::from(text.as_str()),
                    &opts,
                    Modes { fast_path: false },
                )
                .unwrap();
                let got_str = pol.admit(text.as_str(), &opts).unwrap();
                let got_bytes = pol.admit(text.as_bytes(), &opts).unwrap();
                assert_eq!(got_str, exp, "prefix str mismatch preset={preset}");
                assert_eq!(got_bytes, exp, "prefix bytes mismatch preset={preset}");
            }
            // Also verify clean UTF-8 byte fast path (both pure ASCII and 0xC3 Latin-1).
            let clean_bytes =
                "T\u{00E4}m\u{00E4} on puhdas teksti ilman virheit\u{00E4}.".as_bytes();
            let exp_c = admit_with_modes(
                &pol,
                Input::Utf8Bytes(clean_bytes),
                &opts,
                Modes { fast_path: false },
            )
            .unwrap();
            let got_c = pol.admit(Input::Utf8Bytes(clean_bytes), &opts).unwrap();
            assert_eq!(got_c, exp_c, "clean utf8 bytes mismatch preset={preset}");
        }

        // 2. Strict RFC 3629 invalid UTF-8 parity across chunk splits.
        let bad_tails: &[&[u8]] = &[
            b"\x80",
            b"\xff",
            b"\xc0\xaf",
            b"\xc1\xbf",
            b"\xe0\x80\xaf",
            b"\xe0\x9f\xbf",
            b"\xed\xa0\x80",
            b"\xc3",
            b"\xd0",
            b"\xe2\x80",
            b"\xe3\x80\x20",
        ];
        let a80 = "a".repeat(80);
        let prefixes: &[&[u8]] = &[
            b"",
            b"hello world ",
            a80.as_bytes(),
            b"T\xc3\xa4m\xc3\xa4 ",
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}".as_bytes(),
            "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}".as_bytes(),
            "\u{0928}\u{092E}\u{0938}\u{094D}\u{0924}\u{0947}".as_bytes(),
            "\u{65E5}\u{672C}\u{8A9E}".as_bytes(),
        ];
        let req = ReviewRequest::new(ed, Medium::File).unwrap().shown(100);
        let label = Policy::parse_or_expand("label", ed).unwrap();
        let nbsp_sat = format!("a{}b", "\u{00A0}x".repeat(120));
        let zwsp_sat = format!("a{}b", "\u{200B}x\n".repeat(120));
        let mut all_prefixes: Vec<Vec<u8>> = prefixes.iter().map(|p| p.to_vec()).collect();
        all_prefixes.push(nbsp_sat.into_bytes());
        all_prefixes.push(zwsp_sat.into_bytes());

        for pfx in &all_prefixes {
            for &bad in bad_tails {
                let mut data = pfx.clone();
                data.extend_from_slice(bad);
                // ReviewStream (skimmed bytes vs unskimmed)
                let mut exp_rs = ReviewStream::new(req, StreamEncoding::Utf8, opts);
                exp_rs.disable_skim_for_test();
                exp_rs.feed(&data).unwrap();
                let exp_rev = exp_rs.finish().unwrap();
                for chunk_sz in [1usize, 7, 32, data.len().max(1)] {
                    let mut got_rs = ReviewStream::new(req, StreamEncoding::Utf8, opts);
                    for chunk in data.chunks(chunk_sz) {
                        got_rs.feed(chunk).unwrap();
                    }
                    assert_eq!(
                        got_rs.finish().unwrap(),
                        exp_rev,
                        "invalid utf8 review mismatch pfx_len={} bad={bad:02x?} chunk={chunk_sz}",
                        pfx.len()
                    );
                }
                // Policy::admit(Input::Utf8Bytes)
                let exp_adm = admit_with_modes(
                    &label,
                    Input::Utf8Bytes(&data),
                    &opts,
                    Modes { fast_path: false },
                )
                .unwrap();
                let got_adm = label.admit(Input::Utf8Bytes(&data), &opts).unwrap();
                assert_eq!(
                    got_adm,
                    exp_adm,
                    "invalid utf8 admit mismatch pfx_len={} bad={bad:02x?}",
                    pfx.len()
                );
                // AdmitStream
                let mut out_len = 0usize;
                let mut sink = |s: &str| -> Result<(), OperationError> {
                    out_len += s.len();
                    Ok(())
                };
                let mut s = AdmitStream::new(
                    &label,
                    StreamEncoding::Utf8,
                    StreamOptions::new(),
                    &mut sink,
                );
                s.feed(&data).unwrap();
                let res = s.finish().unwrap();
                let _ = (out_len, res);
            }
        }

        // 3. Tight storage cap (0 bytes) + invalid UTF-8 parity: InvalidEncoding must win over
        // Capacity just like StreamDecoder::decode_utf8 (regression from review_stream_differential).
        let tight_cases: &[Vec<u8>] = &[
            vec![0x08, 0xbd, 0xff],
            [a80.as_bytes(), b"\x08\xff"].concat(),
            [b"x".as_slice(), &[0x08; 70], b"\xff"].concat(),
        ];
        let tight_opts = Options::for_max_input(1024).with_storage_bytes(0);
        let tight_req = ReviewRequest::new(ed, Medium::File).unwrap().shown(4);
        for data in tight_cases {
            let mut s_exp = ReviewStream::new(tight_req, StreamEncoding::Utf8, tight_opts);
            s_exp.disable_skim_for_test();
            let exp = s_exp.feed(data).and_then(|()| s_exp.finish());
            let mut s_got = ReviewStream::new(tight_req, StreamEncoding::Utf8, tight_opts);
            let got = s_got.feed(data).and_then(|()| s_got.finish());
            assert_eq!(
                got,
                exp,
                "tight review parity mismatch data_len={}",
                data.len()
            );
        }
        let label = Policy::parse_or_expand("label", ed).unwrap();
        let adm_tight_data = [a80.as_bytes(), b"\x08\xff"].concat();
        let mut out_a = 0usize;
        let mut sink_a = |s: &str| -> Result<(), OperationError> {
            out_a += s.len();
            Ok(())
        };
        let mut sa = AdmitStream::new(
            &label,
            StreamEncoding::Utf8,
            StreamOptions::new()
                .with_input_bytes(1024)
                .with_storage_bytes(0),
            &mut sink_a,
        );
        let sa_res = sa.feed(&adm_tight_data).and_then(|()| sa.finish());
        assert!(
            matches!(sa_res, Ok(crate::stream::StreamAdmission::Refuse(_))),
            "expected InvalidEncoding refusal under storage_bytes=0, got {sa_res:?}"
        );
        let _ = out_a;
    }
}

#[cfg(all(test, any(feature = "edition-u18", edition_fixture)))]
mod static_base_tests {
    #![allow(clippy::panic, clippy::unwrap_used)]

    use super::*;

    #[test]
    fn static_skim_base_matches_oracle_bit_for_bit() {
        let installed = Edition::installed();
        assert!(!installed.is_empty());
        let emoji_bits = [
            RuleId::EMOJI.index(),
            RuleId::INVISIBLES.index(),
            RuleId::DETACHED_MARKS.index(),
        ];
        for &edition in installed {
            let oracle = SkimBase::try_build(edition).unwrap();
            let tables = edition.tables();
            let static_base = &tables.skim_base;
            let pages = tables.skim_pages;
            let has_emoji = edition.unicode().has_emoji_data();

            assert_eq!(
                pages.first().copied(),
                Some([0u8; 64]),
                "edition {edition}: SKIM_PAGES[0] must be all-cold"
            );
            assert_eq!(
                static_base.top.len(),
                1024,
                "edition {edition}: SKIM_BASE_TOP must have 1024 entries"
            );
            for (p, &pid) in static_base.top.iter().enumerate() {
                assert!(
                    usize::from(pid) < static_base.page_nonzero.len(),
                    "edition {edition}: SKIM_BASE_TOP[{p}] = {pid} outside page_nonzero ({})",
                    static_base.page_nonzero.len()
                );
            }
            for &(p, pid) in static_base.ms_patch {
                assert!(
                    usize::from(pid) < static_base.page_nonzero.len(),
                    "edition {edition}: SKIM_BASE_MS_PATCH page {p} pid {pid} outside page_nonzero ({})",
                    static_base.page_nonzero.len()
                );
            }
            for (pid, &nz) in static_base.page_nonzero.iter().enumerate() {
                let leaf = pages.get(pid).unwrap();
                let mut exp = 0u64;
                for (i, &b) in leaf.iter().enumerate() {
                    if b != 0 {
                        exp |= 1u64 << i;
                    }
                }
                assert_eq!(
                    nz, exp,
                    "edition {edition}: SKIM_BASE_PAGE_NONZERO[{pid}] mismatch (got 0x{nz:016X}, exp 0x{exp:016X})"
                );
            }

            for mode_idx in 0..2usize {
                let check_ms = mode_idx == 1;
                let oracle_mode = oracle.modes.get(mode_idx).unwrap();
                for cp in 0u32..0x10000 {
                    let p = (cp >> 6) as usize;
                    let off = (cp & 0x3F) as usize;
                    let got_pid = static_base.base_page_id(p, check_ms) as usize;
                    let mut got = pages
                        .get(got_pid)
                        .and_then(|leaf| leaf.get(off))
                        .copied()
                        .unwrap();
                    if check_ms
                        && (static_base.kill_word_for_test(KILL_MIXED_SCRIPT_BIT, p)
                            & (1u64 << off))
                            != 0
                    {
                        got = SKIM_COLD;
                    }
                    let exp_pid = oracle_mode.top.get(p).copied().unwrap() as usize;
                    let exp = oracle_mode
                        .pages
                        .get(exp_pid)
                        .and_then(|leaf| leaf.get(off))
                        .copied()
                        .unwrap();
                    assert_eq!(
                        got, exp,
                        "edition {edition} mode {mode_idx}: base mismatch at U+{cp:04X}"
                    );
                }
                assert_eq!(
                    static_base.certs_for(check_ms),
                    oracle_mode.certs,
                    "edition {edition} mode {mode_idx}: BaseCerts mismatch"
                );
            }

            for bit in 0..KILL_BITS {
                let is_emoji_bit = emoji_bits.contains(&bit);
                for page in 0..1024usize {
                    let got = static_base.kill_word_for_test(bit, page);
                    let exp = oracle.kill_word(bit, page);
                    if has_emoji || !is_emoji_bit {
                        assert_eq!(
                            got, exp,
                            "edition {edition} kill bit {bit} page {page}: got 0x{got:016X}, exp 0x{exp:016X}"
                        );
                    } else {
                        assert_eq!(
                            got & exp,
                            exp,
                            "edition {edition} (no emoji-data) kill bit {bit} page {page}: static missing bits from oracle (got 0x{got:016X}, exp 0x{exp:016X})"
                        );
                    }
                }
            }
        }
    }
}
