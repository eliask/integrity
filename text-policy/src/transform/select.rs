//! What `remove` and `replace` match.

use super::Builder;
use super::recipe::Selector;
use crate::accounting::Accounting;
use crate::matchers::context::is_direction_mark;
use crate::matchers::{self, Event, Matcher, Start};
use crate::{Class, Edition, Exhaustion, RuleId};

const BLACK_FLAG: char = '\u{1F3F4}';
const CANCEL_TAG: char = '\u{E007F}';

/// Replace every match of `selector` in `text`, which starts at `start`, with `replacement`,
/// writing to `b`.
pub(super) fn select(
    edition: Edition,
    selector: &Selector,
    text: &str,
    start: Start,
    b: &mut Builder<'_>,
    replacement: &str,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    let mut edit = |start: usize, end: usize, acct: &mut Accounting<'_>| {
        b.replace(start, end, acct)?;
        b.write(replacement, acct)
    };
    let scalar_test: fn(Edition, &[char], char) -> bool = match selector {
        Selector::Scalars(_) => |_, list, c| list.binary_search(&c).is_ok(),
        Selector::Controls => |edition, _, c| edition.classes(c).contains(Class::Control),
        Selector::ControlsExceptLineEndings => {
            |edition, _, c| edition.classes(c).contains(Class::Control) && !matches!(c, '\n' | '\r')
        }
        Selector::ControlsExceptTabAndLineEndings => |edition, _, c| {
            edition.classes(c).contains(Class::Control) && !matches!(c, '\t' | '\n' | '\r')
        },
        Selector::DirectionControls => {
            |edition, _, c| edition.classes(c).contains(Class::BidiControl) && !is_direction_mark(c)
        }
        Selector::DirectionMarks => |_, _, c| is_direction_mark(c),
        Selector::InvalidTags => return invalid_tags(edition, text, acct, &mut edit),
        Selector::UnexpectedInvisibles => {
            return matchers::run(
                edition,
                text,
                start,
                Matcher::Rule(RuleId::INVISIBLES_V1),
                acct,
                |event, acct| match event {
                    // A U+FEFF inside the text can be an old no-break space or a signature left
                    // by joining files, and only a person can tell which: the selector leaves it,
                    // and the scalar selector U+FEFF removes it on request.
                    Event::Complete { span, kind, .. }
                        if kind.scalar() == Some('\u{FEFF}')
                            && !(span.start == 0 && start == Start::Input) =>
                    {
                        Ok(())
                    }
                    // So is a joiner or zero-width space of a spelling whose purpose is
                    // unresolved, such as a non-joiner after a virama at the end of a word.
                    Event::Complete { kind, .. } if kind.is_unresolved_spelling() => Ok(()),
                    Event::Complete { span, .. } => edit(span.start, span.end, acct),
                    Event::Exempt { .. } => Ok(()),
                },
            );
        }
    };
    let list = match selector {
        Selector::Scalars(list) => list.as_slice(),
        _ => &[],
    };
    for (at, c) in text.char_indices() {
        if scalar_test(edition, list, c) {
            edit(at, at + c.len_utf8(), acct)?;
        }
    }
    Ok(())
}

fn is_tag(c: char) -> bool {
    c == '\u{E0001}' || ('\u{E0020}'..=CANCEL_TAG).contains(&c)
}

/// Each maximal run of tag characters, less a valid flag tag sequence that starts it: a black
/// flag before the run, a payload that spells a valid flag ID, and U+E007F CANCEL TAG. What is
/// left of a run is one match.
fn invalid_tags(
    edition: Edition,
    text: &str,
    acct: &mut Accounting<'_>,
    edit: &mut dyn FnMut(usize, usize, &mut Accounting<'_>) -> Result<(), Exhaustion>,
) -> Result<(), Exhaustion> {
    let mut previous = None;
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if !is_tag(c) {
            previous = Some(c);
            continue;
        }
        let mut end = start + c.len_utf8();
        while let Some(&(at, next)) = chars.peek()
            && is_tag(next)
        {
            end = at + next.len_utf8();
            chars.next();
        }
        let run = text.get(start..end).ok_or(Exhaustion::Internal)?;
        let flag = if previous == Some(BLACK_FLAG) {
            valid_flag_len(edition, run)
        } else {
            0
        };
        if start + flag < end {
            edit(start + flag, end, acct)?;
        }
        previous = None;
    }
    Ok(())
}

/// The length of the valid flag tag sequence that starts `run`, or 0.
fn valid_flag_len(edition: Edition, run: &str) -> usize {
    let mut id = [0u8; 30];
    for (len, (at, c)) in run.char_indices().enumerate() {
        if c == CANCEL_TAG {
            let valid = std::str::from_utf8(id.get(..len).unwrap_or_default())
                .is_ok_and(|id| !id.is_empty() && edition.unicode().is_flag_id(id));
            return if valid { at + c.len_utf8() } else { 0 };
        }
        let Some(byte) = u32::from(c)
            .checked_sub(0xE0000)
            .and_then(|b| u8::try_from(b).ok())
            .filter(|b| (0x20..=0x7E).contains(b))
        else {
            return 0;
        };
        let Some(slot) = id.get_mut(len) else {
            return 0;
        };
        *slot = byte;
    }
    0
}
