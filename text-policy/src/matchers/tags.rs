//! `tag-payloads@1`: runs of tag letters outside an RGI flag tag sequence.

use super::Event;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::accounting::Accounting;
use crate::{Edition, Exhaustion, MatchKind};

#[inline]
pub(crate) const fn tag_payload_ascii(c: char) -> Option<u8> {
    let code = c as u32;
    if code >= 0xE0020 && code <= 0xE007E {
        #[allow(clippy::cast_possible_truncation)]
        Some((code - 0xE0000) as u8)
    } else {
        None
    }
}

/// Trigger predicate for `tag-payloads@1`.
#[inline]
pub(crate) const fn tag_payloads_trigger(scalar: char) -> bool {
    tag_payload_ascii(scalar).is_some()
}

#[derive(Clone, Copy)]
struct TagRun {
    start: usize,
    after_black_flag: bool,
    ascii: [u8; 30],
    len: usize,
}

/// Resumable state machine for `tag-payloads@1`: each run of tag payload scalars, unless a black
/// flag starts it as an RGI flag tag sequence ended by `U+E007F` CANCEL TAG.
#[derive(Clone, Copy)]
pub(crate) struct TagPayloadsMachine {
    edition: Edition,
    run: Option<TagRun>,
}

impl TagPayloadsMachine {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self { edition, run: None }
    }

    #[inline]
    pub(crate) fn run_start(&self) -> Option<usize> {
        self.run.map(|run| run.start)
    }
}

impl RuleMachine for TagPayloadsMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        _facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(byte) = tag_payload_ascii(scalar) {
            let run = self.run.get_or_insert_with(|| TagRun {
                start,
                after_black_flag: ctx.prev == Some('\u{1F3F4}'),
                ascii: [0; 30],
                len: 0,
            });
            if let Some(slot) = run.ascii.get_mut(run.len) {
                *slot = byte;
            }
            run.len += 1;
            return Ok(());
        }

        if let Some(run) = self.run.take() {
            let flag = run.after_black_flag
                && scalar == '\u{E007F}'
                && run
                    .ascii
                    .get(..run.len)
                    .and_then(|id| std::str::from_utf8(id).ok())
                    .is_some_and(|id| self.edition.unicode().is_rgi_flag_id(id));
            if !flag {
                emit(
                    Event::complete(run.start..start, MatchKind::TagPayload),
                    acct,
                )?;
            }
        }
        Ok(())
    }

    fn finish(
        &mut self,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(run) = self.run.take() {
            emit(Event::complete(run.start..end, MatchKind::TagPayload), acct)?;
        }
        Ok(())
    }

    #[inline]
    fn is_idle(&self) -> bool {
        self.run.is_none()
    }
}
