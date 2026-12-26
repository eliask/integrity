//! `mixed-script-words@1`: words whose letters no single script, or allowed combination of
//! scripts, covers.

use std::ops::Range;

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

/// Transparent format characters that do not end a word for `mixed-script-words@1` or the
/// review's word scan: soft hyphen, word joiner and the three direction marks. These are the
/// non-mark format characters governed by `soft-hyphens@1`, `word-joiners@1` and
/// `direction-marks@1` (which `prose@1` permits); combining marks stay in words via `is_mark`,
/// U+200B ends words, and U+200C/U+200D are governed by `invisibles@1`.
pub(crate) const fn is_word_transparent(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{00AD}' | '\u{2060}' | '\u{200E}' | '\u{200F}' | '\u{061C}'
    )
}

/// Whether `scalar` stays inside a word that has begun: a number, an underscore, or a
/// transparent format character (soft hyphen, word joiner or direction mark), as in `a1`,
/// `v_x` or `p\u{00AD}\u{0430}\u{00AD}ypal`. A letter after it is judged with the letters before
/// it, so `a1` followed by a Cyrillic letter is one mixed-script word.
pub(crate) fn joins_word(edition: Edition, scalar: char) -> bool {
    matches!(scalar, '_' | '\u{FF3F}')
        || is_word_transparent(scalar)
        || edition.unicode().major_category(scalar) == MajorCategory::Number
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

/// Trigger predicate for `mixed-script-words@1`.
#[inline]
pub(crate) const fn mixed_script_words_trigger(facts: ScalarFacts) -> bool {
    matches!(facts.major_category(), MajorCategory::Letter) || facts.is_mark()
}

#[derive(Clone, Copy)]
struct WordState {
    start: usize,
    last_end: usize,
    possible_scripts: Option<ScriptSet>,
    possible_groups: u32,
    failed: bool,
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
            latest: None,
        }
    }

    fn feed_scripts(
        &mut self,
        scripts: Option<ScriptSet>,
        end: usize,
        word_script_groups: &[ScriptSet],
        joins: bool,
    ) {
        self.last_end = end;
        let concrete = scripts.filter(|s| !s.is_empty());
        if let Some(next) = concrete
            && !joins
        {
            self.latest = Some(next);
        }
        if let Some(scripts) = scripts
            && !scripts.is_empty()
            && !self.failed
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

/// Resumable `RuleMachine` for `mixed-script-words@1`.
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

    fn cached_letter_scripts(&mut self, scalar: char) -> Option<ScriptSet> {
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

    #[inline]
    pub(crate) fn seed_ascii_latin_word(&mut self, start: usize, last_end: usize) {
        let mut possible_groups = 0u32;
        for (i, &group) in self.word_script_groups.iter().enumerate() {
            if self.latin.intersects(group) {
                possible_groups |= 1 << i;
            }
        }
        self.word = Some(WordState {
            start,
            last_end,
            possible_scripts: Some(self.latin),
            possible_groups,
            failed: false,
            latest: Some(self.latin),
        });
    }

    /// End the open word, which a skimmed run of clean ASCII ended without a letter of another
    /// script.
    #[inline]
    pub(crate) fn clear_word(&mut self) {
        self.word = None;
    }

    /// The span from the first letter to the last of the open word if it is Latin and nothing
    /// else, so clean ASCII can continue it.
    #[inline]
    pub(crate) fn pure_latin_word_start(&self) -> Option<(usize, usize)> {
        if self.fork.is_some() {
            return None;
        }
        let w = self.word?;
        if !w.failed && w.possible_scripts == Some(self.latin) && w.latest == Some(self.latin) {
            Some((w.start, w.last_end))
        } else {
            None
        }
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

        // Fast path: non-forked continuation of the exact same script.
        if self.fork.is_none()
            && !is_mark
            && let Some(s) = scripts
            && !s.is_empty()
            && facts.joining_type() != JoiningType::JoinCausing
            && let Some(word) = &mut self.word
            && !word.failed
            && word.possible_scripts == Some(s)
            && word.latest == Some(s)
        {
            word.last_end = end;
            return Ok(());
        }

        if let Some(fork) = self.fork.as_mut() {
            if scripts.is_none() && !is_mark {
                if joins_word(edition, scalar) {
                    // Numbers, underscores and transparent format chars stay inside the unspaced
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
                        fork.branch_a
                            .feed_scripts(scripts, end, self.word_script_groups, joins);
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
                    fork.branch_a
                        .feed_scripts(scripts, end, self.word_script_groups, joins);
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
                    fork.branch_b_curr
                        .feed_scripts(scripts, end, self.word_script_groups, joins);
                    return Ok(());
                }
            }
        }

        // Normal (unforked) state machine.
        if scripts.is_none() && !is_mark {
            if self.word.is_some() && joins_word(edition, scalar) {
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
                branch_a.feed_scripts(scripts, end, self.word_script_groups, false);
                let branch_b_prev = *word;
                let mut branch_b_curr = WordState::new(start, self.all_groups);
                branch_b_curr.feed_scripts(scripts, end, self.word_script_groups, false);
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
        word.feed_scripts(scripts, end, self.word_script_groups, joins);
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
