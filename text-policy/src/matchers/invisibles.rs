//! `invisibles@1`: format and default-ignorable scalars, except where their context gives them a
//! job. Each exemption is defined here, beside the matcher that names it.

use bounded_unicode::JoiningType;

use super::context::{
    ZeroWidthSpaceContext, in_zero_width_run_pub, is_direction_mark, is_jamo_separation,
    is_mark_after_joiner, is_registered_variation, is_virama, is_word_joining_window,
    non_joiner_is_orthographic, non_joiner_unresolved, opens_text_pub, passed_by_debris_test_pub,
    zwsp_classify_with_after,
};
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use super::emoji::ListedClusterTracker;
use super::{Event, Start};
use crate::accounting::Accounting;
use crate::{Class, Edition, Exhaustion, MatchKind, range_value};

/// U+09CD BENGALI SIGN VIRAMA.
const BENGALI_VIRAMA: char = '\u{09CD}';
/// U+034F COMBINING GRAPHEME JOINER.
const CGJ: char = '\u{034F}';
/// U+05BD HEBREW POINT METEG.
const METEG: char = '\u{05BD}';
/// U+180E MONGOLIAN VOWEL SEPARATOR.
const MVS: char = '\u{180E}';

/// Whether `letter` is a letter of Hudum, the Mongolian script of Mongolian, or of Hudum Ali Gali:
/// U+1820 to U+1842, and the Ali Gali letters other than the Todo and Manchu ones. The Unicode
/// Standard limits the separated final vowel to these (section 13.5, "Special Shaping for
/// Separated Vowels").
const fn is_hudum_letter(letter: char) -> bool {
    matches!(
        letter,
        '\u{1820}'..='\u{1842}' | '\u{1880}'..='\u{1884}' | '\u{1887}'..='\u{1897}' | '\u{18A6}' | '\u{18A7}'
    )
}

/// Whether the U+180E between `(back2, back1)` and `(next, ahead2)` separates a word-final vowel.
fn separated_final_vowel_window(
    back2: Option<char>,
    back1: Option<char>,
    next: Option<char>,
    ahead2: Option<char>,
    opens: impl Fn(char) -> bool,
) -> bool {
    let letter = match back1 {
        Some('\u{180B}'..='\u{180D}' | '\u{180F}') => back2,
        other => other,
    };
    letter.is_some_and(is_hudum_letter)
        && matches!(next, Some('\u{1820}' | '\u{1821}'))
        && ahead2.is_none_or(opens)
}

/// Whether the joiner `joiner` between the consonant `letter` and `virama` asks for a form The
/// Unicode Standard documents for that script, when a consonant of the script follows the
/// virama.
fn before_virama_documented(joiner: char, letter: char, virama: char) -> bool {
    match virama {
        '\u{094D}' => joiner == '\u{200D}' && letter == '\u{0930}',
        '\u{0B4D}' => joiner == '\u{200D}',
        '\u{0C4D}' => joiner == '\u{200D}' && letter == '\u{0C30}',
        '\u{0CCD}' => joiner == '\u{200D}' && letter == '\u{0CB0}',
        '\u{0D4D}' => true,
        '\u{0DCA}' => joiner == '\u{200D}',
        _ => false,
    }
}

/// Whether `joiner` between `before` and `after` requests or blocks a documented Indic ligature.
fn ligature_request(joiner: char, before: char, after: char) -> bool {
    matches!(
        (before, after),
        ('\u{0997}', '\u{09C1}')
            | ('\u{09B0}', '\u{09C1}' | '\u{09C2}')
            | ('\u{09B6}', '\u{09C1}')
            | ('\u{09B9}', '\u{09C1}' | '\u{09C3}')
            | ('\u{0B13}', '\u{0B01}')
    ) || (joiner == '\u{200D}' && before == '\u{0905}' && after == '\u{0945}')
}

/// Why `invisibles@1` passes a format or default-ignorable scalar in its context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InvisibleExemption {
    ViramaJoiner,
    JoiningZwnj,
    WordBreakZwsp,
    RegisteredVariation,
    EmojiSequence,
    JoiningFormZwj,
    JamoSeparator,
    ReorderingCgj,
    MetegJoiner,
    ArabicLigatureControl,
    IndicLigatureControl,
    VowelSeparator,
}

impl InvisibleExemption {
    pub const ALL: [Self; 12] = [
        Self::ViramaJoiner,
        Self::JoiningZwnj,
        Self::WordBreakZwsp,
        Self::RegisteredVariation,
        Self::EmojiSequence,
        Self::JoiningFormZwj,
        Self::JamoSeparator,
        Self::ReorderingCgj,
        Self::MetegJoiner,
        Self::ArabicLigatureControl,
        Self::IndicLigatureControl,
        Self::VowelSeparator,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::ViramaJoiner => "virama-joiner",
            Self::JoiningZwnj => "joining-zwnj",
            Self::WordBreakZwsp => "word-break-zwsp",
            Self::RegisteredVariation => "registered-variation",
            Self::EmojiSequence => "emoji-sequence",
            Self::JoiningFormZwj => "joining-form-zwj",
            Self::JamoSeparator => "jamo-separator",
            Self::ReorderingCgj => "reordering-cgj",
            Self::MetegJoiner => "meteg-joiner",
            Self::ArabicLigatureControl => "arabic-ligature-control",
            Self::IndicLigatureControl => "indic-ligature-control",
            Self::VowelSeparator => "vowel-separator",
        }
    }
}

/// Trigger predicate for `invisibles@1` (requires `facts.is_cluster_start` to be populated).
#[inline]
pub(crate) fn invisibles_trigger(edition: Edition, scalar: char, facts: ScalarFacts) -> bool {
    facts.classes.contains(Class::Format)
        || facts.classes.contains(Class::DefaultIgnorable)
        || (facts.is_cluster_start && edition.unicode().is_emoji_starter(scalar))
}

#[derive(Clone, Copy)]
enum PendingInv {
    ReadySingle {
        start: usize,
        end: usize,
        kind: MatchKind,
    },
    ReadyExempt {
        start: usize,
        end: usize,
        exemption: InvisibleExemption,
    },
    TagPayload {
        start: usize,
        end: usize,
        cluster_id: u64,
    },
    Zwsp {
        start: usize,
        count: usize,
        cluster_id: u64,
        before: Option<char>,
        seen_zwsp_before: bool,
        resolved_after: Option<Option<char>>,
        emoji_selector: bool,
        mark_after_joiner: bool,
        cluster_listed: Option<bool>,
    },
    Zwnj {
        start: usize,
        count: usize,
        cluster_id: u64,
        letter_side: Option<char>,
        debris_side: Option<char>,
        after_virama: bool,
        mark_after_joiner: bool,
        emoji_selector: bool,
        resolved_debris_opens: Option<bool>,
        resolved_after_non_mark: Option<Option<char>>,
        cluster_listed: Option<bool>,
    },
    AwaitingCluster {
        start: usize,
        end: usize,
        cluster_id: u64,
        scalar: char,
        classes: crate::Classes,
        tag_payload: bool,
        mark_after_joiner: bool,
        cluster_listed: Option<bool>,
    },
}

impl PendingInv {
    #[inline]
    const fn start(&self) -> usize {
        match *self {
            Self::ReadySingle { start, .. }
            | Self::ReadyExempt { start, .. }
            | Self::TagPayload { start, .. }
            | Self::Zwsp { start, .. }
            | Self::Zwnj { start, .. }
            | Self::AwaitingCluster { start, .. } => start,
        }
    }
}

/// Resumable `RuleMachine` for `invisibles@1`.
///
/// Requires `facts.is_cluster_start` to be populated by the driver.
pub(crate) struct InvisiblesMachine {
    edition: Edition,
    start_mode: Start,
    bengali: bounded_unicode::ScriptSet,
    arabic: bounded_unicode::ScriptSet,
    hebrew: bounded_unicode::ScriptSet,
    // Lookahead window of 4 scalars on original stream
    win: [(char, ScalarFacts, usize, usize, u64); 4],
    win_len: usize,
    // Cluster tracking
    push_cluster_id: u64,
    drain_cluster_id: u64,
    in_emoji_cluster: bool,
    listed: ListedClusterTracker,
    // Context synced to the front of `win`
    seen_any: bool,
    back3: Option<char>,
    back2: Option<char>,
    back1: Option<char>,
    prev_base: Option<char>,
    // NonJoinerScan state (signature-stripped)
    nj_letter_side: Option<char>,
    nj_recent: [Option<char>; 2],
    nj_base: Option<char>,
    nj_mark_base: Option<char>,
    nj_debris_side: Option<char>,
    // ZeroWidthSpaceScan state (signature-stripped)
    zwsp_before: Option<char>,
    zwsp_seen: bool,
    // Span guards
    control_until: usize,
    pair_until: usize,
    front_offset: usize,
    // FIFO pending queue (inline 8 + metered overflow with head cursor)
    inline: [PendingInv; 8],
    inline_len: usize,
    overflow: Vec<PendingInv>,
    overflow_head: usize,
    overflow_cap: usize,
    has_unresolved_zwsp: bool,
    has_unresolved_zwnj_debris: bool,
    has_unresolved_zwnj_non_mark: bool,
    has_unresolved_cluster: bool,
}

impl InvisiblesMachine {
    pub(crate) const fn set_start_mode(&mut self, start_mode: Start) {
        self.start_mode = start_mode;
    }

    pub(crate) fn new(edition: Edition, start_mode: Start) -> Self {
        Self {
            edition,
            start_mode,
            bengali: edition.tables().scripts.bengali,
            arabic: edition.tables().scripts.arabic,
            hebrew: edition.tables().scripts.hebrew,
            win: [('\0', ScalarFacts::of(edition, '\0'), 0, 0, 0); 4],
            win_len: 0,
            push_cluster_id: 0,
            drain_cluster_id: 0,
            in_emoji_cluster: false,
            listed: ListedClusterTracker::new(edition),
            seen_any: false,
            back3: None,
            back2: None,
            back1: None,
            prev_base: None,
            nj_letter_side: None,
            nj_recent: [None, None],
            nj_base: None,
            nj_mark_base: None,
            nj_debris_side: None,
            zwsp_before: None,
            zwsp_seen: false,
            control_until: 0,
            pair_until: 0,
            front_offset: 0,
            inline: [PendingInv::ReadySingle {
                start: 0,
                end: 0,
                kind: MatchKind::TagPayload,
            }; 8],
            inline_len: 0,
            overflow: Vec::new(),
            overflow_head: 0,
            overflow_cap: 0,
            has_unresolved_zwsp: false,
            has_unresolved_zwnj_debris: false,
            has_unresolved_zwnj_non_mark: false,
            has_unresolved_cluster: false,
        }
    }

    fn seed_from_ctx(&mut self, ctx: &SharedContext) {
        self.seen_any = ctx.seen_any;
        self.back3 = ctx.prev3;
        self.back2 = ctx.prev2;
        self.back1 = ctx.prev;
        self.prev_base = ctx.prev_non_mark;
        self.nj_letter_side = ctx.prev_non_mark_non_sig;
        self.nj_recent = [ctx.prev_non_zwnj, ctx.prev2_non_zwnj];
        self.nj_base = ctx.prev_non_mark_non_zwnj;
        self.nj_mark_base = if ctx.prev_non_zwnj_is_mark {
            ctx.prev_non_mark_non_zwnj
        } else {
            None
        };
        self.nj_debris_side = ctx.prev_debris_side;
        self.zwsp_before = ctx.prev_zwsp_side;
        self.zwsp_seen = false;
    }

    fn pending_is_empty(&self) -> bool {
        self.inline_len == 0 && self.overflow_head >= self.overflow.len()
    }

    #[inline]
    pub(crate) fn pending_start(&self) -> Option<usize> {
        let win_s = (self.win_len > 0)
            .then(|| self.win.first().map(|&(_, _, s, _, _)| s))
            .flatten();
        let q_s = if self.inline_len > 0 {
            self.inline.first().map(PendingInv::start)
        } else {
            self.overflow.get(self.overflow_head).map(PendingInv::start)
        };
        match (win_s, q_s) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn push_pending(
        &mut self,
        item: PendingInv,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        // Fast path: emit immediately when queue is empty and item is ready.
        if self.pending_is_empty() {
            match item {
                PendingInv::ReadySingle { start, end, kind } => {
                    return emit(Event::complete(start..end, kind), acct);
                }
                PendingInv::ReadyExempt {
                    start,
                    end,
                    exemption,
                } => {
                    return emit(
                        Event::Exempt {
                            span: start..end,
                            exemption,
                        },
                        acct,
                    );
                }
                _ => {}
            }
        }

        // Coalesce adjacent TagPayload within the same cluster.
        let last_mut = if self.overflow_head < self.overflow.len() {
            self.overflow.last_mut()
        } else {
            self.inline_len
                .checked_sub(1)
                .and_then(|i| self.inline.get_mut(i))
        };
        if let Some(last) = last_mut {
            if let (
                PendingInv::AwaitingCluster {
                    start: ls,
                    end: le,
                    cluster_id: lc,
                    tag_payload: true,
                    cluster_listed: Some(false),
                    ..
                },
                PendingInv::TagPayload {
                    start: ns,
                    end: ne,
                    cluster_id: nc,
                },
            ) = (*last, item)
                && lc == nc
                && le == ns
            {
                *last = PendingInv::TagPayload {
                    start: ls,
                    end: ne,
                    cluster_id: lc,
                };
                return Ok(());
            }
            match (last, item) {
                (
                    PendingInv::TagPayload {
                        end: le,
                        cluster_id: lc,
                        ..
                    },
                    PendingInv::TagPayload {
                        start: ns,
                        end: ne,
                        cluster_id: nc,
                    },
                ) if *lc == nc && *le == ns => {
                    *le = ne;
                    return Ok(());
                }
                (
                    PendingInv::Zwsp {
                        start: ls,
                        count: lc,
                        cluster_id: lcid,
                        before: lb,
                        resolved_after: None,
                        cluster_listed: lcl,
                        emoji_selector: les,
                        mark_after_joiner: lmaj,
                        ..
                    },
                    PendingInv::Zwsp {
                        start: ns,
                        cluster_id: ncid,
                        before: nb,
                        resolved_after: None,
                        cluster_listed: ncl,
                        emoji_selector: nes,
                        mark_after_joiner: nmaj,
                        ..
                    },
                ) if (*lcid == ncid || (*lcl == Some(false) && ncl == Some(false)))
                    && *lb == nb
                    && *lcl == ncl
                    && *les == nes
                    && *lmaj == nmaj
                    && *ls + *lc * 3 == ns =>
                {
                    *lc += 1;
                    return Ok(());
                }
                (
                    PendingInv::Zwnj {
                        start: ls,
                        count: lc,
                        cluster_id: lcid,
                        letter_side: ll,
                        debris_side: ld,
                        after_virama: lav,
                        mark_after_joiner: lmaj,
                        emoji_selector: les,
                        resolved_debris_opens: lrdo,
                        resolved_after_non_mark: lranm,
                        cluster_listed: lcl,
                    },
                    PendingInv::Zwnj {
                        start: ns,
                        cluster_id: ncid,
                        letter_side: nl,
                        debris_side: nd,
                        after_virama: nav,
                        mark_after_joiner: nmaj,
                        emoji_selector: nes,
                        resolved_debris_opens: nrdo,
                        resolved_after_non_mark: nranm,
                        cluster_listed: ncl,
                        ..
                    },
                ) if (*lcid == ncid || (*lcl == Some(false) && ncl == Some(false)))
                    && *ll == nl
                    && *ld == nd
                    && *lav == nav
                    && *lmaj == nmaj
                    && *les == nes
                    && *lrdo == nrdo
                    && *lranm == nranm
                    && *lcl == ncl
                    && *ls + *lc * 3 == ns =>
                {
                    *lc += 1;
                    return Ok(());
                }
                _ => {}
            }
        }

        match item {
            PendingInv::Zwsp {
                resolved_after,
                cluster_listed,
                ..
            } => {
                if resolved_after.is_none() {
                    self.has_unresolved_zwsp = true;
                }
                if cluster_listed.is_none() {
                    self.has_unresolved_cluster = true;
                }
            }
            PendingInv::Zwnj {
                resolved_debris_opens,
                resolved_after_non_mark,
                cluster_listed,
                ..
            } => {
                if resolved_debris_opens.is_none() {
                    self.has_unresolved_zwnj_debris = true;
                }
                if resolved_after_non_mark.is_none() {
                    self.has_unresolved_zwnj_non_mark = true;
                }
                if cluster_listed.is_none() {
                    self.has_unresolved_cluster = true;
                }
            }
            PendingInv::AwaitingCluster { cluster_listed, .. } if cluster_listed.is_none() => {
                self.has_unresolved_cluster = true;
            }
            _ => {}
        }

        if self.inline_len < self.inline.len() && self.overflow_head >= self.overflow.len() {
            if let Some(dst) = self.inline.get_mut(self.inline_len) {
                *dst = item;
                self.inline_len += 1;
            }
            Ok(())
        } else {
            acct.push_tracked(&mut self.overflow, &mut self.overflow_cap, item)
        }
    }

    fn resolve_zwsp(&mut self, after: Option<char>) {
        if !self.has_unresolved_zwsp {
            return;
        }
        for item in self
            .inline
            .iter_mut()
            .take(self.inline_len)
            .chain(self.overflow.iter_mut().skip(self.overflow_head))
        {
            if let PendingInv::Zwsp { resolved_after, .. } = item
                && resolved_after.is_none()
            {
                *resolved_after = Some(after);
            }
        }
        self.has_unresolved_zwsp = false;
    }

    fn resolve_zwnj_debris(&mut self, opens: bool) {
        if !self.has_unresolved_zwnj_debris {
            return;
        }
        for item in self
            .inline
            .iter_mut()
            .take(self.inline_len)
            .chain(self.overflow.iter_mut().skip(self.overflow_head))
        {
            if let PendingInv::Zwnj {
                resolved_debris_opens,
                ..
            } = item
                && resolved_debris_opens.is_none()
            {
                *resolved_debris_opens = Some(opens);
            }
        }
        self.has_unresolved_zwnj_debris = false;
    }

    fn resolve_zwnj_non_mark(&mut self, after_non_mark: Option<char>) {
        if !self.has_unresolved_zwnj_non_mark {
            return;
        }
        for item in self
            .inline
            .iter_mut()
            .take(self.inline_len)
            .chain(self.overflow.iter_mut().skip(self.overflow_head))
        {
            if let PendingInv::Zwnj {
                resolved_after_non_mark,
                ..
            } = item
                && resolved_after_non_mark.is_none()
            {
                *resolved_after_non_mark = Some(after_non_mark);
            }
        }
        self.has_unresolved_zwnj_non_mark = false;
    }

    fn resolve_cluster(&mut self, cluster_id: u64, is_listed: bool) {
        if !self.has_unresolved_cluster {
            return;
        }
        let mut still_any = false;
        for item in self
            .inline
            .iter_mut()
            .take(self.inline_len)
            .chain(self.overflow.iter_mut().skip(self.overflow_head))
        {
            match item {
                PendingInv::Zwsp {
                    cluster_id: cid,
                    cluster_listed,
                    ..
                }
                | PendingInv::Zwnj {
                    cluster_id: cid,
                    cluster_listed,
                    ..
                }
                | PendingInv::AwaitingCluster {
                    cluster_id: cid,
                    cluster_listed,
                    ..
                } if cluster_listed.is_none() => {
                    if *cid == cluster_id {
                        *cluster_listed = Some(is_listed);
                    } else {
                        still_any = true;
                    }
                }
                _ => {}
            }
        }
        self.has_unresolved_cluster = still_any;
    }

    fn flush_ready(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let edition = self.edition;
        while self.inline_len > 0 {
            let Some(&first_item) = self.inline.first() else {
                break;
            };
            // Normalize a resolved tag payload at the front and coalesce any contiguous
            // same-cluster resolved tag payloads immediately following it before checking
            // readiness, so `inline_len >= 2` implies a strictly subsequent item arrived.
            let front = match first_item {
                PendingInv::TagPayload {
                    start,
                    mut end,
                    cluster_id,
                }
                | PendingInv::AwaitingCluster {
                    start,
                    mut end,
                    cluster_id,
                    tag_payload: true,
                    cluster_listed: Some(false),
                    ..
                } => {
                    while self.inline_len >= 2 {
                        let merge_end = match self.inline.get(1) {
                            Some(&PendingInv::TagPayload {
                                start: ns,
                                end: ne,
                                cluster_id: nc,
                            })
                            | Some(&PendingInv::AwaitingCluster {
                                start: ns,
                                end: ne,
                                cluster_id: nc,
                                tag_payload: true,
                                cluster_listed: Some(false),
                                ..
                            }) if nc == cluster_id && ns == end => Some(ne),
                            _ => None,
                        };
                        let Some(ne) = merge_end else {
                            break;
                        };
                        end = ne;
                        for i in 2..self.inline_len {
                            if let Some(&next) = self.inline.get(i)
                                && let Some(dst) = self.inline.get_mut(i - 1)
                            {
                                *dst = next;
                            }
                        }
                        self.inline_len -= 1;
                        if self.overflow_head < self.overflow.len() {
                            if let Some(&first_ov) = self.overflow.get(self.overflow_head)
                                && let Some(dst) = self.inline.get_mut(self.inline_len)
                            {
                                *dst = first_ov;
                                self.inline_len += 1;
                            }
                            self.overflow_head += 1;
                        }
                    }
                    let normalized = PendingInv::TagPayload {
                        start,
                        end,
                        cluster_id,
                    };
                    if let Some(slot) = self.inline.first_mut() {
                        *slot = normalized;
                    }
                    normalized
                }
                other => other,
            };
            let ready = match front {
                PendingInv::ReadySingle { .. } | PendingInv::ReadyExempt { .. } => true,
                PendingInv::TagPayload { cluster_id, .. } => {
                    eof || self.inline_len >= 2 || cluster_id != self.drain_cluster_id
                }
                PendingInv::Zwsp {
                    resolved_after,
                    cluster_listed,
                    ..
                } => resolved_after.is_some() && cluster_listed.is_some(),
                PendingInv::Zwnj {
                    resolved_debris_opens,
                    resolved_after_non_mark,
                    cluster_listed,
                    ..
                } => {
                    resolved_debris_opens.is_some()
                        && resolved_after_non_mark.is_some()
                        && cluster_listed.is_some()
                }
                PendingInv::AwaitingCluster { cluster_listed, .. } => cluster_listed.is_some(),
            };
            if !ready {
                break;
            }
            for i in 1..self.inline_len {
                if let Some(&next) = self.inline.get(i)
                    && let Some(dst) = self.inline.get_mut(i - 1)
                {
                    *dst = next;
                }
            }
            self.inline_len -= 1;
            if self.overflow_head < self.overflow.len() {
                if let Some(&first_ov) = self.overflow.get(self.overflow_head)
                    && let Some(dst) = self.inline.get_mut(self.inline_len)
                {
                    *dst = first_ov;
                    self.inline_len += 1;
                }
                self.overflow_head += 1;
            }
            match front {
                PendingInv::ReadySingle { start, end, kind } => {
                    emit(Event::complete(start..end, kind), acct)?;
                }
                PendingInv::ReadyExempt {
                    start,
                    end,
                    exemption,
                } => {
                    emit(
                        Event::Exempt {
                            span: start..end,
                            exemption,
                        },
                        acct,
                    )?;
                }
                PendingInv::TagPayload { start, end, .. } => {
                    emit(Event::complete(start..end, MatchKind::TagPayload), acct)?;
                }
                PendingInv::Zwsp {
                    start,
                    count,
                    before,
                    seen_zwsp_before,
                    resolved_after: Some(after),
                    emoji_selector,
                    mark_after_joiner,
                    cluster_listed: Some(listed),
                    ..
                } => {
                    let len = '\u{200B}'.len_utf8();
                    let classes = edition.classes('\u{200B}');
                    // Only the first of the run can follow no U+200B, so one classification
                    // serves the first and one the rest.
                    let first_ctx =
                        zwsp_classify_with_after(edition, before, after, seen_zwsp_before);
                    let rest_ctx = if seen_zwsp_before {
                        first_ctx
                    } else {
                        zwsp_classify_with_after(edition, before, after, true)
                    };
                    for i in 0..count {
                        let ctx = if i == 0 { first_ctx } else { rest_ctx };
                        let at = start + i * len;
                        let end = at + len;
                        if ctx == ZeroWidthSpaceContext::ViramaBoundary {
                            emit(
                                Event::complete(
                                    at..end,
                                    MatchKind::ViramaZeroWidthSpace { scalar: '\u{200B}' },
                                ),
                                acct,
                            )?;
                        } else if ctx == ZeroWidthSpaceContext::JamoSeparation {
                            emit(
                                Event::Exempt {
                                    span: at..end,
                                    exemption: InvisibleExemption::JamoSeparator,
                                },
                                acct,
                            )?;
                        } else if ctx == ZeroWidthSpaceContext::WordBreak {
                            emit(
                                Event::Exempt {
                                    span: at..end,
                                    exemption: InvisibleExemption::WordBreakZwsp,
                                },
                                acct,
                            )?;
                        } else if emoji_selector || listed {
                            emit(
                                Event::Exempt {
                                    span: at..end,
                                    exemption: InvisibleExemption::EmojiSequence,
                                },
                                acct,
                            )?;
                        } else if ctx == ZeroWidthSpaceContext::RepeatedWordBreak {
                            emit(
                                Event::complete(
                                    at..end,
                                    MatchKind::RepeatedWordBreak { scalar: '\u{200B}' },
                                ),
                                acct,
                            )?;
                        } else if mark_after_joiner {
                            emit(
                                Event::complete(
                                    at..end,
                                    MatchKind::MarkAfterJoiner { scalar: '\u{200B}' },
                                ),
                                acct,
                            )?;
                        } else {
                            emit(
                                Event::complete(
                                    at..end,
                                    MatchKind::Scalar {
                                        scalar: '\u{200B}',
                                        classes,
                                    },
                                ),
                                acct,
                            )?;
                        }
                    }
                }
                PendingInv::Zwnj {
                    start,
                    count,
                    letter_side,
                    debris_side,
                    after_virama,
                    mark_after_joiner,
                    emoji_selector,
                    resolved_debris_opens: Some(opens),
                    resolved_after_non_mark: Some(after_non_mark),
                    cluster_listed: Some(listed),
                    ..
                } => {
                    let len = '\u{200C}'.len_utf8();
                    let classes = edition.classes('\u{200C}');
                    let is_debris = debris_side.is_none_or(|b| opens_text_pub(edition, b)) || opens;
                    let is_ortho = !is_debris
                        && after_non_mark.is_some_and(|after| {
                            non_joiner_is_orthographic(edition, letter_side, after)
                        });
                    for i in 0..count {
                        let at = start + i * len;
                        let end = at + len;
                        let exemption = if after_virama && !is_debris {
                            Some(InvisibleExemption::ViramaJoiner)
                        } else if is_ortho {
                            Some(InvisibleExemption::JoiningZwnj)
                        } else if emoji_selector || listed {
                            Some(InvisibleExemption::EmojiSequence)
                        } else {
                            None
                        };
                        if let Some(exemption) = exemption {
                            emit(
                                Event::Exempt {
                                    span: at..end,
                                    exemption,
                                },
                                acct,
                            )?;
                        } else if mark_after_joiner {
                            emit(
                                Event::complete(
                                    at..end,
                                    MatchKind::MarkAfterJoiner { scalar: '\u{200C}' },
                                ),
                                acct,
                            )?;
                        } else {
                            emit(
                                Event::complete(
                                    at..end,
                                    MatchKind::Scalar {
                                        scalar: '\u{200C}',
                                        classes,
                                    },
                                ),
                                acct,
                            )?;
                        }
                    }
                }
                PendingInv::AwaitingCluster {
                    start,
                    end,
                    cluster_id,
                    scalar,
                    classes,
                    tag_payload,
                    mark_after_joiner,
                    cluster_listed: Some(listed),
                } => {
                    if listed {
                        emit(
                            Event::Exempt {
                                span: start..end,
                                exemption: InvisibleExemption::EmojiSequence,
                            },
                            acct,
                        )?;
                    } else if tag_payload {
                        let mut merged_end = end;
                        while let Some(&PendingInv::AwaitingCluster {
                            start: ns,
                            end: ne,
                            cluster_id: ncid,
                            tag_payload: true,
                            cluster_listed: Some(false),
                            ..
                        }) = self.inline.first()
                            && ncid == cluster_id
                            && ns == merged_end
                        {
                            merged_end = ne;
                            for i in 1..self.inline_len {
                                if let Some(&next) = self.inline.get(i)
                                    && let Some(dst) = self.inline.get_mut(i - 1)
                                {
                                    *dst = next;
                                }
                            }
                            self.inline_len -= 1;
                            if self.overflow_head < self.overflow.len() {
                                if let Some(&first_ov) = self.overflow.get(self.overflow_head)
                                    && let Some(dst) = self.inline.get_mut(self.inline_len)
                                {
                                    *dst = first_ov;
                                    self.inline_len += 1;
                                }
                                self.overflow_head += 1;
                            }
                        }
                        emit(
                            Event::complete(start..merged_end, MatchKind::TagPayload),
                            acct,
                        )?;
                    } else if mark_after_joiner {
                        emit(
                            Event::complete(start..end, MatchKind::MarkAfterJoiner { scalar }),
                            acct,
                        )?;
                    } else {
                        emit(
                            Event::complete(start..end, MatchKind::Scalar { scalar, classes }),
                            acct,
                        )?;
                    }
                }
                _ => {}
            }
        }
        if self.pending_is_empty() {
            self.overflow_head = 0;
            if self.overflow_cap > 0 {
                acct.release_tracked_vec(&mut self.overflow, &mut self.overflow_cap);
            }
        }
        Ok(())
    }

    fn arabic_letter(&self, c: char) -> bool {
        self.edition
            .unicode()
            .letter_scripts(c)
            .is_some_and(|scripts| scripts.intersects(self.arabic))
    }

    fn joins_right(&self, c: char) -> bool {
        self.arabic_letter(c)
            && matches!(
                self.edition.unicode().joining_type(c),
                JoiningType::Dual | JoiningType::Right
            )
    }

    #[allow(clippy::indexing_slicing)] // All accesses are bounded by `self.win_len <= 4`.
    fn drain_window(
        &mut self,
        eof: bool,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let edition = self.edition;
        let unicode = edition.unicode();
        while self.win_len > 0 {
            let (scalar, facts, at, end, cid) = self.win[0];
            if !eof && self.win_len < 4 {
                // Only wait if `scalar` needs lookahead.
                let needs = matches!(
                    scalar,
                    '\u{200C}'
                        | '\u{200D}'
                        | '\u{2060}'
                        | '\u{034F}'
                        | '\u{180E}'
                        | '\u{FE0E}'
                        | '\u{FE0F}'
                );
                if needs {
                    break;
                }
            }
            let next = (self.win_len > 1).then(|| self.win[1].0);
            let ahead2 = (self.win_len > 2).then(|| self.win[2].0);
            let ahead3 = (self.win_len > 3).then(|| self.win[3].0);
            let next_is_cluster_start = self.win_len > 1 && self.win[1].4 != cid;
            let cluster_ends_here = (eof && self.win_len == 1) || next_is_cluster_start;
            let is_first_in_cluster = facts.is_cluster_start;
            let signature = !self.seen_any
                && at == 0
                && self.start_mode == Start::Input
                && scalar == '\u{FEFF}';
            self.seen_any = true;
            self.front_offset = end;

            // Resolve pending deferred runs BEFORE advancing state on `scalar`.
            if !signature {
                if self.has_unresolved_zwsp && !in_zero_width_run_pub(scalar) {
                    self.resolve_zwsp(Some(scalar));
                }
                if self.has_unresolved_zwnj_debris && !passed_by_debris_test_pub(edition, scalar) {
                    self.resolve_zwnj_debris(opens_text_pub(edition, scalar));
                }
                if self.has_unresolved_zwnj_non_mark && !facts.is_mark() {
                    self.resolve_zwnj_non_mark(Some(scalar));
                }
            }
            self.flush_ready(false, acct, emit)?;

            // Advance `ListedClusterTracker` for this cluster.
            if is_first_in_cluster {
                let prev_cid = self.drain_cluster_id;
                self.drain_cluster_id = cid;
                if self.in_emoji_cluster {
                    self.resolve_cluster(prev_cid, self.listed.is_listed());
                    self.in_emoji_cluster = false;
                }
                if edition.unicode().is_emoji_starter(scalar) {
                    self.in_emoji_cluster = true;
                    self.listed.reset();
                    self.listed.push(scalar);
                    if self.listed.is_definitely_not_listed() {
                        self.resolve_cluster(cid, false);
                    }
                }
            } else if self.in_emoji_cluster {
                self.listed.push(scalar);
                if self.listed.is_definitely_not_listed() {
                    self.resolve_cluster(cid, false);
                }
            }

            let classes = facts.classes;
            let tag_payload = classes.contains(Class::TagPayload);
            let prev_scalar = self.back1;

            let is_invisible = (classes.contains(Class::Format)
                || classes.contains(Class::DefaultIgnorable))
                && scalar != '\u{00AD}'
                && !is_direction_mark(scalar)
                && !range_value(edition.tables().prepended_concatenation_marks, scalar);

            if is_invisible {
                let word_joiner = scalar == '\u{2060}'
                    && is_word_joining_window(
                        edition, self.back3, self.back2, self.back1, next, ahead2, ahead3,
                    );
                if !word_joiner && at >= self.pair_until {
                    let after_virama = matches!(scalar, '\u{200C}' | '\u{200D}')
                        && prev_scalar.is_some_and(|c| is_virama(edition, c));
                    let pair = after_virama
                        && matches!(
                            (scalar, next),
                            ('\u{200D}', Some('\u{200C}')) | ('\u{200C}', Some('\u{200D}'))
                        );
                    if pair {
                        self.pair_until = end + next.map_or(0, char::len_utf8);
                        self.push_pending(
                            PendingInv::ReadySingle {
                                start: at,
                                end: self.pair_until,
                                kind: MatchKind::ViramaJoinerPair,
                            },
                            acct,
                            emit,
                        )?;
                    } else {
                        let unresolved = if scalar == '\u{200C}' {
                            non_joiner_unresolved(
                                edition,
                                self.nj_recent[0],
                                self.nj_recent[1],
                                self.nj_mark_base,
                            )
                            .map(|sp| match sp {
                                super::context::Unresolved::ViramaJoinerPair => {
                                    MatchKind::ViramaJoinerPair
                                }
                                super::context::Unresolved::Chillu => {
                                    MatchKind::ChilluNonJoiner { scalar }
                                }
                                super::context::Unresolved::OlChiki => {
                                    MatchKind::OlChikiNonJoiner { scalar }
                                }
                                super::context::Unresolved::SinhalaVowelSign => {
                                    MatchKind::SinhalaVowelSignNonJoiner { scalar }
                                }
                            })
                        } else {
                            None
                        };

                        if let Some(kind) = unresolved {
                            self.push_pending(
                                PendingInv::ReadySingle {
                                    start: at,
                                    end,
                                    kind,
                                },
                                acct,
                                emit,
                            )?;
                        } else if scalar == '\u{200B}' {
                            #[cfg(feature = "emoji-data")]
                            let emoji_selector = false;
                            #[cfg(not(feature = "emoji-data"))]
                            let emoji_selector = false;
                            let cluster_listed = if self.in_emoji_cluster {
                                if cluster_ends_here {
                                    Some(self.listed.is_listed())
                                } else if self.listed.is_definitely_not_listed() {
                                    Some(false)
                                } else {
                                    None
                                }
                            } else {
                                Some(false)
                            };
                            self.push_pending(
                                PendingInv::Zwsp {
                                    start: at,
                                    count: 1,
                                    cluster_id: cid,
                                    before: self.zwsp_before,
                                    seen_zwsp_before: self.zwsp_seen,
                                    resolved_after: None,
                                    emoji_selector,
                                    mark_after_joiner: false,
                                    cluster_listed,
                                },
                                acct,
                                emit,
                            )?;
                        } else {
                            let opens = |c: char| opens_text_pub(edition, c);
                            let before_bengali_virama = scalar == '\u{200D}'
                                && next == Some(BENGALI_VIRAMA)
                                && prev_scalar.is_some_and(|c| {
                                    unicode
                                        .letter_scripts(c)
                                        .is_some_and(|scripts| scripts.intersects(self.bengali))
                                });
                            let joining_form = scalar == '\u{200D}'
                                && ((self.prev_base.is_some_and(|c| {
                                    unicode.joining_type(c) == JoiningType::Dual
                                }) && next.is_none_or(opens))
                                    || (prev_scalar.is_none_or(opens)
                                        && next.is_some_and(|n| self.joins_right(n))));
                            let control = if at < self.control_until {
                                matches!(scalar, '\u{200C}' | '\u{200D}')
                            } else if scalar == '\u{200D}'
                                && self.prev_base.is_some_and(|c| {
                                    self.arabic_letter(c)
                                        && unicode.joining_type(c) == JoiningType::Dual
                                })
                            {
                                let seq = match (next, ahead2) {
                                    (Some(letter), _) if self.joins_right(letter) => Some(0),
                                    (Some('\u{200C}'), Some(letter))
                                        if self.arabic_letter(letter) =>
                                    {
                                        Some('\u{200C}'.len_utf8())
                                    }
                                    (Some('\u{200C}'), Some('\u{200D}'))
                                        if ahead3
                                            .is_some_and(|letter| self.joins_right(letter)) =>
                                    {
                                        Some('\u{200C}'.len_utf8() + '\u{200D}'.len_utf8())
                                    }
                                    _ => None,
                                };
                                if let Some(len) = seq {
                                    self.control_until = end + len;
                                }
                                seq.is_some()
                            } else {
                                false
                            };
                            let before_virama = matches!(scalar, '\u{200C}' | '\u{200D}')
                                && prev_scalar.is_some_and(|letter| {
                                    next.zip(ahead2).is_some_and(|(virama, after)| {
                                        before_virama_documented(scalar, letter, virama)
                                            && [letter, after].iter().all(|&c| {
                                                unicode
                                                    .letter_scripts(c)
                                                    .zip(unicode.mark_scripts(virama))
                                                    .is_some_and(|(l, m)| l.intersects(m))
                                            })
                                    })
                                });
                            let bengali_consonant = |c: char| {
                                matches!(
                                    c,
                                    '\u{0995}'..='\u{09B9}'
                                        | '\u{09CE}'
                                        | '\u{09DC}'..='\u{09DF}'
                                        | '\u{09F0}'
                                        | '\u{09F1}'
                                )
                            };
                            let indic_ligature = matches!(scalar, '\u{200C}' | '\u{200D}')
                                && prev_scalar.zip(next).is_some_and(|(before, after)| {
                                    ligature_request(scalar, before, after)
                                        || (scalar == '\u{200C}'
                                            && matches!(before, '\u{1CF5}' | '\u{1CF6}')
                                            && bengali_consonant(after))
                                });
                            let meteg = matches!(scalar, '\u{200C}' | '\u{200D}')
                                && next == Some(METEG)
                                && prev_scalar.is_some_and(|c| {
                                    c != METEG
                                        && unicode.combining_class(c) > 0
                                        && unicode
                                            .mark_scripts(c)
                                            .is_some_and(|scripts| scripts.intersects(self.hebrew))
                                });
                            let reordering = scalar == CGJ
                                && prev_scalar.zip(next).is_some_and(|(before, after)| {
                                    let (b, a) = (
                                        unicode.combining_class(before),
                                        unicode.combining_class(after),
                                    );
                                    a > 0 && b > a
                                });
                            let vowel_separator = scalar == MVS
                                && separated_final_vowel_window(
                                    self.back2, self.back1, next, ahead2, opens,
                                );
                            let mark_after_joiner = matches!(scalar, '\u{200C}' | '\u{200D}')
                                && is_mark_after_joiner(edition, self.prev_base, next);
                            #[cfg(feature = "emoji-data")]
                            let emoji_selector = !is_first_in_cluster
                                && cluster_ends_here
                                && matches!(scalar, '\u{FE0E}' | '\u{FE0F}')
                                && prev_scalar
                                    .is_some_and(|c| range_value(edition.tables().emoji, c));
                            #[cfg(not(feature = "emoji-data"))]
                            let emoji_selector = false;

                            // Non-ZWNJ immediate exemptions (for U+200C, `after_virama` waits for
                            // the debris test in `PendingInv::Zwnj`).
                            let imm_exemption = if (scalar == '\u{200D}' && after_virama)
                                || before_bengali_virama
                                || before_virama
                            {
                                Some(InvisibleExemption::ViramaJoiner)
                            } else if joining_form {
                                Some(InvisibleExemption::JoiningFormZwj)
                            } else if control {
                                Some(InvisibleExemption::ArabicLigatureControl)
                            } else if indic_ligature {
                                Some(InvisibleExemption::IndicLigatureControl)
                            } else if meteg {
                                Some(InvisibleExemption::MetegJoiner)
                            } else if reordering {
                                Some(InvisibleExemption::ReorderingCgj)
                            } else if vowel_separator {
                                Some(InvisibleExemption::VowelSeparator)
                            } else if scalar == '\u{2060}' && is_jamo_separation(prev_scalar, next)
                            {
                                Some(InvisibleExemption::JamoSeparator)
                            } else if !is_first_in_cluster
                                && classes.contains(Class::VariationSelector)
                                && prev_scalar
                                    .is_some_and(|b| is_registered_variation(edition, b, scalar))
                            {
                                Some(InvisibleExemption::RegisteredVariation)
                            } else if emoji_selector {
                                Some(InvisibleExemption::EmojiSequence)
                            } else {
                                None
                            };

                            if let Some(exemption) = imm_exemption {
                                self.push_pending(
                                    PendingInv::ReadyExempt {
                                        start: at,
                                        end,
                                        exemption,
                                    },
                                    acct,
                                    emit,
                                )?;
                            } else if scalar == '\u{200C}' {
                                let next_is_mark = next.is_some_and(|n| unicode.is_mark(n));
                                let cluster_listed = if self.in_emoji_cluster {
                                    if cluster_ends_here {
                                        Some(self.listed.is_listed())
                                    } else if self.listed.is_definitely_not_listed() {
                                        Some(false)
                                    } else {
                                        None
                                    }
                                } else {
                                    Some(false)
                                };
                                if next_is_mark {
                                    // BeforeMark: never Debris, never Orthographic.
                                    if after_virama {
                                        self.push_pending(
                                            PendingInv::ReadyExempt {
                                                start: at,
                                                end,
                                                exemption: InvisibleExemption::ViramaJoiner,
                                            },
                                            acct,
                                            emit,
                                        )?;
                                    } else {
                                        self.push_pending(
                                            PendingInv::AwaitingCluster {
                                                start: at,
                                                end,
                                                cluster_id: cid,
                                                scalar,
                                                classes,
                                                tag_payload: false,
                                                mark_after_joiner,
                                                cluster_listed,
                                            },
                                            acct,
                                            emit,
                                        )?;
                                    }
                                } else {
                                    let could_be_ortho = next.is_some_and(|after| {
                                        non_joiner_is_orthographic(
                                            edition,
                                            self.nj_letter_side,
                                            after,
                                        )
                                    });
                                    let debris_known_left = self
                                        .nj_debris_side
                                        .is_none_or(|b| opens_text_pub(edition, b));
                                    let resolved_debris_opens = if debris_known_left
                                        || (!after_virama && !could_be_ortho)
                                    {
                                        Some(debris_known_left)
                                    } else {
                                        None
                                    };
                                    self.push_pending(
                                        PendingInv::Zwnj {
                                            start: at,
                                            count: 1,
                                            cluster_id: cid,
                                            letter_side: self.nj_letter_side,
                                            debris_side: self.nj_debris_side,
                                            after_virama,
                                            mark_after_joiner,
                                            emoji_selector,
                                            resolved_debris_opens,
                                            resolved_after_non_mark: Some(next),
                                            cluster_listed,
                                        },
                                        acct,
                                        emit,
                                    )?;
                                }
                            } else {
                                let cluster_listed = if self.in_emoji_cluster {
                                    if cluster_ends_here {
                                        Some(self.listed.is_listed())
                                    } else if self.listed.is_definitely_not_listed() {
                                        Some(false)
                                    } else {
                                        None
                                    }
                                } else {
                                    Some(false)
                                };
                                if cluster_listed == Some(true) {
                                    self.push_pending(
                                        PendingInv::ReadyExempt {
                                            start: at,
                                            end,
                                            exemption: InvisibleExemption::EmojiSequence,
                                        },
                                        acct,
                                        emit,
                                    )?;
                                } else if cluster_listed == Some(false) && tag_payload {
                                    self.push_pending(
                                        PendingInv::TagPayload {
                                            start: at,
                                            end,
                                            cluster_id: cid,
                                        },
                                        acct,
                                        emit,
                                    )?;
                                } else {
                                    self.push_pending(
                                        PendingInv::AwaitingCluster {
                                            start: at,
                                            end,
                                            cluster_id: cid,
                                            scalar,
                                            classes,
                                            tag_payload,
                                            mark_after_joiner,
                                            cluster_listed,
                                        },
                                        acct,
                                        emit,
                                    )?;
                                }
                            }
                        }
                    }
                }
            }

            if cluster_ends_here && self.in_emoji_cluster {
                self.resolve_cluster(cid, self.listed.is_listed());
                self.in_emoji_cluster = false;
            }
            self.flush_ready(false, acct, emit)?;

            // Advance context after classifying `scalar`.
            if !signature {
                let is_mark = facts.is_mark();
                if scalar != '\u{200C}' {
                    self.nj_recent = [Some(scalar), self.nj_recent[0]];
                    self.nj_mark_base = if is_mark { self.nj_base } else { None };
                    if !is_mark {
                        self.nj_base = Some(scalar);
                    }
                }
                if !is_mark {
                    self.nj_letter_side = Some(scalar);
                    if !passed_by_debris_test_pub(edition, scalar) {
                        self.nj_debris_side = Some(scalar);
                    }
                }
                if in_zero_width_run_pub(scalar) {
                    self.zwsp_seen |= scalar == '\u{200B}';
                } else {
                    self.zwsp_before = Some(scalar);
                    self.zwsp_seen = false;
                }
            }
            self.back3 = self.back2;
            self.back2 = self.back1;
            self.back1 = Some(scalar);
            if !facts.is_mark() {
                self.prev_base = Some(scalar);
            }
            for i in 1..self.win_len {
                self.win[i - 1] = self.win[i];
            }
            self.win_len -= 1;
        }
        Ok(())
    }
}

impl RuleMachine for InvisiblesMachine {
    #[allow(clippy::indexing_slicing)] // `self.win_len < 4` is maintained by `drain_window`.
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if self.is_idle() {
            self.seed_from_ctx(ctx);
        }
        if facts.is_cluster_start {
            self.push_cluster_id = self.push_cluster_id.wrapping_add(1);
        }
        let cid = self.push_cluster_id;
        self.win[self.win_len] = (scalar, facts, start, end, cid);
        self.win_len += 1;
        self.drain_window(false, acct, emit)
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.drain_window(true, acct, emit)?;
        if self.in_emoji_cluster {
            self.resolve_cluster(self.drain_cluster_id, self.listed.is_listed());
            self.in_emoji_cluster = false;
        }
        self.resolve_zwsp(None);
        self.resolve_zwnj_debris(true);
        self.resolve_zwnj_non_mark(None);
        self.flush_ready(true, acct, emit)
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.win_len == 0
            && !self.in_emoji_cluster
            && self.pending_is_empty()
            && self.control_until <= self.front_offset
            && self.pair_until <= self.front_offset
    }
}
