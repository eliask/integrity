//! `mixed-script-words`: words whose letters no single script, or allowed combination of
//! scripts, covers.

use std::ops::Range;
use std::sync::OnceLock;

use bounded_unicode::{JoiningType, MajorCategory, ScriptSet};

use super::Event;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::accounting::Accounting;
use crate::{Edition, Exhaustion, MatchKind};

/// Greek letters that look like no Latin letter, which technical text writes inside Latin words,
/// as in `5μs`, `Δt` or `λmax`. Each one's Unicode Security Mechanisms (UTS #39, 18.0.0)
/// confusable skeleton equals the skeleton of no ASCII letter or digit and of no Latin letter
/// that UTS #39 identifier status allows. GREEK SMALL LETTER KAPPA, TAU, CHI, OMEGA and FINAL
/// SIGMA also meet that test, but resemble k, t, x, w and c in common fonts, so they stay out.
/// Each counts as Latin as well
/// as Greek, so a Latin word may hold one; a letter with a Latin lookalike, such as the omicron
/// of `gοogle`, still makes a mixed-script word.
pub(crate) const GREEK_WITHOUT_LATIN_LOOKALIKE: &[char] = &[
    '\u{0393}', // Γ GREEK CAPITAL LETTER GAMMA
    '\u{0394}', // Δ GREEK CAPITAL LETTER DELTA
    '\u{0398}', // Θ GREEK CAPITAL LETTER THETA
    '\u{039B}', // Λ GREEK CAPITAL LETTER LAMDA
    '\u{039E}', // Ξ GREEK CAPITAL LETTER XI
    '\u{03A0}', // Π GREEK CAPITAL LETTER PI
    '\u{03A3}', // Σ GREEK CAPITAL LETTER SIGMA
    '\u{03A6}', // Φ GREEK CAPITAL LETTER PHI
    '\u{03A8}', // Ψ GREEK CAPITAL LETTER PSI
    '\u{03A9}', // Ω GREEK CAPITAL LETTER OMEGA
    '\u{03B4}', // δ GREEK SMALL LETTER DELTA
    '\u{03B6}', // ζ GREEK SMALL LETTER ZETA
    '\u{03B8}', // θ GREEK SMALL LETTER THETA
    '\u{03BB}', // λ GREEK SMALL LETTER LAMDA
    '\u{03BC}', // μ GREEK SMALL LETTER MU
    '\u{03BE}', // ξ GREEK SMALL LETTER XI
    '\u{03C0}', // π GREEK SMALL LETTER PI
    '\u{03C6}', // φ GREEK SMALL LETTER PHI
    '\u{03C8}', // ψ GREEK SMALL LETTER PSI
];

const GREEK_MASK_BASE: u32 = 0x0393;
const GREEK_WITHOUT_LATIN_LOOKALIKE_MASK: u64 = {
    let mut mask = 0u64;
    let mut i = 0usize;
    while i < GREEK_WITHOUT_LATIN_LOOKALIKE.len() {
        #[allow(clippy::indexing_slicing)]
        let bit = GREEK_WITHOUT_LATIN_LOOKALIKE[i] as u32 - GREEK_MASK_BASE;
        assert!(bit < 64);
        mask |= 1u64 << bit;
        i += 1;
    }
    mask
};

/// The scripts a letter counts for in a word: its own, with Latin added for a Greek letter that
/// looks like no Latin letter.
fn adjust_greek_scripts(latin: ScriptSet, scalar: char, scripts: ScriptSet) -> ScriptSet {
    let off = u32::from(scalar).wrapping_sub(GREEK_MASK_BASE);
    if off < 64 && ((GREEK_WITHOUT_LATIN_LOOKALIKE_MASK >> off) & 1) != 0 {
        scripts.union(latin)
    } else {
        scripts
    }
}

/// Transparent format characters that do not end a word for `mixed-script-words` or the
/// review's word scan: soft hyphen, word joiner and the three direction marks. These are the
/// non-mark format characters governed by `soft-hyphens`, `word-joiners` and
/// `direction-marks` (which `prose` permits); combining marks stay in words via `is_mark`,
/// U+200B ends words, and U+200C/U+200D are governed by `invisibles`.
pub(crate) const fn is_word_transparent(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{00AD}' | '\u{2060}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
    )
}

/// Whether `scalar` stays inside a word that has begun: a number or a transparent format
/// character (soft hyphen, word joiner or direction mark), as in `a1` or
/// `p\u{00AD}\u{0430}\u{00AD}ypal`. A letter after it is judged with the letters before it, so
/// `a1` followed by a Cyrillic letter is one mixed-script word. Connector punctuation, such as
/// the underscore that joins the words of a file name, ends a word like other punctuation.
pub(crate) fn joins_word(edition: Edition, scalar: char) -> bool {
    is_word_transparent(scalar) || edition.unicode().major_category(scalar) == MajorCategory::Number
}

/// Whether a word can end between two adjacent letters with these scripts: the scripts differ,
/// one is written without spaces between words, and the Highly Restrictive combinations do not
/// cover both. Those combinations judge mixes among their own scripts, such as Hangul and
/// Katakana, within one word as before.
fn script_change_ends_word(
    previous: ScriptSet,
    next: ScriptSet,
    unspaced: ScriptSet,
    restrictive: ScriptSet,
) -> bool {
    !previous.intersects(next)
        && (previous.intersects(unspaced) || next.intersects(unspaced))
        && !(previous.is_subset_of(restrictive) && next.is_subset_of(restrictive))
}

/// Trigger predicate for `mixed-script-words`.
#[inline]
pub(crate) const fn mixed_script_words_trigger(facts: ScalarFacts) -> bool {
    matches!(facts.major_category(), MajorCategory::Letter) || facts.is_mark()
}

/// Consecutive spaced-script letters or word-joiners required before attempting the failed-word
/// skim across spaced scripts.
const FAILED_SPACED_WORD_SKIM_STREAK: u8 = 2;
/// Consecutive same-script letters or word-joiners required before attempting the failed-word
/// skim on unspaced scripts.
const FAILED_WORD_SKIM_STREAK: u8 = 8;

#[derive(Clone, Copy)]
struct WordState {
    start: usize,
    last_end: usize,
    possible_scripts: Option<ScriptSet>,
    possible_groups: u32,
    failed: bool,
    failed_same_streak: u8,
    latest: Option<ScriptSet>,
}

impl WordState {
    const fn new(start: usize, all_groups: u32) -> Self {
        Self {
            start,
            last_end: start,
            possible_scripts: None,
            possible_groups: all_groups,
            failed: false,
            failed_same_streak: 0,
            latest: None,
        }
    }

    fn feed_scripts(
        &mut self,
        scripts: Option<ScriptSet>,
        end: usize,
        word_script_groups: &[ScriptSet],
        unspaced: ScriptSet,
        joins: bool,
    ) {
        self.last_end = end;
        let concrete = scripts.filter(|s| !s.is_empty());
        let prev_latest = self.latest;
        if let Some(next) = concrete
            && !joins
        {
            self.latest = Some(next);
        }
        if self.failed {
            if let Some(next) = concrete
                && !joins
            {
                if !next.intersects(unspaced) || prev_latest == Some(next) {
                    self.failed_same_streak = self.failed_same_streak.saturating_add(1);
                } else {
                    self.failed_same_streak = 1;
                }
            } else {
                self.failed_same_streak = 0;
            }
            return;
        }
        if let Some(scripts) = scripts
            && !scripts.is_empty()
        {
            let next_scripts = match self.possible_scripts {
                Some(remaining) => remaining.intersection(scripts),
                None => scripts,
            };
            self.possible_scripts = Some(next_scripts);
            let mut matching_groups = 0u32;
            for (i, &group) in word_script_groups.iter().enumerate() {
                if scripts.intersects(group) {
                    matching_groups |= 1 << i;
                }
            }
            self.possible_groups &= matching_groups;
            if next_scripts.is_empty() && self.possible_groups == 0 {
                self.failed = true;
                self.failed_same_streak = 1;
            }
        }
    }
}

/// Active 2-branch fork while scanning a run of unspaced-script letters after a spaced-script
/// letter, resolving chunk-invariantly with zero unbounded lookahead.
struct UnspacedFork {
    fork_start: usize,
    before_scripts: ScriptSet,
    /// Branch A: the unspaced run is enclosed by a letter matching `before_scripts`.
    branch_a: WordState,
    /// Branch B: the unspaced run is NOT enclosed.
    branch_b_prev: WordState,
    branch_b_curr: WordState,
    b_inline: [Range<usize>; 4],
    b_inline_len: usize,
    b_overflow: Vec<Range<usize>>,
    b_overflow_cap: usize,
}

impl UnspacedFork {
    fn push_b_match(
        &mut self,
        span: Range<usize>,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if self.b_inline_len < self.b_inline.len() && self.b_overflow.is_empty() {
            if let Some(dst) = self.b_inline.get_mut(self.b_inline_len) {
                *dst = span;
                self.b_inline_len += 1;
            }
            Ok(())
        } else {
            acct.push_tracked(&mut self.b_overflow, &mut self.b_overflow_cap, span)
        }
    }

    fn flush_b_matches(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        for i in 0..self.b_inline_len {
            if let Some(span) = self.b_inline.get(i).cloned() {
                emit(Event::complete(span, MatchKind::MixedScriptWord), acct)?;
            }
        }
        self.b_inline_len = 0;
        for span in self.b_overflow.drain(..) {
            emit(Event::complete(span, MatchKind::MixedScriptWord), acct)?;
        }
        if self.b_overflow_cap > 0 {
            acct.release_tracked_vec(&mut self.b_overflow, &mut self.b_overflow_cap);
        }
        Ok(())
    }

    fn release(&mut self, acct: &mut Accounting<'_>) {
        if self.b_overflow_cap > 0 {
            acct.release_tracked_vec(&mut self.b_overflow, &mut self.b_overflow_cap);
        }
    }
}

/// Resumable `RuleMachine` for `mixed-script-words`.
pub(crate) struct MixedScriptWordsMachine {
    edition: Edition,
    word_script_groups: &'static [ScriptSet],
    all_groups: u32,
    restrictive: ScriptSet,
    unspaced: ScriptSet,
    cursive: ScriptSet,
    latin: ScriptSet,
    last_letter_range: (u32, u32, ScriptSet),
    word: Option<WordState>,
    fork: Option<UnspacedFork>,
}

/// Precomputed `ScriptSet` and `possible_groups` bitmask per boring script group `0..27`,
/// avoiding per-scalar `script_from_name` string lookups during Tier-2 review.
struct SgScriptCache {
    scripts: [ScriptSet; 27],
    groups: [u32; 27],
    hani: ScriptSet,
    hira: ScriptSet,
    kana: ScriptSet,
    hk: ScriptSet,
    cjk_all: ScriptSet,
    jpn_groups: u32,
    han_groups: u32,
}

impl SgScriptCache {
    fn build(edition: Edition, word_script_groups: &[ScriptSet]) -> Self {
        use crate::compiled_skim::{
            SG_ARAB_JOIN, SG_ARAB_OTHER, SG_ARMN, SG_BENG, SG_CYRILLIC, SG_DEVA, SG_ETHI, SG_GEOR,
            SG_GREEK, SG_GUJR, SG_GURU, SG_HAN, SG_HANG, SG_HEBR, SG_KANA, SG_KHMR, SG_KNDA,
            SG_LAOO, SG_LATIN, SG_MLYM, SG_MYMR, SG_ORYA, SG_SINH, SG_TAML, SG_TELU, SG_THAI,
            SG_TIBT,
        };
        let u = edition.unicode();
        let single = |name: &str| {
            u.script_from_name(name)
                .map_or(ScriptSet::EMPTY, ScriptSet::singleton)
        };
        let groups_for = |set: ScriptSet| -> u32 {
            let mut g = 0u32;
            for (i, &group) in word_script_groups.iter().enumerate() {
                if !set.is_empty() && set.is_subset_of(group) {
                    g |= 1 << i;
                }
            }
            g
        };
        let mut scripts = [ScriptSet::EMPTY; 27];
        let mut groups = [0u32; 27];
        for (sg, name) in [
            (SG_LATIN, "Latn"),
            (SG_CYRILLIC, "Cyrl"),
            (SG_GREEK, "Grek"),
            (SG_ARAB_JOIN, "Arab"),
            (SG_ARAB_OTHER, "Arab"),
            (SG_DEVA, "Deva"),
            (SG_BENG, "Beng"),
            (SG_THAI, "Thai"),
            (SG_KHMR, "Khmr"),
            (SG_HEBR, "Hebr"),
            (SG_TIBT, "Tibt"),
            (SG_ETHI, "Ethi"),
            (SG_MYMR, "Mymr"),
            (SG_HANG, "Hang"),
            (SG_TAML, "Taml"),
            (SG_MLYM, "Mlym"),
            (SG_KNDA, "Knda"),
            (SG_TELU, "Telu"),
            (SG_SINH, "Sinh"),
            (SG_GUJR, "Gujr"),
            (SG_GURU, "Guru"),
            (SG_ORYA, "Orya"),
            (SG_GEOR, "Geor"),
            (SG_ARMN, "Armn"),
            (SG_LAOO, "Laoo"),
        ] {
            let s = single(name);
            let idx = usize::from(sg);
            if let Some(dst) = scripts.get_mut(idx) {
                *dst = s;
            }
            if let Some(dst) = groups.get_mut(idx) {
                *dst = groups_for(s);
            }
        }
        let hani = single("Hani");
        let hira = single("Hira");
        let kana = single("Kana");
        let hk = hira.union(kana);
        let cjk_all = hani.union(hk);
        let jpn_groups = groups_for(hira);
        let han_groups = groups_for(hani);
        if let Some(dst) = scripts.get_mut(usize::from(SG_HAN)) {
            *dst = hani;
        }
        if let Some(dst) = groups.get_mut(usize::from(SG_HAN)) {
            *dst = han_groups;
        }
        if let Some(dst) = scripts.get_mut(usize::from(SG_KANA)) {
            *dst = hira;
        }
        if let Some(dst) = groups.get_mut(usize::from(SG_KANA)) {
            *dst = jpn_groups;
        }
        Self {
            scripts,
            groups,
            hani,
            hira,
            kana,
            hk,
            cjk_all,
            jpn_groups,
            han_groups,
        }
    }
}

fn sg_cache_for(edition: Edition, word_script_groups: &[ScriptSet]) -> &'static SgScriptCache {
    static U18_CACHE: OnceLock<SgScriptCache> = OnceLock::new();
    let _ = edition;
    U18_CACHE.get_or_init(|| SgScriptCache::build(edition, word_script_groups))
}

impl MixedScriptWordsMachine {
    pub(crate) fn new(edition: Edition) -> Self {
        let tables = edition.tables();
        let word_script_groups = tables.word_script_groups;
        let all_groups = (1u32 << word_script_groups.len()) - 1;
        let restrictive = word_script_groups
            .iter()
            .fold(ScriptSet::EMPTY, |all, &group| all.union(group));
        Self {
            edition,
            word_script_groups,
            all_groups,
            restrictive,
            unspaced: tables.unspaced_scripts,
            cursive: tables.joining_scripts,
            latin: tables.scripts.latin,
            last_letter_range: (u32::MAX, 0, ScriptSet::EMPTY),
            word: None,
            fork: None,
        }
    }

    #[inline]
    fn cached_letter_scripts(&mut self, scalar: char) -> Option<ScriptSet> {
        if scalar.is_ascii_alphabetic() {
            return Some(self.latin);
        }
        let cp = u32::from(scalar);
        let (lo, hi, cached) = self.last_letter_range;
        if cp >= lo && cp <= hi {
            return Some(cached);
        }
        let (nlo, nhi, scripts) = self.edition.unicode().letter_scripts_range(scalar)?;
        self.last_letter_range = (nlo, nhi, scripts);
        Some(scripts)
    }

    #[inline]
    fn cached_word_scripts(&mut self, scalar: char) -> Option<ScriptSet> {
        let scripts = self.cached_letter_scripts(scalar)?;
        Some(adjust_greek_scripts(self.latin, scalar, scripts))
    }

    fn emit_word(
        word: WordState,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if word.failed {
            emit(
                Event::complete(word.start..word.last_end, MatchKind::MixedScriptWord),
                acct,
            )?;
        }
        Ok(())
    }

    fn resolve_fork(
        &mut self,
        enclosed: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let Some(mut fork) = self.fork.take() else {
            return Ok(());
        };
        if enclosed {
            fork.release(acct);
            self.word = Some(fork.branch_a);
            Ok(())
        } else {
            let res = Self::emit_word(fork.branch_b_prev, acct, emit)
                .and_then(|()| fork.flush_b_matches(acct, emit));
            fork.release(acct);
            self.word = Some(fork.branch_b_curr);
            res
        }
    }

    /// Seed `MixedScriptWordsMachine` with the exact non-forked word state carried out of a
    /// boring-run skim.
    #[inline]
    pub(crate) fn seed_boring_word(&mut self, w: crate::compiled_skim::BoringWord) {
        use crate::compiled_skim::{SG_HAN, SG_KANA};
        let cache = sg_cache_for(self.edition, self.word_script_groups);
        if w.failed {
            let idx = usize::from(w.sg);
            let Some(&s) = cache.scripts.get(idx) else {
                return;
            };
            self.word = Some(WordState {
                start: w.start,
                last_end: w.last_end,
                possible_scripts: None,
                possible_groups: 0,
                failed: true,
                failed_same_streak: 1,
                latest: Some(s),
            });
            return;
        }
        let (possible_scripts, possible_groups, latest) = match w.sg {
            SG_HAN | SG_KANA => {
                let mut ps = ScriptSet::EMPTY;
                if (w.cjk_ps & 4) != 0 {
                    ps = ps.union(cache.hani);
                }
                if (w.cjk_ps & 1) != 0 {
                    ps = ps.union(cache.hira);
                }
                if (w.cjk_ps & 2) != 0 {
                    ps = ps.union(cache.kana);
                }
                let groups = if w.cjk_groups_jpn_only {
                    cache.jpn_groups
                } else {
                    cache.han_groups
                };
                let latest = match w.cjk_last {
                    4 => cache.hani,
                    1 => cache.hira,
                    2 => cache.kana,
                    3 => cache.hk,
                    _ => {
                        if w.sg == SG_HAN {
                            cache.hani
                        } else {
                            cache.hira
                        }
                    }
                };
                (ps, groups, latest)
            }
            sg => {
                let idx = usize::from(sg);
                let (Some(&s), Some(&g)) = (cache.scripts.get(idx), cache.groups.get(idx)) else {
                    return;
                };
                (s, g, s)
            }
        };
        self.word = Some(WordState {
            start: w.start,
            last_end: w.last_end,
            possible_scripts: Some(possible_scripts),
            possible_groups,
            failed: false,
            failed_same_streak: 0,
            latest: Some(latest),
        });
    }

    /// Record that a failed-word skim made no progress (`consumed == 0`) so we wait another
    /// [`FAILED_WORD_SKIM_STREAK`] same-script scalars before retrying.
    #[inline]
    pub(crate) fn note_failed_skim(&mut self) {
        if let Some(word) = &mut self.word
            && word.failed
        {
            word.failed_same_streak = 0;
        }
    }

    /// End the open word, which a skimmed boring run ended without a letter of another script.
    #[inline]
    pub(crate) fn clear_word(&mut self) {
        self.word = None;
    }

    /// Exact [`BoringWord`] state when `MixedScriptWordsMachine` is inside a non-forked,
    /// non-failed single-script (or Han/Kana) word that the boring skim can safely continue.
    #[inline]
    pub(crate) fn boring_word_state(&self) -> Option<crate::compiled_skim::BoringWord> {
        use crate::compiled_skim::{
            BoringWord, SG_ARAB_JOIN, SG_ARMN, SG_BENG, SG_CYRILLIC, SG_DEVA, SG_ETHI, SG_GEOR,
            SG_GREEK, SG_GUJR, SG_GURU, SG_HAN, SG_HANG, SG_HEBR, SG_KANA, SG_KHMR, SG_KNDA,
            SG_LAOO, SG_LATIN, SG_MLYM, SG_MYMR, SG_ORYA, SG_SINH, SG_TAML, SG_TELU, SG_THAI,
            SG_TIBT,
        };
        if self.fork.is_some() {
            return None;
        }
        let w = self.word?;
        if w.failed {
            let latest = w.latest?;
            let min_streak = if !latest.is_empty() && !latest.intersects(self.unspaced) {
                FAILED_SPACED_WORD_SKIM_STREAK
            } else {
                FAILED_WORD_SKIM_STREAK
            };
            if w.failed_same_streak < min_streak {
                return None;
            }
            if latest == self.latin {
                return Some(BoringWord::failed(w.start, w.last_end, SG_LATIN));
            }
            let cache = sg_cache_for(self.edition, self.word_script_groups);
            for sg in [
                SG_CYRILLIC,
                SG_GREEK,
                SG_ARAB_JOIN,
                SG_DEVA,
                SG_BENG,
                SG_THAI,
                SG_KHMR,
                SG_HEBR,
                SG_TIBT,
                SG_ETHI,
                SG_MYMR,
                SG_HANG,
                SG_TAML,
                SG_MLYM,
                SG_KNDA,
                SG_TELU,
                SG_SINH,
                SG_GUJR,
                SG_GURU,
                SG_ORYA,
                SG_GEOR,
                SG_ARMN,
                SG_LAOO,
            ] {
                if cache.scripts.get(usize::from(sg)) == Some(&latest) {
                    return Some(BoringWord::failed(w.start, w.last_end, sg));
                }
            }
            return None;
        }
        let ps = w.possible_scripts?;
        let latest = w.latest?;
        if ps != latest {
            let cache = sg_cache_for(self.edition, self.word_script_groups);
            if latest.is_empty()
                || !latest.is_subset_of(cache.cjk_all)
                || !ps.is_subset_of(cache.cjk_all)
            {
                return None;
            }
            let mut cjk_ps = 0u8;
            if ps.intersects(cache.hira) {
                cjk_ps |= 1;
            }
            if ps.intersects(cache.kana) {
                cjk_ps |= 2;
            }
            if ps.intersects(cache.hani) {
                cjk_ps |= 4;
            }
            let jpn_only = if w.possible_groups == cache.jpn_groups {
                true
            } else if w.possible_groups == cache.han_groups {
                false
            } else {
                return None;
            };
            let (sg, cjk_last) = if latest == cache.hani {
                (SG_HAN, 4)
            } else if latest == cache.hira {
                (SG_KANA, 1)
            } else if latest == cache.kana {
                (SG_KANA, 2)
            } else if latest == cache.hk {
                (SG_KANA, 3)
            } else {
                return None;
            };
            return Some(BoringWord::cjk(
                w.start, w.last_end, sg, cjk_ps, jpn_only, cjk_last,
            ));
        }
        if ps == self.latin {
            return Some(BoringWord::simple(w.start, w.last_end, SG_LATIN));
        }
        let cache = sg_cache_for(self.edition, self.word_script_groups);
        for sg in [
            SG_CYRILLIC,
            SG_GREEK,
            SG_ARAB_JOIN,
            SG_DEVA,
            SG_BENG,
            SG_THAI,
            SG_KHMR,
            SG_HEBR,
            SG_TIBT,
            SG_ETHI,
            SG_MYMR,
            SG_HANG,
            SG_TAML,
            SG_MLYM,
            SG_KNDA,
            SG_TELU,
            SG_SINH,
            SG_GUJR,
            SG_GURU,
            SG_ORYA,
            SG_GEOR,
            SG_ARMN,
            SG_LAOO,
        ] {
            if cache.scripts.get(usize::from(sg)) == Some(&ps) {
                return Some(BoringWord::simple(w.start, w.last_end, sg));
            }
        }
        if !latest.is_empty()
            && latest.is_subset_of(cache.cjk_all)
            && ps.is_subset_of(cache.cjk_all)
        {
            let mut cjk_ps = 0u8;
            if ps.intersects(cache.hira) {
                cjk_ps |= 1;
            }
            if ps.intersects(cache.kana) {
                cjk_ps |= 2;
            }
            if ps.intersects(cache.hani) {
                cjk_ps |= 4;
            }
            let jpn_only = if w.possible_groups == cache.jpn_groups {
                true
            } else if w.possible_groups == cache.han_groups {
                false
            } else {
                return None;
            };
            let (sg, cjk_last) = if latest == cache.hani {
                (SG_HAN, 4)
            } else if latest == cache.hira {
                (SG_KANA, 1)
            } else if latest == cache.kana {
                (SG_KANA, 2)
            } else if latest == cache.hk {
                (SG_KANA, 3)
            } else {
                return None;
            };
            return Some(BoringWord::cjk(
                w.start, w.last_end, sg, cjk_ps, jpn_only, cjk_last,
            ));
        }
        None
    }

    #[inline]
    pub(crate) fn active_word_span(&self) -> Option<(usize, usize)> {
        self.word.map(|w| (w.start, w.last_end))
    }

    #[inline]
    pub(crate) fn active_fork_spans(&self) -> Option<[(usize, usize); 2]> {
        self.fork.as_ref().map(|f| {
            [
                (f.branch_a.start, f.branch_a.last_end),
                (f.branch_b_curr.start, f.branch_b_curr.last_end),
            ]
        })
    }

    #[inline]
    pub(crate) fn has_fork(&self) -> bool {
        self.fork.is_some()
    }

    #[inline]
    pub(crate) fn fork_b_start(&self) -> Option<usize> {
        self.fork.as_ref().map(|f| f.fork_start)
    }
}

impl RuleMachine for MixedScriptWordsMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        _ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        // ASCII Latin fast path when already inside a pure-Latin word.
        if scalar.is_ascii_alphabetic()
            && self.fork.is_none()
            && let Some(word) = &mut self.word
            && word.latest == Some(self.latin)
            && word.possible_scripts == Some(self.latin)
        {
            word.last_end = end;
            return Ok(());
        }

        let edition = self.edition;
        let scripts = if facts.major_category() == MajorCategory::Letter {
            self.cached_word_scripts(scalar)
        } else {
            None
        };
        let is_mark = facts.is_mark();

        // Fast path: non-forked continuation of the exact same script (clean or already failed).
        if self.fork.is_none()
            && !is_mark
            && let Some(s) = scripts
            && !s.is_empty()
            && facts.joining_type() != JoiningType::JoinCausing
            && let Some(word) = &mut self.word
            && word.latest == Some(s)
        {
            if !word.failed && word.possible_scripts == Some(s) {
                word.last_end = end;
                return Ok(());
            }
            if word.failed {
                word.last_end = end;
                word.failed_same_streak = word.failed_same_streak.saturating_add(1);
                return Ok(());
            }
        }

        if let Some(fork) = self.fork.as_mut() {
            if scripts.is_none() && !is_mark {
                if joins_word(edition, scalar) {
                    // Numbers and transparent format chars stay inside the unspaced
                    // lookahead without resolving the fork (matching `letter_after_unspaced_run`).
                    return Ok(());
                }
                self.resolve_fork(false, acct, emit)?;
                if let Some(word) = self.word.take() {
                    Self::emit_word(word, acct, emit)?;
                }
                return Ok(());
            }

            let raw_scripts = edition.unicode().letter_scripts(scalar);
            match raw_scripts {
                Some(s) if !s.is_empty() && !s.intersects(self.unspaced) => {
                    let enclosed = s.intersects(fork.before_scripts);
                    if enclosed {
                        let mut fork = self.fork.take().ok_or(Exhaustion::Internal)?;
                        fork.release(acct);
                        let joins = facts.joining_type() == JoiningType::JoinCausing;
                        if joins
                            && fork
                                .branch_a
                                .latest
                                .is_some_and(|prev| prev.intersects(self.cursive))
                        {
                            Self::emit_word(fork.branch_a, acct, emit)?;
                            return Ok(());
                        }
                        fork.branch_a.feed_scripts(
                            scripts,
                            end,
                            self.word_script_groups,
                            self.unspaced,
                            joins,
                        );
                        self.word = Some(fork.branch_a);
                        return Ok(());
                    }
                    self.resolve_fork(false, acct, emit)?;
                    return self.push_scalar(scalar, facts, _ctx, start, end, acct, emit);
                }
                None if !is_mark => {
                    self.resolve_fork(false, acct, emit)?;
                    return self.push_scalar(scalar, facts, _ctx, start, end, acct, emit);
                }
                _ => {
                    // Still inside the unspaced run (mark, empty-script letter, or unspaced letter).
                    let joins =
                        scripts.is_some() && facts.joining_type() == JoiningType::JoinCausing;
                    fork.branch_a.feed_scripts(
                        scripts,
                        end,
                        self.word_script_groups,
                        self.unspaced,
                        joins,
                    );
                    let concrete = scripts.filter(|s| !s.is_empty());
                    if let (Some(next), Some(prev)) = (concrete, fork.branch_b_curr.latest)
                        && !joins
                        && script_change_ends_word(prev, next, self.unspaced, self.restrictive)
                    {
                        if fork.branch_b_curr.failed {
                            let span = fork.branch_b_curr.start..fork.branch_b_curr.last_end;
                            fork.push_b_match(span, acct)?;
                        }
                        fork.branch_b_curr = WordState::new(start, self.all_groups);
                    }
                    fork.branch_b_curr.feed_scripts(
                        scripts,
                        end,
                        self.word_script_groups,
                        self.unspaced,
                        joins,
                    );
                    return Ok(());
                }
            }
        }

        // Normal (unforked) state machine.
        if scripts.is_none() && !is_mark {
            if let Some(word) = &mut self.word
                && joins_word(edition, scalar)
            {
                if word.failed {
                    word.failed_same_streak = word.failed_same_streak.saturating_add(1);
                }
                return Ok(());
            }
            if let Some(word) = self.word.take() {
                Self::emit_word(word, acct, emit)?;
            }
            return Ok(());
        }
        let concrete = scripts.filter(|s| !s.is_empty());
        let joins = scripts.is_some() && facts.joining_type() == JoiningType::JoinCausing;
        if joins {
            if self
                .word
                .as_ref()
                .and_then(|w| w.latest)
                .is_some_and(|prev| prev.intersects(self.cursive))
            {
                if let Some(word) = self.word.take() {
                    Self::emit_word(word, acct, emit)?;
                }
                return Ok(());
            }
        } else if let (Some(next), Some(word)) = (concrete, self.word.as_ref())
            && let Some(previous) = word.latest
            && script_change_ends_word(previous, next, self.unspaced, self.restrictive)
        {
            if !previous.intersects(self.unspaced) && next.intersects(self.unspaced) {
                let mut branch_a = *word;
                branch_a.feed_scripts(scripts, end, self.word_script_groups, self.unspaced, false);
                let branch_b_prev = *word;
                let mut branch_b_curr = WordState::new(start, self.all_groups);
                branch_b_curr.feed_scripts(
                    scripts,
                    end,
                    self.word_script_groups,
                    self.unspaced,
                    false,
                );
                self.word = None;
                self.fork = Some(UnspacedFork {
                    fork_start: start,
                    before_scripts: previous,
                    branch_a,
                    branch_b_prev,
                    branch_b_curr,
                    b_inline: [0..0, 0..0, 0..0, 0..0],
                    b_inline_len: 0,
                    b_overflow: Vec::new(),
                    b_overflow_cap: 0,
                });
                return Ok(());
            }
            if let Some(word) = self.word.take() {
                Self::emit_word(word, acct, emit)?;
            }
        }

        let word = self
            .word
            .get_or_insert_with(|| WordState::new(start, self.all_groups));
        word.feed_scripts(scripts, end, self.word_script_groups, self.unspaced, joins);
        Ok(())
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.resolve_fork(false, acct, emit)?;
        if let Some(word) = self.word.take() {
            Self::emit_word(word, acct, emit)?;
        }
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.word.is_none() && self.fork.is_none()
    }
}
