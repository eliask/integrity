//! `blank-substitutes@1`: characters that display as blank but are neither whitespace nor
//! default ignorable, outside the writing that uses them; and the blank-rendering class that
//! `blank@1` reads.

use bounded_unicode::ScriptSet;

use super::Event;
use super::context::resolve_script_set;
use super::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::accounting::Accounting;
use crate::{Class, Edition, Exhaustion, MatchKind};

/// The writing that uses a blank glyph.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Writing {
    /// Braille text: beside a non-blank Braille pattern.
    Braille,
    /// Musical notation: the base of the combining mark after it.
    Music,
    /// Egyptian hieroglyphic text: beside an Egyptian hieroglyph.
    Egyptian,
}

/// The characters that the Unicode Standard says display blank but that are neither
/// `White_Space` nor `Default_Ignorable_Code_Point`, with the writing that uses each:
///
/// - U+2800 BRAILLE PATTERN BLANK, the Braille pattern with no dots (section 21.1, "Braille");
/// - U+1D159 MUSICAL SYMBOL NULL NOTEHEAD, which "has no distinct visual appearance of its own"
///   and carries stems and flags (section 21.2, "Western Musical Symbols");
/// - U+13441 EGYPTIAN HIEROGLYPH FULL BLANK and U+13442 HALF BLANK, which "are rendered as
///   whitespace" (section 11.4.3, "Editorial Marks").
///
/// <https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-21/> ·
/// <https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-11/>
const fn blank_glyph(scalar: char) -> Option<Writing> {
    match scalar {
        '\u{2800}' => Some(Writing::Braille),
        '\u{1D159}' => Some(Writing::Music),
        '\u{13441}' | '\u{13442}' => Some(Writing::Egyptian),
        _ => None,
    }
}

/// Trigger predicate for `blank-substitutes@1`.
#[inline]
pub(crate) const fn blank_substitutes_trigger(scalar: char) -> bool {
    blank_glyph(scalar).is_some()
}

/// Whether `scalar` displays blank: whitespace, a default ignorable code point, which displays
/// as nothing (the Hangul fillers among them), or one of the blank glyphs above.
#[inline]
pub(super) const fn is_blank_rendering(scalar: char, facts: ScalarFacts) -> bool {
    facts.classes.contains(Class::WhiteSpace)
        || facts.classes.contains(Class::DefaultIgnorable)
        || blank_glyph(scalar).is_some()
}

#[derive(Clone, Copy)]
struct EgypRun {
    is_half: bool,
    count: usize,
}

enum BlankRun {
    Idle,
    Music {
        start: usize,
        end: usize,
    },
    Braille {
        start: usize,
        count: usize,
        prev_beside: bool,
    },
    Egyptian {
        start: usize,
        prev_beside: bool,
        inline: [EgypRun; 4],
        inline_len: usize,
        overflow: Vec<EgypRun>,
        overflow_cap: usize,
    },
}

/// Resumable `RuleMachine` for `blank-substitutes@1`.
pub(crate) struct BlankSubstitutesMachine {
    edition: Edition,
    egyptian: ScriptSet,
    run: BlankRun,
}

impl BlankSubstitutesMachine {
    pub(crate) fn new(edition: Edition) -> Self {
        Self {
            edition,
            egyptian: resolve_script_set(edition, &["Egyp"]),
            run: BlankRun::Idle,
        }
    }

    #[inline]
    pub(crate) const fn pending_start(&self) -> Option<usize> {
        match self.run {
            BlankRun::Idle => None,
            BlankRun::Music { start, .. }
            | BlankRun::Braille { start, .. }
            | BlankRun::Egyptian { start, .. } => Some(start),
        }
    }

    fn beside(&self, writing: Writing, scalar: char) -> bool {
        match writing {
            Writing::Braille => matches!(scalar, '\u{2801}'..='\u{28FF}'),
            Writing::Egyptian => {
                blank_glyph(scalar).is_none()
                    && self
                        .edition
                        .unicode()
                        .letter_scripts(scalar)
                        .is_some_and(|scripts| scripts.intersects(self.egyptian))
            }
            Writing::Music => false,
        }
    }

    fn push_egyp_seg(
        inline: &mut [EgypRun; 4],
        inline_len: &mut usize,
        overflow: &mut Vec<EgypRun>,
        overflow_cap: &mut usize,
        is_half: bool,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        if let Some(last) = overflow.last_mut() {
            if last.is_half == is_half {
                last.count += 1;
                return Ok(());
            }
            return acct.push_tracked(overflow, overflow_cap, EgypRun { is_half, count: 1 });
        }
        if *inline_len > 0
            && let Some(slot) = inline.get_mut(*inline_len - 1)
            && slot.is_half == is_half
        {
            slot.count += 1;
            return Ok(());
        }
        if *inline_len < inline.len() {
            if let Some(slot) = inline.get_mut(*inline_len) {
                *slot = EgypRun { is_half, count: 1 };
                *inline_len += 1;
            }
            Ok(())
        } else {
            acct.push_tracked(overflow, overflow_cap, EgypRun { is_half, count: 1 })
        }
    }

    fn flush(
        &mut self,
        after: Option<char>,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let run = std::mem::replace(&mut self.run, BlankRun::Idle);
        match run {
            BlankRun::Idle => Ok(()),
            BlankRun::Music { start, end } => {
                let used = after.is_some_and(|next| self.edition.unicode().is_mark(next));
                if !used {
                    let scalar = '\u{1D159}';
                    let kind = MatchKind::Scalar {
                        scalar,
                        classes: self.edition.classes(scalar),
                    };
                    emit(Event::complete(start..end, kind), acct)?;
                }
                Ok(())
            }
            BlankRun::Braille {
                start,
                count,
                prev_beside,
            } => {
                let used = prev_beside || after.is_some_and(|c| self.beside(Writing::Braille, c));
                if !used {
                    let scalar = '\u{2800}';
                    let len = scalar.len_utf8();
                    let classes = self.edition.classes(scalar);
                    for i in 0..count {
                        let at = start + i * len;
                        emit(
                            Event::complete(at..at + len, MatchKind::Scalar { scalar, classes }),
                            acct,
                        )?;
                    }
                }
                Ok(())
            }
            BlankRun::Egyptian {
                start,
                prev_beside,
                inline,
                inline_len,
                mut overflow,
                mut overflow_cap,
            } => {
                let used = prev_beside || after.is_some_and(|c| self.beside(Writing::Egyptian, c));
                let res = if !used {
                    let full_classes = self.edition.classes('\u{13441}');
                    let half_classes = self.edition.classes('\u{13442}');
                    let mut at = start;
                    let mut emit_seg = |seg: EgypRun| -> Result<(), Exhaustion> {
                        let (scalar, classes) = if seg.is_half {
                            ('\u{13442}', half_classes)
                        } else {
                            ('\u{13441}', full_classes)
                        };
                        let len = scalar.len_utf8();
                        for _ in 0..seg.count {
                            emit(
                                Event::complete(
                                    at..at + len,
                                    MatchKind::Scalar { scalar, classes },
                                ),
                                acct,
                            )?;
                            at += len;
                        }
                        Ok(())
                    };
                    let mut out = Ok(());
                    for seg in inline.iter().take(inline_len).copied() {
                        if let Err(ex) = emit_seg(seg) {
                            out = Err(ex);
                            break;
                        }
                    }
                    if out.is_ok() {
                        for seg in overflow.iter().copied() {
                            if let Err(ex) = emit_seg(seg) {
                                out = Err(ex);
                                break;
                            }
                        }
                    }
                    out
                } else {
                    Ok(())
                };
                acct.release_tracked_vec(&mut overflow, &mut overflow_cap);
                res
            }
        }
    }
}

impl RuleMachine for BlankSubstitutesMachine {
    fn push_scalar(
        &mut self,
        scalar: char,
        _facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let writing = blank_glyph(scalar);
        match (&mut self.run, writing) {
            (BlankRun::Braille { count, .. }, Some(Writing::Braille)) => {
                *count += 1;
                return Ok(());
            }
            (
                BlankRun::Egyptian {
                    prev_beside,
                    inline,
                    inline_len,
                    overflow,
                    overflow_cap,
                    ..
                },
                Some(Writing::Egyptian),
            ) => {
                if !*prev_beside {
                    Self::push_egyp_seg(
                        inline,
                        inline_len,
                        overflow,
                        overflow_cap,
                        scalar == '\u{13442}',
                        acct,
                    )?;
                }
                return Ok(());
            }
            _ => {}
        }

        // Different writing or non-blank scalar: flush previous run first.
        let prev_before = match &self.run {
            BlankRun::Idle => ctx.prev,
            BlankRun::Music { .. } => Some('\u{1D159}'),
            BlankRun::Braille { .. } => Some('\u{2800}'),
            BlankRun::Egyptian { .. } => Some('\u{13441}'),
        };
        self.flush(Some(scalar), acct, emit)?;

        match writing {
            None => Ok(()),
            Some(Writing::Music) => {
                self.run = BlankRun::Music { start, end };
                Ok(())
            }
            Some(Writing::Braille) => {
                let prev_beside = prev_before.is_some_and(|c| self.beside(Writing::Braille, c));
                self.run = BlankRun::Braille {
                    start,
                    count: 1,
                    prev_beside,
                };
                Ok(())
            }
            Some(Writing::Egyptian) => {
                let prev_beside = prev_before.is_some_and(|c| self.beside(Writing::Egyptian, c));
                let mut inline = [EgypRun {
                    is_half: false,
                    count: 0,
                }; 4];
                let mut inline_len = 0usize;
                if !prev_beside {
                    inline[0] = EgypRun {
                        is_half: scalar == '\u{13442}',
                        count: 1,
                    };
                    inline_len = 1;
                }
                self.run = BlankRun::Egyptian {
                    start,
                    prev_beside,
                    inline,
                    inline_len,
                    overflow: Vec::new(),
                    overflow_cap: 0,
                };
                Ok(())
            }
        }
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.flush(None, acct, emit)
    }

    #[inline]
    fn is_idle(&self) -> bool {
        matches!(self.run, BlankRun::Idle)
    }
}
