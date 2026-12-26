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
use crate::matchers::words::GREEK_WITHOUT_LATIN_LOOKALIKE;
use crate::policy::RuleTable;
use crate::{Action, Edition, Repertoire, RuleId};

// Compact 1-byte boring-class alphabet stored in the 2-level BMP table.
pub(crate) const SKIM_COLD: u8 = 0;
pub(crate) const SKIM_SPACE: u8 = 1;
pub(crate) const SKIM_LF: u8 = 2;
pub(crate) const SKIM_TAB: u8 = 3;
pub(crate) const SKIM_NONWORD: u8 = 4;
pub(crate) const SKIM_JOIN_WORD: u8 = 5;
pub(crate) const SKIM_HANGUL_SYL: u8 = 6;
/// Boring grapheme-neutral base letters with `nfd_mark_count == 0`, indexed by script group `0..16`.
pub(crate) const SKIM_LETTER_BASE: u8 = 16; // 16..=31
/// Boring `InCB=Consonant` base letters with `nfd_mark_count == 0`, indexed by script group `0..16`.
pub(crate) const SKIM_INDIC_CONS_BASE: u8 = 32; // 32..=47
/// Boring `NFC_QC=Yes`, `CCC=0`, `!can_compose_second` letters whose canonical decomposition
/// contributes `1..=3` combining marks (sets `mark_run = props.nfd_mark_count()`).
pub(crate) const SKIM_LETTER_DECOMP_BASE: u8 = 48; // 48..=63
/// Boring simple combining marks (`CCC=0`, `NFC_QC=Yes`, `!can_compose_second`,
/// `!nfd_resets_mark_run && nfd_mark_count == 1`, grapheme extender, unrestricted repertoire).
pub(crate) const SKIM_SIMPLE_MARK_BASE: u8 = 64; // 64..=79

// Fixed script group indices (0..16).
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
pub(crate) const SG_OTHER: u8 = 15;
#[allow(dead_code)]
pub(crate) const SG_COUNT: usize = 16;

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
#[allow(dead_code, clippy::indexing_slicing)]
pub(crate) const SCRIPT_COMPAT: [u16; SG_COUNT] = {
    let mut table = [0u16; SG_COUNT];
    let mut i = 0usize;
    while i < SG_COUNT {
        table[i] = 1u16 << i;
        i += 1;
    }
    table[SG_ARAB_JOIN as usize] |= 1u16 << SG_ARAB_OTHER;
    table[SG_ARAB_OTHER as usize] |= 1u16 << SG_ARAB_JOIN;
    table[SG_HAN as usize] |= 1u16 << SG_KANA;
    table[SG_KANA as usize] |= 1u16 << SG_HAN;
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

/// Helper: check if `cp` is a BMP script group matching our fixed `0..16` alphabet.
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
}

impl ScriptRefs {
    fn from_edition(edition: Edition) -> Self {
        let u = edition.unicode();
        Self {
            latn: u.script_from_name("Latn"),
            cyrl: u.script_from_name("Cyrl"),
            grek: u.script_from_name("Grek"),
            arab: u.script_from_name("Arab"),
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
        }
    }
}

/// Build a 65536-bit BMP bitmap of admitted scalars for a restricted repertoire in O(table size).
fn build_bmp_repertoire_mask(edition: Edition, repertoire: &Repertoire) -> Box<[u64; 1024]> {
    let mut mask = Box::new([0u64; 1024]);
    let set_bit = |m: &mut [u64; 1024], cp: u32| {
        if cp < 0x10000
            && let Some(word) = m.get_mut((cp >> 6) as usize)
        {
            *word |= 1u64 << (cp & 63);
        }
    };
    let set_range = |m: &mut [u64; 1024], lo: u32, hi: u32| {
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
    mask
}

/// Set bits in a 1024-word BMP bitmap for every code point matched by a sorted range table.
fn mark_range_table<T: Copy>(mask: &mut [u64; 1024], table: &[(u32, u32, T)]) {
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
fn bitmap_contains(mask: &[u64; 1024], cp: u32) -> bool {
    mask.get((cp >> 6) as usize)
        .is_some_and(|w| (w & (1u64 << (cp & 63))) != 0)
}

/// Deduplicate 64-byte leaf pages with a small open-addressing hash table.
fn intern_pages(raw: &[u8; 65536]) -> (Vec<u16>, Vec<[u8; 64]>) {
    let mut top = vec![0u16; 1024];
    let mut pages: Vec<[u8; 64]> = Vec::new();
    // Open-addressing hash table mapping leaf FNV-1a hash -> page index (+1; 0 = empty).
    const SLOTS: usize = 2048;
    let mut buckets = vec![0u16; SLOTS];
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
    (top, pages)
}

/// Derive UTF-8 byte-range SIMD certificates strictly from the compiled BMP table `raw`.
fn derive_certs(raw: &[u8; 65536], flags: &RuleFlags) -> SimdCerts {
    let at = |cp: u32| raw.get(cp as usize).copied().unwrap_or(SKIM_COLD);
    let all_range =
        |lo: u32, hi: u32, pred: &dyn Fn(u8) -> bool| -> bool { (lo..=hi).all(|cp| pred(at(cp))) };
    let is_printable_ascii =
        |a: u8| matches!(a, SKIM_SPACE | SKIM_NONWORD | SKIM_JOIN_WORD | 16..=31);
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

    #[allow(dead_code)]
    #[inline(always)]
    pub(crate) fn lookup_char(&self, ch: char) -> u8 {
        let cp = u32::from(ch);
        if cp < 0x10000 {
            self.lookup_bmp(cp)
        } else {
            SKIM_COLD
        }
    }

    /// Return the static build-time table when available, otherwise compile at runtime.
    pub(crate) fn for_policy(edition: Edition, repertoire: &Repertoire, rules: &RuleTable) -> Self {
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
                return Self {
                    top: top_cow,
                    pages,
                    certs: raw_certs,
                };
            }
        }
        Self::compile(edition, repertoire, rules, false)
    }

    /// Return the compiled skim table for `review@1`.
    #[allow(dead_code)]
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
        Self::compile(edition, &Repertoire::unrestricted(), &rules, true)
    }

    /// Compile any `(repertoire, rules, review_mode)` into a 2-level BMP boring-class table.
    pub(crate) fn compile(
        edition: Edition,
        repertoire: &Repertoire,
        rules: &RuleTable,
        review_mode: bool,
    ) -> Self {
        let unicode = edition.unicode();
        let tables = edition.tables();
        let flags = RuleFlags::from_rules(rules, review_mode);
        let named = ScriptRefs::from_edition(edition);
        let restricted_rep = !repertoire.is_unrestricted();
        let rep_mask = restricted_rep.then(|| build_bmp_repertoire_mask(edition, repertoire));

        let mut compat_mask = None;
        if flags.review_mode {
            let mut m = Box::new([0u64; 1024]);
            mark_range_table(&mut m, tables.compatibility_notes);
            compat_mask = Some(m);
        }

        let mut raw = Box::new([SKIM_COLD; 65536]);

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
                        || flags.check_repeated_sp
                        || flags.check_blank)
                        && (sc.contains(bounded_unicode::ScalarClasses::WHITE_SPACE)
                            || mc == MajorCategory::Separator))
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

                // Normalization / combining class checks.
                if flags.check_nfc && (!props.is_nfc_starter_yes() || props.can_compose_second()) {
                    continue;
                }
                if !flags.check_nfc && !props.ccc_is_zero() {
                    continue;
                }
                if flags.check_excessive_marks && !props.is_mark() && props.nfd_mark_count() > 3 {
                    continue;
                }

                // Simple combining marks (unrestricted repertoire only).
                if props.is_mark() {
                    if !restricted_rep
                        && props.ccc_is_zero()
                        && props.is_nfc_quick_check_yes()
                        && !props.can_compose_second()
                        && !props.nfd_resets_mark_run()
                        && props.nfd_mark_count() == 1
                        && unicode.is_grapheme_extender_props(props)
                        && !sc.contains(bounded_unicode::ScalarClasses::CF)
                        && !sc.contains(bounded_unicode::ScalarClasses::DEFAULT_IGNORABLE)
                        && let Some(mscripts) = unicode.mark_scripts(ch)
                        && let Some(sg) = classify_script_group(mscripts, &named, false)
                        && let Some(slot) = raw.get_mut(cp as usize)
                    {
                        // Ensure mark is not a Prepend or Linker (CCC==0 already excludes Linker).
                        if props.is_grapheme_neutral() {
                            continue;
                        }
                        *slot = SKIM_SIMPLE_MARK_BASE + sg;
                    }
                    continue;
                }

                // Reject non-mark grapheme extenders from boring base classes.
                if unicode.is_grapheme_extender_props(props) {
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
        let (top, pages) = intern_pages(&raw);
        Self {
            top: Cow::Owned(top),
            pages: Cow::Owned(pages),
            certs,
        }
    }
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
                if (SKIM_SIMPLE_MARK_BASE..SKIM_SIMPLE_MARK_BASE + 16).contains(&act) {
                    let s = format!("\u{0915}{ch}");
                    match policy.admit(Input::str(&s), &opts).unwrap() {
                        Admission::Pass(acc) => {
                            assert!(
                                acc.repairs().is_empty(),
                                "{} repaired mark U+{cp:04X}",
                                policy.as_str()
                            );
                            assert_eq!(
                                acc.counts().graphemes,
                                1,
                                "{} mark U+{cp:04X} broke cluster",
                                policy.as_str()
                            );
                        }
                        Admission::Refuse(r) => panic!(
                            "{} refused mark U+{cp:04X}: {:?}",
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
