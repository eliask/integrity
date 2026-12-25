//! The net change view: what an accepted text changed in the original, as edits in position
//! order. Experimental tier.
//!
//! The view composes the passes that made the text: transform operations, then admission's
//! repair passes in the ledger's order. Each pass's edits are in its own input's coordinates;
//! composing them gives edits in the original's coordinates. Edits of different passes that
//! overlap become one change. Applying the changes in order to the original gives the accepted
//! text exactly. The view is neither unique nor minimal, and the pass-order ledger and transform
//! history stay the authoritative records.

use std::cmp::Ordering;
use std::fmt;
use std::ops::Range;

use crate::execution::{StorageAccount, StorageFail, TrackedVec};
use crate::transform::{Cleaned, Transformed};
use crate::{Accepted, OperationError, Options, RuleId};

const _: () = assert!(
    RuleId::ALL.len() <= 64,
    "rule contributors are a 64-bit mask"
);
const _: () = assert!(
    crate::transform::MAX_OPERATIONS <= 64,
    "operation contributors are a 64-bit mask"
);

/// How exactly a change is attributed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum Precision {
    /// One edit of one pass: one repair record or one transform edit.
    Exact,
    /// Edits of several passes that overlap, composed into one change. The change cannot be
    /// divided between them.
    Composed,
    /// The text from the first difference to the last, given because the precise changes did not
    /// fit the storage cap. Every pass that edited the text is listed.
    Coarse,
}

impl Precision {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Composed => "composed",
            Self::Coarse => "coarse",
        }
    }
}

/// Why no change view was made.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ChangesError {
    /// The original given is not the text the result was made from: replaying the records on it
    /// does not give the accepted text.
    Mismatch,
    /// The caps or an allocation stopped even the coarse view.
    Operation(OperationError),
}

impl fmt::Display for ChangesError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mismatch => out.write_str("the original does not give this accepted text"),
            Self::Operation(error) => write!(out, "{error}"),
        }
    }
}

impl std::error::Error for ChangesError {}

/// One composed edit, with its extents in the original and in the current text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NetItem {
    pub(crate) original: (usize, usize),
    pub(crate) current: (usize, usize),
    rules: u64,
    operations: u64,
    edits: u32,
}

impl NetItem {
    /// One edit that replaced `original` with `current`.
    pub(crate) const fn new(original: (usize, usize), current: (usize, usize)) -> Self {
        Self {
            original,
            current,
            rules: 0,
            operations: 0,
            edits: 1,
        }
    }
}

/// One edit of one pass: its range in the pass input and its replacement's length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PassEdit {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) replacement_len: usize,
}

/// Who made a pass.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Contributor {
    Rule(RuleId),
    Operation(usize),
}

impl Contributor {
    fn masks(self) -> (u64, u64) {
        match self {
            Self::Rule(rule) => (1u64 << (rule.index() % 64), 0),
            Self::Operation(index) => (0, 1u64 << (index % 64)),
        }
    }
}

/// Compose one pass's edits, `pass`, sorted and non-overlapping in the current text, onto the
/// composed edits `prev`, writing the composition to `out`. The current text becomes the pass's
/// output.
///
/// An earlier edit and a pass edit merge when they overlap, or when the earlier edit's result is
/// empty and lies strictly inside the pass edit. Edits that only touch stay separate.
pub(crate) fn compose(
    prev: &[NetItem],
    pass: &[PassEdit],
    who: Contributor,
    out: &mut TrackedVec<NetItem>,
    mut storage: Option<&mut StorageAccount>,
) -> Result<(), StorageFail> {
    let (rule_bit, operation_bit) = who.masks();
    // Unchanged text keeps a fixed offset between coordinates: a position `x` of the current
    // text is `x + prev_original - prev_current` in the original and
    // `x + pass_after - pass_before` in the pass output, over the edits passed so far.
    let mut prev_original = 0usize;
    let mut prev_current = 0usize;
    let mut pass_before = 0usize;
    let mut pass_after = 0usize;
    let to_original =
        |x: usize, o: usize, c: usize| x.checked_add(o).and_then(|v| v.checked_sub(c));
    let to_output = |x: usize, a: usize, b: usize| x.checked_add(a).and_then(|v| v.checked_sub(b));
    let bad = StorageFail::WorkingStorage;
    let (mut i, mut j) = (0, 0);
    loop {
        let e = prev.get(i).copied();
        let p = pass.get(j).copied();
        let order = match (e, p) {
            (None, None) => break,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(e), Some(p)) if e.current.1 <= p.start => Ordering::Less,
            (Some(e), Some(p)) if p.end <= e.current.0 => Ordering::Greater,
            _ => Ordering::Equal,
        };
        let item = match (order, e, p) {
            (Ordering::Less, Some(e), _) => {
                i += 1;
                prev_original += e.original.1 - e.original.0;
                prev_current += e.current.1 - e.current.0;
                NetItem {
                    current: (
                        to_output(e.current.0, pass_after, pass_before).ok_or(bad)?,
                        to_output(e.current.1, pass_after, pass_before).ok_or(bad)?,
                    ),
                    ..e
                }
            }
            (Ordering::Greater, _, Some(p)) => {
                j += 1;
                let start = to_output(p.start, pass_after, pass_before).ok_or(bad)?;
                let item = NetItem {
                    original: (
                        to_original(p.start, prev_original, prev_current).ok_or(bad)?,
                        to_original(p.end, prev_original, prev_current).ok_or(bad)?,
                    ),
                    current: (start, start + p.replacement_len),
                    rules: rule_bit,
                    operations: operation_bit,
                    edits: 1,
                };
                pass_before += p.end - p.start;
                pass_after += p.replacement_len;
                item
            }
            (Ordering::Equal, Some(e), Some(p)) => {
                let start = e.current.0.min(p.start);
                let original_start = to_original(start, prev_original, prev_current).ok_or(bad)?;
                let output_start = to_output(start, pass_after, pass_before).ok_or(bad)?;
                let mut end = start;
                let mut item = NetItem::default();
                loop {
                    if let Some(e) = prev.get(i).copied()
                        && (e.current.0 < end || item.edits == 0)
                    {
                        i += 1;
                        prev_original += e.original.1 - e.original.0;
                        prev_current += e.current.1 - e.current.0;
                        end = end.max(e.current.1);
                        item.rules |= e.rules;
                        item.operations |= e.operations;
                        item.edits = item.edits.saturating_add(e.edits);
                    } else if let Some(p) = pass.get(j).copied()
                        && p.start < end
                    {
                        j += 1;
                        pass_before += p.end - p.start;
                        pass_after += p.replacement_len;
                        end = end.max(p.end);
                        item.rules |= rule_bit;
                        item.operations |= operation_bit;
                        item.edits = item.edits.saturating_add(1);
                    } else {
                        break;
                    }
                }
                item.original = (
                    original_start,
                    to_original(end, prev_original, prev_current).ok_or(bad)?,
                );
                item.current = (
                    output_start,
                    to_output(end, pass_after, pass_before).ok_or(bad)?,
                );
                item
            }
            _ => return Err(bad),
        };
        out.try_push(item, storage.as_deref_mut())?;
    }
    Ok(())
}

/// Composes passes one after another, keeping the composed edits so far.
pub(crate) struct Composer {
    net: TrackedVec<NetItem>,
    spare: TrackedVec<NetItem>,
    pass: TrackedVec<PassEdit>,
    storage: StorageAccount,
    rules: u64,
    operations: u64,
}

impl Composer {
    pub(crate) fn new(storage_bytes: u64) -> Self {
        Self {
            net: TrackedVec::new(),
            spare: TrackedVec::new(),
            pass: TrackedVec::new(),
            storage: StorageAccount::new(storage_bytes),
            rules: 0,
            operations: 0,
        }
    }

    /// Add one edit of the pass `who` is making. Edits come in order and do not overlap.
    pub(crate) fn edit(&mut self, edit: PassEdit, who: Contributor) -> Result<(), StorageFail> {
        let (rule_bit, operation_bit) = who.masks();
        self.rules |= rule_bit;
        self.operations |= operation_bit;
        let after_last = self.pass.as_slice().last().map_or(0, |last| last.end);
        if edit.start < after_last || edit.end < edit.start {
            return Err(StorageFail::WorkingStorage);
        }
        self.pass.try_push(edit, Some(&mut self.storage))
    }

    /// Compose the collected pass onto the edits so far.
    pub(crate) fn finish_pass(&mut self, who: Contributor) -> Result<(), StorageFail> {
        self.spare.inner.clear();
        compose(
            self.net.as_slice(),
            self.pass.as_slice(),
            who,
            &mut self.spare,
            Some(&mut self.storage),
        )?;
        std::mem::swap(&mut self.net, &mut self.spare);
        self.pass.inner.clear();
        Ok(())
    }

    pub(crate) fn items(&self) -> &[NetItem] {
        self.net.as_slice()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Item {
    original: (usize, usize),
    output: (usize, usize),
    rules: u64,
    operations: u64,
    precision: Precision,
}

/// The net changes of a result, in position order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changes<'t> {
    original: &'t str,
    output: &'t str,
    items: Vec<Item>,
}

/// One change: a range of the original, replaced by a range of the accepted text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change<'t> {
    original: &'t str,
    output: &'t str,
    item: Item,
}

impl<'t> Changes<'t> {
    /// The changes in position order. Their original ranges do not overlap.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = Change<'t>> + '_ {
        self.items.iter().map(|&item| Change {
            original: self.original,
            output: self.output,
            item,
        })
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The original these changes apply to.
    pub const fn original(&self) -> &'t str {
        self.original
    }

    /// The accepted text applying them gives.
    pub const fn output(&self) -> &'t str {
        self.output
    }
}

impl<'t> Change<'t> {
    /// The replaced range: UTF-8 bytes of the original.
    pub const fn original_range(&self) -> Range<usize> {
        self.item.original.0..self.item.original.1
    }

    /// Where the replacement is: UTF-8 bytes of the accepted text.
    pub const fn output_range(&self) -> Range<usize> {
        self.item.output.0..self.item.output.1
    }

    /// The original text this change replaces.
    pub fn removed(&self) -> &'t str {
        self.original.get(self.original_range()).unwrap_or_default()
    }

    /// The text that replaces it; empty for a deletion.
    pub fn replacement(&self) -> &'t str {
        self.output.get(self.output_range()).unwrap_or_default()
    }

    /// The admission rules whose repairs contributed, in catalogue order.
    pub fn rules(&self) -> impl Iterator<Item = RuleId> + 't {
        let mask = self.item.rules;
        RuleId::ALL
            .iter()
            .copied()
            .filter(move |rule| mask & (1u64 << (rule.index() % 64)) != 0)
    }

    /// The transform operations that contributed: their positions in the recipe.
    pub fn operations(&self) -> impl Iterator<Item = usize> + 't {
        let mask = self.item.operations;
        (0..64).filter(move |index| mask & (1u64 << index) != 0)
    }

    pub const fn precision(&self) -> Precision {
        self.item.precision
    }

    /// Whether this change removed control characters that stood inside a line, touching a
    /// character other than a space or a control: there a control often stood for a character, such as
    /// U+0003 for a `]` in text copied from a PDF, BEL between spreadsheet cells or a tab
    /// between columns, so removing it can glue words or lose a character. A replacement, such
    /// as a space for a tab, keeps what it stood for. Line feeds and carriage returns are not
    /// counted, and a control beside a line break or an end of the text is not inside a line.
    pub fn may_stand_for_character(&self) -> bool {
        // General_Category Cc, which Unicode's stability policy fixes.
        let control = |c: char| matches!(c, '\0'..='\u{1F}' | '\u{7F}'..='\u{9F}');
        let removed = self.removed();
        let line_break = |c: char| matches!(c, '\n' | '\r');
        let range = self.original_range();
        let before = self
            .original
            .get(..range.start)
            .and_then(|t| t.chars().next_back());
        let after = self
            .original
            .get(range.end..)
            .and_then(|t| t.chars().next());
        let inside_line = |c: Option<char>| c.is_some_and(|c| !line_break(c));
        let visible = |c: Option<char>| c.is_some_and(|c| c != ' ' && !control(c));
        self.replacement().is_empty()
            && !removed.is_empty()
            && removed.chars().all(|c| control(c) && !line_break(c))
            && inside_line(before)
            && inside_line(after)
            && (visible(before) || visible(after))
    }
}

/// The net changes admission's repairs made: `original` is the decoded text that was admitted,
/// without any byte-order mark ingress consumed.
///
/// # Errors
///
/// [`ChangesError::Mismatch`] when the ledger does not replay on `original` to the accepted
/// text, or [`ChangesError::Operation`] when even the coarse view does not fit.
pub fn changes<'t>(
    original: &'t str,
    accepted: &'t Accepted<'_>,
    options: &Options,
) -> Result<Changes<'t>, ChangesError> {
    build(original, accepted.as_str(), options, |composer| {
        ledger_passes(composer, accepted)
    })
}

/// The net changes of a transform alone, from its original to the proposed text.
///
/// # Errors
///
/// As [`changes`].
pub fn proposed_changes<'t>(
    transformed: &'t Transformed<'_>,
    options: &Options,
) -> Result<Changes<'t>, ChangesError> {
    build(
        transformed.original(),
        transformed.as_str(),
        options,
        |composer| history_passes(composer, transformed),
    )
}

/// The net changes of a cleaning that the policy accepted: the transform, then admission's
/// repairs. `None` when the policy refused the proposed text.
///
/// # Errors
///
/// As [`changes`].
pub fn cleaned_changes<'t>(
    cleaned: &'t Cleaned<'_>,
    options: &Options,
) -> Option<Result<Changes<'t>, ChangesError>> {
    let accepted = cleaned.accepted()?;
    let transformed = cleaned.transformed();
    Some(build(
        transformed.original(),
        accepted.as_str(),
        options,
        |composer| {
            history_passes(composer, transformed)?;
            ledger_passes(composer, accepted)
        },
    ))
}

fn history_passes(
    composer: &mut Composer,
    transformed: &Transformed<'_>,
) -> Result<(), StorageFail> {
    for step in transformed.history().steps() {
        let who = Contributor::Operation(step.index());
        for edit in step.edits() {
            let before = edit.before();
            let edit = PassEdit {
                start: before.start,
                end: before.end,
                replacement_len: edit.replacement().len(),
            };
            composer.edit(edit, who)?;
        }
        composer.finish_pass(who)?;
    }
    Ok(())
}

fn ledger_passes(composer: &mut Composer, accepted: &Accepted<'_>) -> Result<(), StorageFail> {
    let mut rule = None;
    for repair in accepted.repairs() {
        if let Some(previous) = rule
            && previous != repair.rule()
        {
            composer.finish_pass(Contributor::Rule(previous))?;
        }
        rule = Some(repair.rule());
        let before = repair.before();
        let edit = PassEdit {
            start: before.start,
            end: before.end,
            replacement_len: repair.replacement().len(),
        };
        composer.edit(edit, Contributor::Rule(repair.rule()))?;
    }
    if let Some(rule) = rule {
        composer.finish_pass(Contributor::Rule(rule))?;
    }
    Ok(())
}

fn build<'t>(
    original: &'t str,
    output: &'t str,
    options: &Options,
    passes: impl FnOnce(&mut Composer) -> Result<(), StorageFail>,
) -> Result<Changes<'t>, ChangesError> {
    let mut composer = Composer::new(options.storage_bytes());
    let composed = passes(&mut composer);
    let mut items = Vec::new();
    if composed.is_ok() && items.try_reserve_exact(composer.items().len()).is_ok() {
        for net in composer.items() {
            let item = Item {
                original: net.original,
                output: net.current,
                rules: net.rules,
                operations: net.operations,
                precision: if net.edits > 1 {
                    Precision::Composed
                } else {
                    Precision::Exact
                },
            };
            // An edit that a later pass undid changes nothing.
            if original.get(item.original.0..item.original.1)
                != output.get(item.output.0..item.output.1)
            {
                items.push(item);
            }
        }
        verify(original, output, &items)?;
    } else {
        // The precise view did not fit: give the one edit from the first difference to the last.
        items = Vec::new();
        if let Some(item) = coarse(original, output, composer.rules, composer.operations) {
            items
                .try_reserve_exact(1)
                .map_err(|_| ChangesError::Operation(OperationError::AllocationFailed))?;
            items.push(item);
        }
    }
    Ok(Changes {
        original,
        output,
        items,
    })
}

/// Check that applying `items` to `original` gives `output`, without building it.
fn verify(original: &str, output: &str, items: &[Item]) -> Result<(), ChangesError> {
    if items.is_empty()
        && std::ptr::eq(original.as_ptr(), output.as_ptr())
        && original.len() == output.len()
    {
        return Ok(());
    }
    let (mut o, mut c) = (0, 0);
    for item in items {
        let kept = original.get(o..item.original.0);
        if item.original.0 >= item.original.1
            || kept.is_none()
            || kept != output.get(c..item.output.0)
            || original.get(item.original.0..item.original.1).is_none()
            || output.get(item.output.0..item.output.1).is_none()
        {
            return Err(ChangesError::Mismatch);
        }
        (o, c) = (item.original.1, item.output.1);
    }
    match (original.get(o..), output.get(c..)) {
        (Some(a), Some(b)) if a == b => Ok(()),
        _ => Err(ChangesError::Mismatch),
    }
}

/// The edit from the first differing scalar to the last, or `None` for equal texts.
fn coarse(original: &str, output: &str, rules: u64, operations: u64) -> Option<Item> {
    let prefix = original
        .char_indices()
        .zip(output.chars())
        .find(|&((_, a), b)| a != b)
        .map_or(original.len().min(output.len()), |((at, _), _)| at);
    if prefix == original.len() && prefix == output.len() {
        return None;
    }
    fn tail(text: &str, prefix: usize) -> &str {
        text.get(prefix..).unwrap_or_default()
    }
    let suffix: usize = tail(original, prefix)
        .chars()
        .rev()
        .zip(tail(output, prefix).chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    Some(Item {
        original: (prefix, original.len() - suffix),
        output: (prefix, output.len() - suffix),
        rules,
        operations,
        precision: Precision::Coarse,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    /// Apply passes of `(start, end, replacement)` edits to `text` one after another, composing
    /// them, and check the composition against the text the passes give.
    fn check(text: &str, passes: &[&[(usize, usize, &str)]]) -> Vec<Item> {
        let mut composer = Composer::new(u64::MAX);
        let mut current = text.to_owned();
        for (n, pass) in passes.iter().enumerate() {
            let mut next = String::new();
            let mut at = 0;
            for &(start, end, replacement) in *pass {
                next.push_str(&current[at..start]);
                next.push_str(replacement);
                at = end;
                let edit = PassEdit {
                    start,
                    end,
                    replacement_len: replacement.len(),
                };
                composer.edit(edit, Contributor::Operation(n)).unwrap();
            }
            next.push_str(&current[at..]);
            composer.finish_pass(Contributor::Operation(n)).unwrap();
            current = next;
        }
        let items: Vec<Item> = composer
            .items()
            .iter()
            .map(|net| Item {
                original: net.original,
                output: net.current,
                rules: net.rules,
                operations: net.operations,
                precision: Precision::Exact,
            })
            .collect();
        verify(text, &current, &items).unwrap();
        items
    }

    #[test]
    fn overlapping_passes_compose_and_touching_ones_stay_apart() {
        // A deletion, then an edit across the place it left.
        let items = check("ab\u{200B}cd", &[&[(2, 5, "")], &[(1, 3, "X")]]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].original, (1, 6));
        assert_eq!(items[0].operations, 0b11);
        // An edit right after a deletion stays separate.
        let items = check("ab\u{200B}cd", &[&[(2, 5, "")], &[(2, 3, "C")]]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].original, (5, 6));
        // A later edit inside an earlier replacement, and one bridging two earlier edits.
        check("abcdef", &[&[(1, 2, "XYZ"), (4, 5, "Q")], &[(2, 6, "")]]);
        check("abcdef", &[&[(0, 1, ""), (5, 6, "")], &[(0, 4, "-")]]);
    }

    #[test]
    fn coarse_view_covers_first_to_last_difference() {
        let item = coarse("a\u{00E9}bc", "a\u{00E8}bc", 0, 0).unwrap();
        assert_eq!((item.original, item.output), ((1, 3), (1, 3)));
        assert_eq!(coarse("same", "same", 0, 0), None);
        let item = coarse("aa", "aaa", 0, 0).unwrap();
        assert_eq!((item.original, item.output), ((2, 2), (2, 3)));
    }
}
