//! `non-nfc@1`: stream-safe 64-scalar window with O(1) canonical-order + composition fallback
//! for match-only callers, and metered `normalization_changes` replacement emission for repairs.

use bounded_unicode::NormalizationScratch;

use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use super::marks::visit_nfd_leaves;
use super::{Event, Replacement};
use crate::accounting::{Accounting, AccountingMatchMeter};
use crate::{Edition, Exhaustion, MatchKind};

const NON_NFC_SMALL_CAP: usize = 64;

/// Conservative trigger predicate for `non-nfc@1`.
#[inline]
pub(crate) fn non_nfc_trigger(edition: Edition, scalar: char, facts: ScalarFacts) -> bool {
    !facts.is_nfc_quick_check_yes()
        || facts.is_mark()
        || (!scalar.is_ascii() && edition.unicode().combining_class(scalar) != 0)
}

/// Resumable match-only `RuleMachine` for `non-nfc@1`.
///
/// Single `NFC_QC=Yes` starters never wake the machine (0 heap allocations on already-NFC text).
/// Segments up to 64 scalars are checked with one reused metered buffer and
/// `NormalizationScratch`; longer segments transition to O(1) streaming canonical-ordering and
/// composition verification.
pub(crate) struct NonNfcMachine {
    edition: Edition,
    in_segment: bool,
    seg_start: usize,
    seg_end: usize,
    small: String,
    small_cap: usize,
    small_chars: usize,
    scratch: NormalizationScratch,
    streaming: bool,
    stream_changed: bool,
    stream_starter: Option<char>,
    stream_last_ccc: u8,
}

impl NonNfcMachine {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            in_segment: false,
            seg_start: 0,
            seg_end: 0,
            small: String::new(),
            small_cap: 0,
            small_chars: 0,
            scratch: NormalizationScratch::new(),
            streaming: false,
            stream_changed: false,
            stream_starter: None,
            stream_last_ccc: 0,
        }
    }

    pub(crate) fn release_scratch(&mut self, acct: &mut Accounting<'_>) {
        if self.small_cap > 0 {
            acct.release_tracked_string(&mut self.small, &mut self.small_cap);
        } else {
            self.small.clear();
        }
        let mut meter = AccountingMatchMeter(acct);
        self.scratch.release(&mut meter);
    }

    fn flush_segment(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.in_segment {
            return Ok(());
        }
        self.in_segment = false;
        let changed = if self.streaming {
            self.stream_changed
        } else {
            let mut meter = AccountingMatchMeter(acct);
            self.scratch.clear();
            let composed =
                self.edition
                    .unicode()
                    .nfc_into_scratch(&self.small, &mut meter, &mut self.scratch)?;
            !self.small.chars().eq(composed.iter().copied())
        };
        let seg_start = self.seg_start;
        let seg_end = self.seg_end;
        // Keep the single metered `small` and `scratch` buffers alive for the duration of the
        // call to avoid per-segment alloc/free churn.
        self.small.clear();
        self.small_chars = 0;
        self.streaming = false;
        self.stream_changed = false;
        self.stream_starter = None;
        self.stream_last_ccc = 0;
        if changed {
            emit(Event::complete(seg_start..seg_end, MatchKind::NonNfc), acct)?;
        }
        Ok(())
    }

    fn feed_streaming_scalar(&mut self, scalar: char) -> Result<(), Exhaustion> {
        if self.stream_changed {
            return Ok(());
        }
        let unicode = self.edition.unicode();
        if !unicode.is_nfc_quick_check_yes(scalar) {
            // In streaming mode (only entered after > 64 scalars), check whether this scalar's
            // own single-scalar NFC differs or if it merges/reorders with the stream.
            if unicode.combining_class(scalar) == 0 {
                // Non-QC-Yes starter: decompose and check each leaf.
            }
        }
        visit_nfd_leaves(self.edition, scalar, 0, &mut |leaf| {
            if self.stream_changed {
                return Ok(());
            }
            let ccc = unicode.combining_class(leaf);
            if ccc == 0 {
                if self.stream_last_ccc == 0
                    && let Some(st) = self.stream_starter
                    && unicode
                        .compose_pair(st, leaf)
                        .map_err(|_| Exhaustion::Internal)?
                        .is_some()
                {
                    self.stream_changed = true;
                    return Ok(());
                }
                self.stream_starter = Some(leaf);
                self.stream_last_ccc = 0;
            } else {
                if ccc < self.stream_last_ccc {
                    self.stream_changed = true;
                    return Ok(());
                }
                if (self.stream_last_ccc == 0 || self.stream_last_ccc < ccc)
                    && let Some(st) = self.stream_starter
                    && unicode
                        .compose_pair(st, leaf)
                        .map_err(|_| Exhaustion::Internal)?
                        .is_some()
                {
                    self.stream_changed = true;
                    return Ok(());
                }
                self.stream_last_ccc = ccc;
            }
            Ok(())
        })
    }

    fn push_seg_char(
        &mut self,
        ch: char,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if !self.in_segment {
            self.in_segment = true;
            self.seg_start = start;
        }
        self.seg_end = end;
        if !self.streaming {
            if self.small_chars < NON_NFC_SMALL_CAP {
                let mut buf = [0u8; 4];
                acct.push_str_tracked(
                    &mut self.small,
                    &mut self.small_cap,
                    ch.encode_utf8(&mut buf),
                )?;
                self.small_chars += 1;
                return Ok(());
            }
            // Transition to exact O(1) streaming mode for segments longer than 64 scalars.
            self.streaming = true;
            let unicode = self.edition.unicode();
            let mut meter = AccountingMatchMeter(acct);
            self.scratch.clear();
            let composed = unicode.nfc_into_scratch(&self.small, &mut meter, &mut self.scratch)?;
            if !self.small.chars().eq(composed.iter().copied()) {
                self.stream_changed = true;
            } else {
                let mut starter = None;
                let mut last_ccc = 0u8;
                for &c in composed {
                    if unicode.combining_class(c) == 0 {
                        starter = Some(c);
                        last_ccc = 0;
                    }
                    visit_nfd_leaves(self.edition, c, 0, &mut |leaf| {
                        let ccc = unicode.combining_class(leaf);
                        if ccc > 0 {
                            last_ccc = ccc;
                        }
                        Ok(())
                    })?;
                }
                self.stream_starter = starter;
                self.stream_last_ccc = last_ccc;
            }
            self.release_scratch(acct);
        }
        self.feed_streaming_scalar(ch)
    }
}

impl RuleMachine for NonNfcMachine {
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
        let is_starter_yes =
            facts.is_nfc_quick_check_yes() && self.edition.unicode().combining_class(scalar) == 0;
        if is_starter_yes {
            self.flush_segment(acct, emit)?;
            return Ok(());
        }
        if !self.in_segment
            && let Some(prev) = ctx.prev
            && self.edition.unicode().is_nfc_quick_check_yes(prev)
            && self.edition.unicode().combining_class(prev) == 0
        {
            // Seed the segment with the preceding NFC_QC=Yes starter (which was skipped while idle).
            self.push_seg_char(prev, ctx.prev_start, start, acct)?;
        }
        self.push_seg_char(scalar, start, end, acct)
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let res = self.flush_segment(acct, emit);
        self.release_scratch(acct);
        res
    }

    #[inline]
    fn is_idle(&self) -> bool {
        !self.in_segment
    }
}

impl NonNfcMachine {
    #[inline]
    pub(crate) const fn segment_start(&self) -> Option<usize> {
        if self.in_segment {
            Some(self.seg_start)
        } else {
            None
        }
    }
}

/// `non-nfc@1` with normalized replacement text for repairs (`profile/rewrite.rs`, `transform`).
pub(super) fn non_nfc_with_replacement(
    edition: Edition,
    text: &str,
    acct: &mut Accounting<'_>,
    sink: &mut dyn FnMut(Event<'_>, &mut Accounting<'_>) -> Result<(), Exhaustion>,
) -> Result<(), Exhaustion> {
    let mut meter = AccountingMatchMeter(acct);
    edition
        .unicode()
        .normalization_changes(text, true, &mut meter, |change, meter| {
            let event = Event::Complete {
                span: change.start()..change.start() + change.source().len(),
                kind: MatchKind::NonNfc,
                replacement: Some(Replacement::Normalized {
                    scalars: change.normalized_scalars(),
                    utf8_len: change.normalized_utf8_len(),
                }),
            };
            sink(event, meter.0)
        })
}
