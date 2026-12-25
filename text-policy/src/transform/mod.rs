//! Cleaning: transformations a caller chooses, kept apart from admission. Experimental tier.
//!
//! [`transform`] decodes the input strictly, runs a [`Recipe`]'s operations in order, each once
//! over the text the previous one left, with `collapse-spaces` after all the others, and gives
//! the proposed text with its history. A recipe with no operations proposes the input.
//! [`clean`] then admits the whole proposed text under a policy the caller chose. Admission keeps
//! its own record: a transform is the caller's content decision, never a repair the policy
//! authorized, and a proposed text the policy refuses is never accepted output.
//!
//! [Cleaning guide](../../docs/cleaning.md)

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use crate::accounting::Accounting;
use crate::admission::{IngressInfo, consumed_signature_on_invalid_encoding};
use crate::changes::{Contributor, NetItem, PassEdit, compose};
use crate::coordinates::range_of;
use crate::execution::{StorageAccount, TrackedString, TrackedVec, grow_tracked_string};
use crate::ingress::{IngressDecode, decode_ingress};
use crate::location::SourceId;
use crate::matchers::{self, Event, Matcher, Replacement, Start};
use crate::{
    Accepted, Admission, BomMode, Edition, EncodingFailure, Exhaustion, IngressConfig, Input,
    OperationError, Options, Policy, Refused, RuleId,
};

mod compat;
mod recipe;
mod select;
mod suggest;

use select::select;

pub use recipe::{
    MAX_OPERATIONS, MAX_SCALARS, Operation, RECIPE_PREFIX, Recipe, RecipeError, Selector,
};
pub use suggest::{
    CodePageChoice, InLine, MAX_TRIALS, Manual, Suggestion, Trial, suggest_cleaning,
};

/// Whether `scalar` has a compatibility decomposition under `edition` (i.e., NFKC changes it),
/// falling back to the policy property tables when the transform compatibility tables are absent
/// for `edition`.
pub fn has_compatibility_decomposition(edition: Edition, scalar: char) -> bool {
    if compat::available(edition) {
        return compat::compatibility(scalar).is_some();
    }
    let tables = edition.tables();
    let cp = u32::from(scalar);
    crate::range_value(tables.compatibility_notes, scalar)
        || crate::range_value(tables.styled_compatibility, scalar).is_some()
        || crate::range_value(tables.width_forms, scalar)
        || tables.latin_ligatures.iter().any(|&(lig, _)| lig == cp)
}

/// The `ascii-punctuation` table, in scalar order: curly quotation marks and apostrophes, the
/// figure, en and em dashes, and the ellipsis. Other punctuation is left alone.
pub const ASCII_PUNCTUATION: &[(char, &str)] = &[
    ('\u{2012}', "-"),   // FIGURE DASH
    ('\u{2013}', "-"),   // EN DASH
    ('\u{2014}', "--"),  // EM DASH
    ('\u{2018}', "'"),   // LEFT SINGLE QUOTATION MARK
    ('\u{2019}', "'"),   // RIGHT SINGLE QUOTATION MARK, also the typographic apostrophe
    ('\u{201A}', "'"),   // SINGLE LOW-9 QUOTATION MARK
    ('\u{201C}', "\""),  // LEFT DOUBLE QUOTATION MARK
    ('\u{201D}', "\""),  // RIGHT DOUBLE QUOTATION MARK
    ('\u{201E}', "\""),  // DOUBLE LOW-9 QUOTATION MARK
    ('\u{2026}', "..."), // HORIZONTAL ELLIPSIS
];

const ORIGINAL: SourceId = SourceId::new(1);
const DECODED: SourceId = SourceId::new(2);

/// Why a transform gave no proposed text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransformError {
    /// The input is malformed in its encoding. Nothing was transformed: a correct decoder must
    /// come first, and nothing is replaced with U+FFFD. Carries the input's [`IngressInfo`],
    /// including any byte-order mark consumed when cleaning under a policy that strips
    /// signatures.
    InvalidEncoding(EncodingFailure, IngressInfo),
    /// The operation at this position in the recipe needs Unicode data that this build lacks
    /// for the recipe's edition.
    Unavailable { operation: usize },
    /// The policy's edition is not the recipe's.
    EditionMismatch,
    /// An [`Options`] cap or an allocation stopped the call.
    Operation(OperationError),
}

impl fmt::Display for TransformError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEncoding(failure, _) => write!(out, "input not transformed: {failure}"),
            Self::Unavailable { operation } => write!(
                out,
                "operation {} needs Unicode data this build lacks for the edition",
                operation + 1
            ),
            Self::EditionMismatch => out.write_str("the policy and the recipe name other editions"),
            Self::Operation(error) => write!(out, "{error}"),
        }
    }
}

impl std::error::Error for TransformError {}

impl From<OperationError> for TransformError {
    fn from(error: OperationError) -> Self {
        Self::Operation(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EditRecord {
    before: (usize, usize),
    after: usize,
    text: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StepRecord {
    /// The operation's position in the recipe.
    index: usize,
    edits: Vec<EditRecord>,
    text: String,
}

/// What each operation of a recipe changed, in the order they ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransformHistory {
    recipe: Recipe,
    steps: Vec<StepRecord>,
}

/// What one operation changed in the text it was given.
#[derive(Clone, Copy, Debug)]
pub struct Step<'h> {
    index: usize,
    operation: &'h Operation,
    record: &'h StepRecord,
}

/// One edit of an operation. Adjacent edits of one operation are one edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edit<'h> {
    record: EditRecord,
    replacement: &'h str,
}

impl TransformHistory {
    /// The recipe that ran.
    pub const fn recipe(&self) -> &Recipe {
        &self.recipe
    }

    /// Each operation's step, in the order they ran, including those that changed nothing:
    /// `collapse-spaces` after every other operation, the others in recipe order.
    pub fn steps(&self) -> impl ExactSizeIterator<Item = Step<'_>> + '_ {
        let operations = self.recipe.operations();
        // Every record's index is a position in the recipe that made it.
        #[allow(clippy::indexing_slicing)]
        self.steps.iter().map(move |record| Step {
            index: record.index,
            operation: &operations[record.index],
            record,
        })
    }

    /// The number of edits across all steps.
    pub fn edit_count(&self) -> usize {
        self.steps.iter().map(|step| step.edits.len()).sum()
    }
}

impl<'h> Step<'h> {
    /// The operation's position in the recipe.
    pub const fn index(&self) -> usize {
        self.index
    }

    pub const fn operation(&self) -> &'h Operation {
        self.operation
    }

    /// The edits in position order.
    pub fn edits(&self) -> impl ExactSizeIterator<Item = Edit<'h>> + 'h {
        let record = self.record;
        record.edits.iter().enumerate().map(move |(i, &edit)| {
            let end = record
                .edits
                .get(i + 1)
                .map_or(record.text.len(), |next| next.text);
            Edit {
                record: edit,
                replacement: record.text.get(edit.text..end).unwrap_or_default(),
            }
        })
    }
}

impl<'h> Edit<'h> {
    /// The replaced range: UTF-8 bytes of the text this operation was given.
    pub const fn before(&self) -> Range<usize> {
        self.record.before.0..self.record.before.1
    }

    /// Where the replacement is: UTF-8 bytes of the text this operation produced.
    pub const fn after(&self) -> Range<usize> {
        self.record.after..self.record.after + self.replacement.len()
    }

    /// The replacement; empty for a removal.
    pub const fn replacement(&self) -> &'h str {
        self.replacement
    }
}

/// A proposed text: what a recipe made of the input. Not accepted output: only admission under a
/// policy gives that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transformed<'a> {
    original: Cow<'a, str>,
    proposed: Option<String>,
    history: TransformHistory,
    consumed_signature: Option<Range<usize>>,
}

impl<'a> Transformed<'a> {
    /// The decoded input: the text the first operation was given.
    pub fn original(&self) -> &str {
        &self.original
    }

    /// The proposed text.
    pub fn as_str(&self) -> &str {
        self.proposed.as_deref().unwrap_or(&self.original)
    }

    /// Whether no operation changed anything.
    pub const fn is_unchanged(&self) -> bool {
        self.proposed.is_none()
    }

    pub const fn history(&self) -> &TransformHistory {
        &self.history
    }

    /// Where a leading byte-order mark that decoding consumed was, in the input's units. Only
    /// [`clean`] consumes one, when its policy strips an encoded signature.
    pub fn consumed_signature(&self) -> Option<Range<usize>> {
        self.consumed_signature.clone()
    }
}

/// A cleaning: the proposed text and its history, and the admission of that whole text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cleaned<'a> {
    transformed: Transformed<'a>,
    admission: Admission<'static>,
}

impl<'a> Cleaned<'a> {
    /// The transform's proposed text and history.
    pub const fn transformed(&self) -> &Transformed<'a> {
        &self.transformed
    }

    /// The admission of the proposed text, with its own repair ledger or refusal.
    pub const fn admission(&self) -> &Admission<'static> {
        &self.admission
    }

    /// The accepted output, when the policy accepted the proposed text.
    pub const fn accepted(&self) -> Option<&Accepted<'static>> {
        match &self.admission {
            Admission::Pass(accepted) => Some(accepted),
            Admission::Refuse(_) => None,
        }
    }

    /// The refusal, when the policy refused the proposed text. Its locations are in the proposed
    /// text.
    pub const fn refused(&self) -> Option<&Refused> {
        match &self.admission {
            Admission::Refuse(refused) => Some(refused),
            Admission::Pass(_) => None,
        }
    }
}

/// Run `recipe` over `input` and give the proposed text with its history.
///
/// The input is decoded strictly, with a leading U+FEFF kept as text. Each operation runs once,
/// in order, over the text the previous one left, except that [`Operation::CollapseSpaces`] runs
/// after all the others. Each text the call makes counts against the
/// output cap of `options`, and the texts and history held at once against its storage cap.
///
/// # Errors
///
/// [`TransformError`] for malformed input, an operation the build cannot run for the recipe's
/// edition, or a cap the call exceeds.
pub fn transform<'a>(
    recipe: &Recipe,
    input: impl Into<Input<'a>>,
    options: &Options,
) -> Result<Transformed<'a>, TransformError> {
    run(recipe, input.into(), options, BomMode::Text)
}

/// Run `recipe` over `input`, then admit the whole proposed text under `policy`.
///
/// Decoding follows the policy's byte-order-mark handling, so a policy that strips an encoded
/// signature does so here too. The result keeps the transform history and admission's own
/// record apart; [`Cleaned::accepted`] is the only accepted output.
///
/// # Errors
///
/// As [`transform`], and [`TransformError::EditionMismatch`] when `policy` and `recipe` name
/// other editions.
pub fn clean<'a>(
    recipe: &Recipe,
    policy: &Policy,
    input: impl Into<Input<'a>>,
    options: &Options,
) -> Result<Cleaned<'a>, TransformError> {
    if policy.edition() != recipe.edition() {
        return Err(TransformError::EditionMismatch);
    }
    let transformed = run(recipe, input.into(), options, policy.plan().ingress.bom)?;
    let admission = policy
        .admit(Input::Str(transformed.as_str()), options)?
        .try_into_owned()?;
    Ok(Cleaned {
        transformed,
        admission,
    })
}

fn run<'a>(
    recipe: &Recipe,
    input: Input<'a>,
    options: &Options,
    bom: BomMode,
) -> Result<Transformed<'a>, TransformError> {
    options.admit_input(input)?;
    let edition = recipe.edition();
    for (index, operation) in recipe.operations().iter().enumerate() {
        let available = match operation {
            Operation::FoldWidth | Operation::Nfkc => compat::available(edition),
            Operation::Remove(Selector::UnexpectedInvisibles)
            | Operation::Replace(Selector::UnexpectedInvisibles, _) => {
                edition.unicode().has_emoji_data()
            }
            _ => true,
        };
        if !available {
            return Err(TransformError::Unavailable { operation: index });
        }
    }
    let fail = |ex: Exhaustion| TransformError::Operation(options.error(ex));
    let mut storage = StorageAccount::new(options.storage_bytes());
    let mut acct = Accounting::new(Some(&mut storage));
    let (original, _, consumed_signature) = match decode_ingress(
        input,
        IngressConfig { bom },
        ORIGINAL,
        DECODED,
        options.output_bytes(),
        &mut acct,
    ) {
        IngressDecode::Decoded(decoded) => decoded.into_parts(),
        IngressDecode::InvalidEncoding(failure) => {
            let signature = consumed_signature_on_invalid_encoding(
                input,
                IngressConfig { bom },
                failure,
                ORIGINAL,
            );
            return Err(TransformError::InvalidEncoding(
                failure,
                IngressInfo::of(input, signature),
            ));
        }
        IngressDecode::Failed(ex) => return Err(fail(ex)),
    };
    let mut steps = Vec::new();
    steps
        .try_reserve_exact(recipe.operations().len())
        .map_err(|_| fail(Exhaustion::AllocationFailed))?;
    let mut current: Option<TrackedString> = None;
    // Where the current text starts: a U+FEFF at its first byte is a pasted signature only while
    // no signature was consumed and no operation edited the start.
    let mut start = if consumed_signature.is_some() {
        Start::Later
    } else {
        Start::Input
    };
    // collapse-spaces runs after every other operation, so the order a recipe lists them in
    // gives the same text.
    let collapse =
        |(_, operation): &(usize, &Operation)| matches!(operation, Operation::CollapseSpaces);
    let operations = recipe.operations().iter().enumerate();
    let in_order = operations
        .clone()
        .filter(|op| !collapse(op))
        .chain(operations.filter(collapse));
    for (index, operation) in in_order {
        let text = current
            .as_ref()
            .map_or(&*original, |text| text.inner.as_str());
        let (next, mut record) = apply(
            edition,
            operation,
            text,
            start,
            options.output_bytes(),
            &mut acct,
        )
        .map_err(fail)?;
        record.index = index;
        let changed = !record.edits.is_empty();
        if record.edits.first().is_some_and(|edit| edit.before.0 == 0) {
            start = Start::Later;
        }
        steps.push(record);
        let mut next = Some(next);
        if changed {
            std::mem::swap(&mut current, &mut next);
        }
        if let Some(mut stale) = next {
            stale.release(acct.storage.as_deref_mut());
        }
    }
    Ok(Transformed {
        original,
        proposed: current.map(|text| text.inner),
        history: TransformHistory {
            recipe: recipe.clone(),
            steps,
        },
        consumed_signature: consumed_signature.map(range_of),
    })
}

/// Writes one operation's output and its edit records.
struct Builder<'i> {
    input: &'i str,
    out: TrackedString,
    edits: TrackedVec<EditRecord>,
    text: TrackedString,
    at: usize,
    output_cap: u64,
}

impl<'i> Builder<'i> {
    const fn new(input: &'i str, output_cap: u64) -> Self {
        Self {
            input,
            out: TrackedString::new(),
            edits: TrackedVec::new(),
            text: TrackedString::new(),
            at: 0,
            output_cap,
        }
    }

    fn push_to(
        buf: &mut TrackedString,
        s: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let needed = buf
            .inner
            .len()
            .checked_add(s.len())
            .ok_or(Exhaustion::OutputBytes)?;
        grow_tracked_string(
            &mut buf.inner,
            &mut buf.requested_cap,
            needed,
            true,
            acct.storage.as_deref_mut(),
        )
        .map_err(Accounting::map_storage_fail)?;
        buf.inner.push_str(s);
        Ok(())
    }

    fn push_out(&mut self, s: &str, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        if u64::try_from(self.out.inner.len().saturating_add(s.len()))
            .map_or(true, |len| len > self.output_cap)
        {
            return Err(Exhaustion::OutputBytes);
        }
        Self::push_to(&mut self.out, s, acct)
    }

    /// Start replacing `start..end` of the input; [`Self::write`] gives the replacement.
    fn replace(
        &mut self,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let input = self.input;
        let gap = input
            .get(self.at..start)
            .filter(|_| start < end && input.is_char_boundary(end) && end <= input.len())
            .ok_or(Exhaustion::Internal)?;
        self.push_out(gap, acct)?;
        match self.edits.inner.last_mut() {
            Some(last) if last.before.1 == start => last.before.1 = end,
            _ => {
                let record = EditRecord {
                    before: (start, end),
                    after: self.out.inner.len(),
                    text: self.text.inner.len(),
                };
                self.edits
                    .try_push(record, acct.storage.as_deref_mut())
                    .map_err(Accounting::map_storage_fail)?;
            }
        }
        self.at = end;
        Ok(())
    }

    fn write(&mut self, s: &str, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        self.push_out(s, acct)?;
        Self::push_to(&mut self.text, s, acct)
    }

    fn write_char(&mut self, c: char, acct: &mut Accounting<'_>) -> Result<(), Exhaustion> {
        self.write(c.encode_utf8(&mut [0; 4]), acct)
    }

    fn finish(
        mut self,
        acct: &mut Accounting<'_>,
    ) -> Result<(TrackedString, StepRecord), Exhaustion> {
        let tail = self.input.get(self.at..).ok_or(Exhaustion::Internal)?;
        self.push_out(tail, acct)?;
        let record = StepRecord {
            index: 0,
            edits: std::mem::take(&mut self.edits.inner),
            text: std::mem::take(&mut self.text.inner),
        };
        Ok((self.out, record))
    }
}

/// The spaces `collapse-spaces` counts: U+0020, the width spaces `space-variants@1` turns into
/// one, and U+3000 IDEOGRAPHIC SPACE.
const fn is_collapsed_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
}

/// What `collapse-spaces` takes into a run of spaces: the invisible characters that
/// `paste-debris@1` and `soft-hyphens@1` delete beside a space. A U+200C directly before a
/// combining mark is not among them, as `paste-debris@1` keeps it, nor a U+FEFF, which it deletes
/// only at the start of the text.
const fn is_deleted_beside_spaces(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{2060}')
}

fn apply(
    edition: Edition,
    operation: &Operation,
    text: &str,
    start: Start,
    output_cap: u64,
    acct: &mut Accounting<'_>,
) -> Result<(TrackedString, StepRecord), Exhaustion> {
    let mut b = Builder::new(text, output_cap);
    match operation {
        Operation::Remove(selector) => select(edition, selector, text, start, &mut b, "", acct)?,
        Operation::Replace(selector, replacement) => {
            select(edition, selector, text, start, &mut b, replacement, acct)?;
        }
        Operation::CollapseSpaces => {
            // A run of spaces and of what a policy's repairs delete or turn into a space
            // between them, holding at least two spaces, becomes one space: the repairs would
            // otherwise leave two.
            let mut run: Option<(usize, usize, usize)> = None; // (start, end, spaces)
            let flush = |run: &mut Option<(usize, usize, usize)>,
                         b: &mut Builder<'_>,
                         acct: &mut Accounting<'_>|
             -> Result<(), Exhaustion> {
                if let Some((start, end, spaces)) = run.take()
                    && spaces > 1
                {
                    b.replace(start, end, acct)?;
                    b.write(" ", acct)?;
                }
                Ok(())
            };
            let mut chars = text.char_indices().peekable();
            while let Some((at, c)) = chars.next() {
                let end = at + c.len_utf8();
                let space = is_collapsed_space(c);
                let before_mark = c == '\u{200C}'
                    && chars
                        .peek()
                        .is_some_and(|&(_, next)| edition.unicode().is_mark(next));
                if space || (is_deleted_beside_spaces(c) && !before_mark) {
                    let (start, _, spaces) = run.unwrap_or((at, at, 0));
                    run = Some((start, end, spaces + usize::from(space)));
                } else {
                    flush(&mut run, &mut b, acct)?;
                }
            }
            flush(&mut run, &mut b, acct)?;
        }
        Operation::AsciiPunctuation => {
            for (at, c) in text.char_indices() {
                if let Ok(i) = ASCII_PUNCTUATION.binary_search_by_key(&c, |&(k, _)| k)
                    && let Some(&(_, ascii)) = ASCII_PUNCTUATION.get(i)
                {
                    b.replace(at, at + c.len_utf8(), acct)?;
                    b.write(ascii, acct)?;
                }
            }
        }
        Operation::FoldWidth | Operation::Nfkc => {
            let nfkc = matches!(operation, Operation::Nfkc);
            for (at, c) in text.char_indices() {
                if nfkc && let Some(mapped) = compat::compatibility(c) {
                    b.replace(at, at + c.len_utf8(), acct)?;
                    b.write(mapped, acct)?;
                } else if !nfkc && let Some(mapped) = compat::width(c) {
                    b.replace(at, at + c.len_utf8(), acct)?;
                    b.write_char(mapped, acct)?;
                }
            }
            let (mapped, first) = b.finish(acct)?;
            return then_nfc(edition, text, mapped, &first, output_cap, acct);
        }
    }
    b.finish(acct)
}

/// NFC over `mapped`, the text the mapping phase `first` made of `text`, as one step with the
/// two phases' edits composed.
fn then_nfc(
    edition: Edition,
    text: &str,
    mut mapped: TrackedString,
    first: &StepRecord,
    output_cap: u64,
    acct: &mut Accounting<'_>,
) -> Result<(TrackedString, StepRecord), Exhaustion> {
    let mut nfc = Builder::new(&mapped.inner, output_cap);
    let mut second = TrackedVec::<PassEdit>::new();
    matchers::run(
        edition,
        &mapped.inner,
        Start::Input,
        Matcher::Rule(RuleId::NON_NFC_V1),
        acct,
        |event, acct| {
            if let Event::Complete {
                span,
                replacement: Some(Replacement::Normalized { scalars, utf8_len }),
                ..
            } = event
            {
                nfc.replace(span.start, span.end, acct)?;
                for &c in scalars {
                    nfc.write_char(c, acct)?;
                }
                second
                    .try_push(
                        PassEdit {
                            start: span.start,
                            end: span.end,
                            replacement_len: utf8_len,
                        },
                        acct.storage.as_deref_mut(),
                    )
                    .map_err(Accounting::map_storage_fail)?;
            }
            Ok(())
        },
    )?;
    let (out, _) = nfc.finish(acct)?;
    let mut items = TrackedVec::<NetItem>::new();
    for (i, edit) in first.edits.iter().enumerate() {
        let end = first
            .edits
            .get(i + 1)
            .map_or(first.text.len(), |next| next.text);
        let len = end.checked_sub(edit.text).ok_or(Exhaustion::Internal)?;
        items
            .try_push(
                NetItem::new(edit.before, (edit.after, edit.after + len)),
                acct.storage.as_deref_mut(),
            )
            .map_err(Accounting::map_storage_fail)?;
    }
    let mut composed = TrackedVec::<NetItem>::new();
    compose(
        items.as_slice(),
        second.as_slice(),
        Contributor::Operation(0),
        &mut composed,
        acct.storage.as_deref_mut(),
    )
    .map_err(Accounting::map_storage_fail)?;
    items.release(acct.storage.as_deref_mut());
    second.release(acct.storage.as_deref_mut());
    mapped.release(acct.storage.as_deref_mut());
    let mut edits = TrackedVec::<EditRecord>::new();
    let mut replacements = TrackedString::new();
    for item in composed.as_slice() {
        let before = text.get(item.original.0..item.original.1);
        let after = out
            .inner
            .get(item.current.0..item.current.1)
            .ok_or(Exhaustion::Internal)?;
        // Composition can bring a text back to where it started; that is no edit.
        if before == Some(after) {
            continue;
        }
        match edits.inner.last_mut() {
            Some(last) if last.before.1 == item.original.0 => last.before.1 = item.original.1,
            _ => edits
                .try_push(
                    EditRecord {
                        before: item.original,
                        after: item.current.0,
                        text: replacements.inner.len(),
                    },
                    acct.storage.as_deref_mut(),
                )
                .map_err(Accounting::map_storage_fail)?,
        }
        Builder::push_to(&mut replacements, after, acct)?;
    }
    composed.release(acct.storage.as_deref_mut());
    let step = StepRecord {
        index: 0,
        edits: std::mem::take(&mut edits.inner),
        text: std::mem::take(&mut replacements.inner),
    };
    Ok((out, step))
}
