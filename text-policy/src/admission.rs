//! Admission: whether a policy accepts a text. A pass gives the accepted text, its counts and the
//! complete repair ledger. A refusal gives every violation at the first stage that fails, as
//! exact counts per subject and the first [`WITNESSES`] violations in order.
//!
//! The stages, in order: strict ingress, each authorized preliminary repair, the candidate, and
//! the output after NFC with the repair postconditions and the length limits. A refusal reports
//! only the stage that failed first, and the engine never repairs or normalizes a refused value
//! to look for later violations.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::fmt;
use std::ops::Range;

use crate::accounting::{Accounting, require_output_bytes};
use crate::coordinates::range_of;
use crate::execution::{StorageAccount, TrackedString, TrackedVec, merge_spans_to_attribution};
use crate::ingress::{IngressDecode, decode_ingress};
use crate::location::{Attr, AttributedOutcome, EditMap, Loc};
use crate::matchers::{self, Event, Matcher, Start};
use crate::profile::rewrite;
use crate::{
    ConflictCause, Counts, Edition, EncodingErrorKind, EncodingFailure, Exhaustion, IngressConfig,
    Input, Location, MatchKind, Offset, OffsetUnit, OperationError, Options, Policy, PolicyMatcher,
    RepairLedger, RuleId, SourceEncoding, SourceId, SourceInfo, Span, Spans, Unit,
};

pub(crate) const ORIGINAL_SOURCE: SourceId = SourceId::new(1);
pub(crate) const DECODED_SOURCE: SourceId = SourceId::new(2);
pub(crate) const OUTPUT_SOURCE: SourceId = SourceId::new(3);

/// How many violations a refusal keeps: the first in order. [`Refused::total`] counts them all.
pub const WITNESSES: usize = 64;

/// The most spans a violation's [`Location::Disjoint`] lists. A location with more is reported
/// as its covering span, so a refusal's witnesses stay bounded.
pub const MAX_LOCATION_SPANS: usize = 16;

/// The result of [`Policy::admit`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // A refusal carries its exact counts inline.
pub enum Admission<'a> {
    /// The policy accepts the text, possibly repaired.
    Pass(Accepted<'a>),
    /// The policy refuses the text.
    Refuse(Refused),
}

/// Text a policy accepted, with the repairs that made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accepted<'a> {
    text: Cow<'a, str>,
    counts: Counts,
    repairs: RepairLedger,
    ingress: IngressInfo,
}

impl<'a> Accepted<'a> {
    /// The accepted UTF-8 text.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The accepted UTF-8 text, borrowed from the input when no repair changed it.
    pub fn into_cow(self) -> Cow<'a, str> {
        self.text
    }

    /// Lengths of the accepted text under the policy's edition.
    pub const fn counts(&self) -> &Counts {
        &self.counts
    }

    /// Every repair, in repair order: replaying them on the decoded input gives the accepted text.
    pub const fn repairs(&self) -> &RepairLedger {
        &self.repairs
    }

    /// The input's encoding, offset unit and any consumed byte-order mark.
    pub const fn ingress(&self) -> &IngressInfo {
        &self.ingress
    }

    #[cfg(feature = "unstable-retained-heap")]
    fn retained_heap_bytes(&self) -> usize {
        let text = match &self.text {
            Cow::Owned(text) => text.capacity(),
            Cow::Borrowed(_) => 0,
        };
        text.saturating_add(self.repairs.heap_bytes())
    }

    /// Copy any borrowed input into owned storage, failing rather than aborting when an
    /// allocation fails.
    pub fn try_into_owned(self) -> Result<Accepted<'static>, OperationError> {
        Ok(Accepted {
            text: try_cow_into_owned(self.text)?,
            counts: self.counts,
            repairs: self.repairs,
            ingress: self.ingress,
        })
    }
}

impl Admission<'_> {
    /// The capacity of the heap allocations this result owns, in bytes: an owned accepted text,
    /// the repair ledger's records, replacement texts and disjoint spans, or a refusal's kept
    /// violations, their disjoint spans and its diagnostic text. Borrowed input, allocator
    /// rounding and metadata, transient peaks while the result was made, and the caller's own
    /// containers are not counted.
    ///
    /// This is for the co-shipped debugger, which keeps results within a byte budget. It exists
    /// only with the `unstable-retained-heap` feature, which carries no compatibility promise:
    /// what it counts follows this release's storage layout.
    #[cfg(feature = "unstable-retained-heap")]
    pub fn retained_heap_bytes(&self) -> usize {
        match self {
            Self::Pass(accepted) => accepted.retained_heap_bytes(),
            Self::Refuse(refused) => refused.retained_heap_bytes(),
        }
    }

    /// Copy any borrowed input into owned storage.
    pub fn try_into_owned(self) -> Result<Admission<'static>, OperationError> {
        Ok(match self {
            Self::Pass(accepted) => Admission::Pass(accepted.try_into_owned()?),
            Self::Refuse(refused) => Admission::Refuse(refused),
        })
    }
}

fn try_cow_into_owned(cow: Cow<'_, str>) -> Result<Cow<'static, str>, OperationError> {
    match cow {
        Cow::Owned(owned) => Ok(Cow::Owned(owned)),
        Cow::Borrowed(borrowed) => {
            let mut owned = String::new();
            owned
                .try_reserve_exact(borrowed.len())
                .map_err(|_| OperationError::AllocationFailed)?;
            owned.push_str(borrowed);
            Ok(Cow::Owned(owned))
        }
    }
}

/// Where the input came from: its encoding, the unit of its original locations and any
/// byte-order mark ingress consumed.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct IngressInfo {
    encoding: SourceEncoding,
    offset_unit: OffsetUnit,
    consumed_signature: Option<Span>,
}

impl IngressInfo {
    pub(crate) fn of(input: Input<'_>, consumed_signature: Option<Span>) -> Self {
        Self {
            encoding: input.encoding(),
            offset_unit: input.offset_unit(),
            consumed_signature,
        }
    }

    /// The encoding of the supplied input.
    pub const fn encoding(&self) -> SourceEncoding {
        self.encoding
    }

    /// The unit of every original location: bytes, or UTF-16 code units for native UTF-16.
    pub const fn offset_unit(&self) -> OffsetUnit {
        self.offset_unit
    }

    /// Where a leading byte-order mark that ingress consumed was, in the original input's
    /// units, if one was.
    pub fn consumed_signature(&self) -> Option<Range<usize>> {
        self.consumed_signature.map(range_of)
    }
}

impl fmt::Debug for IngressInfo {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("IngressInfo")
            .field("encoding", &self.encoding)
            .field("offset_unit", &self.offset_unit)
            .field("consumed_signature", &self.consumed_signature())
            .finish()
    }
}

/// A bounded list: the first items in order and how many there are in all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail<T> {
    items: Vec<T>,
    total: u64,
}

impl<T> Detail<T> {
    pub(crate) const fn new(items: Vec<T>, total: u64) -> Self {
        Self { items, total }
    }

    /// The items kept, in order.
    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// How many items there are in all, kept or not.
    pub const fn total(&self) -> u64 {
        self.total
    }

    /// Whether items were left out: [`Detail::total`] is more than the items kept.
    pub fn is_truncated(&self) -> bool {
        u64::try_from(self.items.len()).map_or(true, |kept| kept < self.total)
    }
}

/// The stage of admission a violation fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CheckPoint {
    /// Strict decoding of the input.
    Ingress,
    /// The structural checks of this rule's repair pass.
    Repair(RuleId),
    /// The candidate after the preliminary repairs, before NFC.
    Candidate,
    /// The output after NFC: rejected rules, the repertoire, repair postconditions and limits.
    Output,
}

impl CheckPoint {
    /// Lowercase identifier: `ingress`, `repair`, `candidate` or `output`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Ingress => "ingress",
            Self::Repair(_) => "repair",
            Self::Candidate => "candidate",
            Self::Output => "output",
        }
    }
}

/// Which bound of a length limit a text violates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Direction {
    /// Longer than the maximum.
    Max,
    /// Shorter than the minimum.
    Min,
}

impl Direction {
    /// `max` or `min`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Max => "max",
            Self::Min => "min",
        }
    }
}

/// Why a violation fails its stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Reason {
    /// The input is not valid in its declared encoding.
    InvalidEncoding(EncodingErrorKind),
    /// A rejected rule matched.
    Rule { id: RuleId, kind: MatchKind },
    /// A character or sequence is outside the selected repertoire.
    OutsideRepertoire { kind: MatchKind },
    /// A repair failed: its pass would change grapheme segmentation, or the output still matches
    /// the repaired rule.
    RepairConflict { id: RuleId, cause: ConflictCause },
    /// The output is outside a length limit: `actual` is its length in `unit`.
    Limit {
        unit: Unit,
        direction: Direction,
        bound: u64,
        actual: u64,
    },
}

impl Reason {
    /// `invalid_encoding`, `rule`, `repertoire`, `repair_conflict` or `limit`, as records name
    /// the kind of reason.
    pub const fn id(&self) -> &'static str {
        match self {
            Self::InvalidEncoding(_) => "invalid_encoding",
            Self::Rule { .. } => "rule",
            Self::OutsideRepertoire { .. } => "repertoire",
            Self::RepairConflict { .. } => "repair_conflict",
            Self::Limit { .. } => "limit",
        }
    }

    /// The rule, repertoire, encoding or limit this violation counts against.
    pub const fn subject(&self) -> Subject {
        match *self {
            Self::InvalidEncoding(_) => Subject::Encoding,
            Self::Rule { id, .. } | Self::RepairConflict { id, .. } => Subject::Rule(id),
            Self::OutsideRepertoire { .. } => Subject::Repertoire,
            Self::Limit {
                unit, direction, ..
            } => Subject::Limit { unit, direction },
        }
    }

    /// The match kind of a rule or repertoire match.
    pub const fn kind(&self) -> Option<MatchKind> {
        match *self {
            Self::Rule { kind, .. } | Self::OutsideRepertoire { kind } => Some(kind),
            _ => None,
        }
    }

    /// The reason in words, naming characters with `edition`'s data: the policy's edition.
    /// `{}` writes the words and `{:?}` the same words quoted, so a list of them prints with
    /// `{:?}`.
    ///
    /// ```
    /// use text_policy::{Admission, Edition, Policy};
    ///
    /// let edition = Edition::from_id("u18.0.0-e18.0-cldr49-r1").unwrap();
    /// let policy = Policy::parse_or_expand("label@1:any", edition).unwrap();
    /// let options = policy.options_for_input(64);
    /// let Ok(Admission::Refuse(refused)) = policy.admit("Jo\u{202E}hn", &options) else {
    ///     panic!("a direction override is refused");
    /// };
    /// let reasons = refused.violations().iter().map(|v| v.reason().describe(edition));
    /// let words = format!("{:?}", reasons.collect::<Vec<_>>());
    /// assert!(words.starts_with("[\"bidi-controls@1 matched RIGHT-TO-LEFT OVERRIDE"));
    /// ```
    pub const fn describe(&self, edition: Edition) -> impl fmt::Display + fmt::Debug + '_ {
        DescribedReason {
            reason: self,
            edition,
        }
    }
}

struct DescribedReason<'a> {
    reason: &'a Reason,
    edition: Edition,
}

impl fmt::Debug for DescribedReason<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.to_string(), out)
    }
}

impl fmt::Display for DescribedReason<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let matched = |out: &mut fmt::Formatter<'_>, name: &str, kind: MatchKind| {
            if let MatchKind::Scalar { scalar, .. } = kind
                && !self.edition.unicode().has_scalar_names()
            {
                return write!(out, "{name} matched U+{:04X}", u32::from(scalar));
            }
            write!(out, "{name} matched {}", kind.label(self.edition))
        };
        match *self.reason {
            Reason::InvalidEncoding(kind) => write!(out, "{kind}"),
            Reason::Rule { id, kind } => matched(out, id.as_str(), kind),
            // The character, by code point and name: the kind's label alone names none.
            Reason::OutsideRepertoire { kind } => match kind.scalar() {
                Some(scalar) => {
                    write!(out, "repertoire@1 matched U+{:04X}", u32::from(scalar))?;
                    if let Some(name) = self.edition.unicode().scalar_display_name(scalar) {
                        write!(out, " {name}")?;
                    }
                    out.write_str(" outside the selected repertoire")
                }
                None => matched(out, "repertoire@1", kind),
            },
            Reason::RepairConflict { id, cause } => {
                let msg = match cause {
                    ConflictCause::StillMatches => "still matches after repair",
                    ConflictCause::ChangesGraphemeSegmentation => {
                        "would change grapheme boundaries outside the repaired span"
                    }
                };
                write!(out, "{id} {msg}")
            }
            Reason::Limit {
                unit,
                direction: Direction::Max,
                bound,
                actual,
            } => write!(
                out,
                "{actual} {} is over the maximum of {bound}",
                unit_words(unit, actual)
            ),
            Reason::Limit {
                unit,
                direction: Direction::Min,
                bound,
                actual,
            } => write!(
                out,
                "{actual} {} is under the minimum of {bound}",
                unit_words(unit, actual)
            ),
        }
    }
}

const fn unit_words(unit: Unit, count: u64) -> &'static str {
    match (unit, count == 1) {
        (Unit::Bytes, false) => "bytes",
        (Unit::Bytes, true) => "byte",
        (Unit::Scalars, false) => "scalars",
        (Unit::Scalars, true) => "scalar",
        (Unit::Utf16Units, false) => "UTF-16 units",
        (Unit::Utf16Units, true) => "UTF-16 unit",
        (Unit::Graphemes, false) => "grapheme clusters",
        (Unit::Graphemes, true) => "grapheme cluster",
    }
}

/// What a violation counts against: a rule, the repertoire, the input's encoding or one bound of
/// a length limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Subject {
    Encoding,
    Rule(RuleId),
    Repertoire,
    Limit { unit: Unit, direction: Direction },
}

const SUBJECTS: usize = 1 + RuleId::ALL.len() + 1 + 2 * Unit::ALL.len();

impl Subject {
    /// `encoding`, `rule`, `repertoire` or `limit`, as records name the kind of subject.
    pub const fn id(&self) -> &'static str {
        match self {
            Self::Encoding => "encoding",
            Self::Rule(_) => "rule",
            Self::Repertoire => "repertoire",
            Self::Limit { .. } => "limit",
        }
    }

    /// Every subject in the order a refusal counts them: the encoding, the catalogue's rules with
    /// the repertoire before `mixed-script-words@1`, then each maximum and each minimum by unit.
    const ORDER: [Self; SUBJECTS] = {
        let mut order = [Self::Encoding; SUBJECTS];
        let mut slot = 1;
        let mut rules = RuleId::ALL;
        while let [rule, rest @ ..] = rules {
            #[allow(clippy::indexing_slicing)] // `slot` counts fewer entries than the array holds.
            if rule.index() == RuleId::MIXED_SCRIPT_WORDS_V1.index() {
                order[slot] = Self::Repertoire;
                slot += 1;
            }
            #[allow(clippy::indexing_slicing)]
            {
                order[slot] = Self::Rule(*rule);
            }
            slot += 1;
            rules = rest;
        }
        let directions = [Direction::Max, Direction::Min];
        let mut d = 0;
        while d < directions.len() {
            let mut u = 0;
            while u < Unit::ALL.len() {
                #[allow(clippy::indexing_slicing)]
                {
                    order[slot] = Self::Limit {
                        unit: Unit::ALL[u],
                        direction: directions[d],
                    };
                }
                slot += 1;
                u += 1;
            }
            d += 1;
        }
        order
    };

    /// Position in [`Subject::ORDER`].
    const fn position(self) -> usize {
        let mixed = RuleId::MIXED_SCRIPT_WORDS_V1.index();
        match self {
            Self::Encoding => 0,
            Self::Rule(rule) if rule.index() >= mixed => 2 + rule.index(),
            Self::Rule(rule) => 1 + rule.index(),
            Self::Repertoire => 1 + mixed,
            Self::Limit { unit, direction } => {
                let d = match direction {
                    Direction::Max => 0,
                    Direction::Min => 1,
                };
                2 + RuleId::ALL.len() + d * Unit::ALL.len() + unit as usize
            }
        }
    }
}

/// One violation: the stage it fails, why, and where in the original input.
#[derive(Clone, PartialEq, Eq)]
pub struct Violation {
    at: CheckPoint,
    reason: Reason,
    location: Loc,
    /// For a repair that would change grapheme segmentation, the character whose edit causes it
    /// and where it is in the original; the location gives the neighbors it affects. Only the
    /// experimental findings view reads it.
    pub(crate) edited: Option<Edited>,
}

/// The character a repair edits, in the original input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Edited {
    pub(crate) scalar: char,
    pub(crate) location: Loc,
}

impl Violation {
    pub const fn at(&self) -> CheckPoint {
        self.at
    }

    pub const fn reason(&self) -> &Reason {
        &self.reason
    }

    /// Where in the original input, in its units. A length limit covers the whole field.
    pub fn location(&self) -> Location<'_> {
        location_of(&self.location)
    }
}

/// The public form of an internal location.
pub(crate) fn location_of(location: &Loc) -> Location<'_> {
    match location {
        Loc::Exact(span) => Location::Exact(range_of(*span)),
        Loc::Covering(span) => Location::Covering(range_of(*span)),
        Loc::Disjoint(set) => Location::Disjoint(Spans::from_spans(set.spans())),
        Loc::WholeField => Location::WholeField,
    }
}

impl fmt::Debug for Violation {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Violation")
            .field("at", &self.at)
            .field("reason", &self.reason)
            .field("location", &self.location())
            .finish()
    }
}

/// Text at the stage that failed, kept when [`Options::with_diagnostic`] asks for it. It is never
/// accepted text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    at: CheckPoint,
    text: String,
}

impl Diagnostic {
    /// The stage whose value this is: the candidate or the output.
    pub const fn at(&self) -> CheckPoint {
        self.at
    }

    /// The refused text at that stage.
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// A refusal: every violation at the first stage that fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    at: CheckPoint,
    violations: Detail<Violation>,
    counts: [u64; SUBJECTS],
    ingress: IngressInfo,
    diagnostic: Option<Diagnostic>,
}

impl Refused {
    /// The stage that failed.
    pub const fn at(&self) -> CheckPoint {
        self.at
    }

    /// The first [`WITNESSES`] violations in order: by the start and then the end of their
    /// original location, then by subject in catalogue order, then in the order found, with
    /// length limits last, maxima before minima, by unit. Never empty.
    pub fn violations(&self) -> &[Violation] {
        self.violations.items()
    }

    /// The number of violations, kept or not.
    pub const fn total(&self) -> u64 {
        self.violations.total()
    }

    /// Whether violations were left out of [`Refused::violations`].
    pub fn is_truncated(&self) -> bool {
        self.violations.is_truncated()
    }

    /// The exact number of violations against `subject`.
    pub fn count(&self, subject: Subject) -> u64 {
        self.counts.get(subject.position()).copied().unwrap_or(0)
    }

    /// Each subject with violations and their exact number, in catalogue order.
    pub fn counts(&self) -> impl Iterator<Item = (Subject, u64)> + '_ {
        Subject::ORDER
            .iter()
            .zip(self.counts)
            .filter(|&(_, count)| count > 0)
            .map(|(&subject, count)| (subject, count))
    }

    /// The input's encoding, offset unit and any consumed byte-order mark.
    pub const fn ingress(&self) -> &IngressInfo {
        &self.ingress
    }

    /// The refused text at the failing stage, when requested and no longer than the output cap.
    pub const fn diagnostic(&self) -> Option<&Diagnostic> {
        self.diagnostic.as_ref()
    }

    #[cfg(feature = "unstable-retained-heap")]
    fn retained_heap_bytes(&self) -> usize {
        let violations = self.violations.items.iter().fold(
            self.violations
                .items
                .capacity()
                .saturating_mul(size_of::<Violation>()),
            |sum, violation| match &violation.location {
                Loc::Disjoint(set) => sum.saturating_add(set.heap_bytes()),
                _ => sum,
            },
        );
        violations.saturating_add(
            self.diagnostic
                .as_ref()
                .map_or(0, |diagnostic| diagnostic.text.capacity()),
        )
    }
}

/// Run `policy` over `input`.
pub(crate) fn admit<'a>(
    policy: &Policy,
    input: Input<'a>,
    options: &Options,
) -> Result<Admission<'a>, OperationError> {
    run(policy, input, options, Modes::ALL, WITNESSES).map(|(admission, _)| admission)
}

/// Every violation of a refusal, in the order found, with the production result. Only the
/// tests below use it.
#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-arabic-script",
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
))]
pub(crate) fn admit_unbounded<'a>(
    policy: &Policy,
    input: Input<'a>,
    options: &Options,
) -> Result<(Admission<'a>, Vec<Violation>), OperationError> {
    run(policy, input, options, Modes::ALL, usize::MAX)
}

/// Optimizations a differential test can turn off.
#[derive(Clone, Copy)]
pub(crate) struct Modes {
    pub(crate) fast_path: bool,
    pub(crate) nfc_closure_skip: bool,
}

impl Modes {
    pub(crate) const ALL: Self = Self {
        fast_path: true,
        nfc_closure_skip: true,
    };
}

#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-arabic-script",
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
))]
pub(crate) fn admit_with_modes<'a>(
    policy: &Policy,
    input: Input<'a>,
    options: &Options,
    modes: Modes,
) -> Result<Admission<'a>, OperationError> {
    run(policy, input, options, modes, WITNESSES).map(|(admission, _)| admission)
}

/// The admission engine: `witnesses` bounds the violations kept. With `usize::MAX` it also
/// returns every violation in the order found.
fn run<'a>(
    policy: &Policy,
    input: Input<'a>,
    options: &Options,
    modes: Modes,
    witnesses: usize,
) -> Result<(Admission<'a>, Vec<Violation>), OperationError> {
    options.admit_input(input)?;
    let mut storage = StorageAccount::new(options.storage_bytes());
    let mut acct = Accounting::new(Some(&mut storage));
    let ingress_config = policy.plan().ingress;
    let decoded = match decode_ingress(
        input,
        ingress_config,
        ORIGINAL_SOURCE,
        DECODED_SOURCE,
        options.output_bytes(),
        &mut acct,
    ) {
        IngressDecode::Decoded(decoded) => decoded,
        IngressDecode::InvalidEncoding(failure) => {
            let signature = consumed_signature_on_invalid_encoding(
                input,
                ingress_config,
                failure,
                ORIGINAL_SOURCE,
            );
            let mut violations = Violations::new(CheckPoint::Ingress, witnesses);
            violations
                .push(
                    Reason::InvalidEncoding(failure.kind()),
                    Loc::Exact(failure.span()),
                )
                .map_err(|ex| options.error(ex))?;
            let (refused, all) = violations
                .finish(IngressInfo::of(input, signature), None)
                .map_err(|ex| options.error(ex))?;
            return Ok((Admission::Refuse(refused), all));
        }
        IngressDecode::Failed(ex) => return Err(options.error(ex)),
    };
    let (decoded, ingress_map, signature) = decoded.into_parts();
    let start = if signature.is_some() {
        Start::Later
    } else {
        Start::Input
    };
    let ingress = IngressInfo::of(input, signature);
    let edit_map =
        EditMap::with_ingress(ingress_map, output_info()).ok_or(OperationError::Internal)?;
    let mut stages = Stages {
        policy,
        options,
        modes,
        witnesses,
        edit_map,
        start,
        output: TrackedString::new(),
        temporary: TrackedString::new(),
    };
    let outcome = stages.run(&decoded, &mut acct);
    match outcome {
        Ok(StageOutcome::Pass {
            changed,
            repairs,
            counts,
        }) => {
            let text = if changed {
                Cow::Owned(std::mem::take(&mut stages.temporary.inner))
            } else {
                decoded
            };
            Ok((
                Admission::Pass(Accepted {
                    text,
                    counts,
                    repairs,
                    ingress,
                }),
                Vec::new(),
            ))
        }
        Ok(StageOutcome::Refuse {
            violations,
            diagnostic,
        }) => {
            let (refused, all) = violations
                .finish(ingress, diagnostic)
                .map_err(|ex| options.error(ex))?;
            Ok((Admission::Refuse(refused), all))
        }
        Err(ex) => Err(options.error(ex)),
    }
}

#[allow(clippy::large_enum_variant)]
enum StageOutcome {
    Pass {
        /// Whether a repair changed the text, which is then in `Stages::temporary`.
        changed: bool,
        repairs: RepairLedger,
        counts: Counts,
    },
    Refuse {
        violations: Violations,
        diagnostic: Option<Diagnostic>,
    },
}

struct Stages<'p> {
    policy: &'p Policy,
    options: &'p Options,
    modes: Modes,
    witnesses: usize,
    /// The repair passes that changed the text, whose records become the ledger.
    edit_map: EditMap,
    /// Where the current text starts: at the input's first scalar until a consumed signature or
    /// a repair's edit at its start moves it.
    start: Start,
    output: TrackedString,
    /// The current text once a repair changed it.
    temporary: TrackedString,
}

impl Stages<'_> {
    fn run(
        &mut self,
        decoded: &str,
        acct: &mut Accounting<'_>,
    ) -> Result<StageOutcome, Exhaustion> {
        let plan = self.policy.plan();
        let edition = plan.edition;
        let repertoire = self.policy.repertoire();
        let output_limit = self.options.output_bytes();
        if self.modes.fast_path
            && plan.supports_clean_fast_path()
            && let Some(cert) =
                crate::fast_path::try_clean_fast_path(plan, repertoire, decoded, output_limit)?
        {
            return Ok(StageOutcome::Pass {
                changed: false,
                repairs: RepairLedger::default(),
                counts: cert.counts,
            });
        }

        let mut changed = false;
        for rule in plan.prelim_repairs() {
            let pass_idx = self.edit_map.pass_count();
            let mut violations = Violations::new(CheckPoint::Repair(rule), self.witnesses);
            let mut failed = None;
            let candidate = if changed {
                self.temporary.inner.as_str()
            } else {
                decoded
            };
            let edit_map = &self.edit_map;
            let outcome = rewrite::apply_repair(
                edition,
                rule,
                candidate,
                self.start,
                &mut self.output.inner,
                &mut self.output.requested_cap,
                output_limit,
                acct,
                &mut |mut sources, acct| {
                    let location = attribute_pass_ranges(edit_map, pass_idx, &sources.vec, acct);
                    let edited = sources.edited.take().map(|range| {
                        let scalar = usize::try_from(range.start)
                            .ok()
                            .and_then(|start| candidate.get(start..))
                            .and_then(|rest| rest.chars().next());
                        let span = usize::try_from(range.start)
                            .ok()
                            .zip(usize::try_from(range.end).ok())
                            .map(|(start, end)| start..end);
                        (scalar, span)
                    });
                    sources.release(acct);
                    let edited = match edited {
                        Some((Some(scalar), Some(span))) => {
                            match attribute_pass_span(edit_map, pass_idx, &span) {
                                Ok(location) => Some(Edited { scalar, location }),
                                Err(ex) => {
                                    failed = Some(ex);
                                    return Ok(false);
                                }
                            }
                        }
                        _ => None,
                    };
                    let pushed = location.and_then(|location| {
                        violations.push_edited(
                            Reason::RepairConflict {
                                id: rule,
                                cause: ConflictCause::ChangesGraphemeSegmentation,
                            },
                            location,
                            edited,
                        )
                    });
                    if let Err(ex) = pushed {
                        failed = Some(ex);
                        return Ok(false);
                    }
                    Ok(true)
                },
            )?;
            if let Some(ex) = failed {
                return Err(ex);
            }
            match outcome {
                rewrite::PassOutcome::Unchanged => {}
                rewrite::PassOutcome::Changed(pass) => {
                    if pass.edits_start() {
                        self.start = Start::Later;
                    }
                    self.edit_map.push_pass(pass, acct)?;
                    std::mem::swap(&mut self.output, &mut self.temporary);
                    changed = true;
                }
                rewrite::PassOutcome::Conflict => {
                    return Ok(StageOutcome::Refuse {
                        violations,
                        diagnostic: None,
                    });
                }
            }
        }

        // Candidate guards run before authorized NFC.
        let candidate = if changed {
            self.temporary.inner.as_str()
        } else {
            decoded
        };
        let pass_idx = self.edit_map.pass_count();
        let mut violations = Violations::new(CheckPoint::Candidate, self.witnesses);
        check(
            edition,
            plan.candidate_matchers(),
            repertoire,
            plan.delegated,
            candidate,
            self.start,
            &self.edit_map,
            pass_idx,
            &mut violations,
            acct,
        )?;
        if violations.found() {
            let diagnostic = self.diagnostic(CheckPoint::Candidate, candidate)?;
            return Ok(StageOutcome::Refuse {
                violations,
                diagnostic,
            });
        }

        // Authorized NFC.
        let mut nfc_changed = false;
        if plan.repair_nfc {
            match rewrite::apply_repair(
                edition,
                RuleId::NON_NFC_V1,
                candidate,
                self.start,
                &mut self.output.inner,
                &mut self.output.requested_cap,
                output_limit,
                acct,
                &mut |mut sources, acct| {
                    sources.release(acct);
                    Ok(false)
                },
            )? {
                rewrite::PassOutcome::Unchanged => {}
                rewrite::PassOutcome::Changed(pass) => {
                    if pass.edits_start() {
                        self.start = Start::Later;
                    }
                    self.edit_map.push_pass(pass, acct)?;
                    std::mem::swap(&mut self.output, &mut self.temporary);
                    changed = true;
                    nfc_changed = true;
                }
                rewrite::PassOutcome::Conflict => return Err(Exhaustion::Internal),
            }
        }
        let output = if changed {
            self.temporary.inner.as_str()
        } else {
            decoded
        };

        // Output guards, repair postconditions and limits. An output equal to the candidate has
        // already passed the candidate guards, so only the postconditions run on it.
        let pass_idx = self.edit_map.pass_count();
        let mut violations = Violations::new(CheckPoint::Output, self.witnesses);
        // NFC neither creates nor removes a contextual trigger, so the output has one exactly
        // when the candidate did.
        let skip_output_after_nfc = self.modes.nfc_closure_skip
            && nfc_changed
            && plan.can_skip_output_after_nfc
            && !output.chars().any(is_contextual_trigger);
        if !skip_output_after_nfc {
            if nfc_changed {
                check(
                    edition,
                    plan.output_matchers_after_nfc(),
                    repertoire,
                    plan.delegated,
                    output,
                    self.start,
                    &self.edit_map,
                    pass_idx,
                    &mut violations,
                    acct,
                )?;
            } else {
                check(
                    edition,
                    plan.postcondition_matchers(),
                    repertoire,
                    plan.delegated,
                    output,
                    self.start,
                    &self.edit_map,
                    pass_idx,
                    &mut violations,
                    acct,
                )?;
            }
        }
        let counts = measure(edition, output);
        for unit in Unit::ALL {
            let bounds = self.policy.limit(unit);
            let actual = u64::try_from(unit.count(counts)).unwrap_or(u64::MAX);
            if let Some(max) = bounds.max
                && actual > max
            {
                violations.push(
                    Reason::Limit {
                        unit,
                        direction: Direction::Max,
                        bound: max,
                        actual,
                    },
                    Loc::WholeField,
                )?;
            }
            if let Some(min) = bounds.min
                && actual < min
            {
                violations.push(
                    Reason::Limit {
                        unit,
                        direction: Direction::Min,
                        bound: min,
                        actual,
                    },
                    Loc::WholeField,
                )?;
            }
        }
        if violations.found() {
            let diagnostic = self.diagnostic(CheckPoint::Output, output)?;
            return Ok(StageOutcome::Refuse {
                violations,
                diagnostic,
            });
        }

        let output_bytes = u64::try_from(output.len()).unwrap_or(u64::MAX);
        require_output_bytes(output_bytes, output_limit)?;
        // The text before the last pass is no longer needed.
        self.output.release(acct.storage.as_deref_mut());
        let repairs = self.edit_map.finish(acct)?;
        Ok(StageOutcome::Pass {
            changed,
            repairs,
            counts,
        })
    }

    /// The refused text at `at`, if asked for and no longer than the output cap. It is optional
    /// evidence: a longer one is left out rather than failing the refusal.
    fn diagnostic(&self, at: CheckPoint, text: &str) -> Result<Option<Diagnostic>, Exhaustion> {
        if !self.options.diagnostic()
            || u64::try_from(text.len()).map_or(true, |len| len > self.options.output_bytes())
        {
            return Ok(None);
        }
        let mut copy = String::new();
        copy.try_reserve_exact(text.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        copy.push_str(text);
        Ok(Some(Diagnostic { at, text: copy }))
    }
}

/// Run each of `matchers` over `text`, the input to pass `pass_idx`, and collect every match as
/// a violation.
#[allow(clippy::too_many_arguments)]
fn check(
    edition: Edition,
    matchers: impl Iterator<Item = crate::profile::CompiledMatcher>,
    repertoire: &crate::Repertoire,
    delegated: crate::profile::repertoire::DelegatedClasses,
    text: &str,
    start: Start,
    edit_map: &EditMap,
    pass_idx: usize,
    violations: &mut Violations,
    acct: &mut Accounting<'_>,
) -> Result<(), Exhaustion> {
    let mut fused_mask = 0u64;
    let mut postcondition_mask = 0u64;
    for entry in matchers {
        if let PolicyMatcher::Rule(rule) = entry.matcher {
            let bit = matchers::rule_bit(rule);
            if (matchers::FUSED_RULES_MASK & bit) != 0 {
                fused_mask |= bit;
                if entry.is_repair_postcondition {
                    postcondition_mask |= bit;
                }
                continue;
            }
        }
        let matcher = Matcher::of(entry.matcher, repertoire, delegated)?;
        matchers::run(edition, text, start, matcher, acct, |event, _| {
            let Event::Complete { span, kind, .. } = event else {
                return Ok(());
            };
            let reason = match entry.matcher {
                PolicyMatcher::Rule(id) if entry.is_repair_postcondition => {
                    Reason::RepairConflict {
                        id,
                        cause: ConflictCause::StillMatches,
                    }
                }
                PolicyMatcher::Rule(id) => Reason::Rule { id, kind },
                PolicyMatcher::Repertoire => Reason::OutsideRepertoire { kind },
            };
            let location = attribute_pass_span(edit_map, pass_idx, &span)?;
            violations.push(reason, location)?;
            Ok(())
        })?;
    }
    if fused_mask != 0 {
        matchers::run_fused(edition, text, start, fused_mask, acct, |matcher, event, _| {
            let Event::Complete { span, kind, .. } = event else {
                return Ok(());
            };
            let reason = match matcher {
                PolicyMatcher::Rule(id) if (postcondition_mask & matchers::rule_bit(id)) != 0 => {
                    Reason::RepairConflict {
                        id,
                        cause: ConflictCause::StillMatches,
                    }
                }
                PolicyMatcher::Rule(id) => Reason::Rule { id, kind },
                PolicyMatcher::Repertoire => Reason::OutsideRepertoire { kind },
            };
            let location = attribute_pass_span(edit_map, pass_idx, &span)?;
            violations.push(reason, location)?;
            Ok(())
        })?;
    }
    Ok(())
}

/// Scalars whose context an exemption or a contextual rule reads: U+200B, the joiners, U+2060,
/// U+FEFF, U+034F, U+3000 and U+1680.
pub(crate) const fn is_contextual_trigger(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{200B}'
            | '\u{200C}'
            | '\u{200D}'
            | '\u{2060}'
            | '\u{FEFF}'
            | '\u{034F}'
            | '\u{3000}'
            | '\u{1680}'
    )
}

/// The lengths of `text` in the four units, with `edition`'s grapheme clusters.
///
/// Routed through [`crate::stream::MeasureStream`] so whole-text and streaming measurement share
/// one implementation.
pub(crate) fn measure(edition: Edition, text: &str) -> Counts {
    let mut stream = crate::stream::MeasureStream::utf8(edition);
    stream.feed_str(text);
    let measured = stream.finish_str();
    measured.to_counts().unwrap_or(Counts {
        bytes: text.len(),
        scalars: 0,
        utf16_units: 0,
        graphemes: 0,
        unicode_version: edition.unicode_version(),
    })
}

// ---------------------------------------------------------------------------------------------
// Violations
// ---------------------------------------------------------------------------------------------

/// Sort key: located violations by start, end, subject position and the order found; then whole
/// field limits by subject position (maxima before minima, by unit).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    whole_field: bool,
    start: Offset,
    end: Offset,
    position: usize,
    found: u64,
}

struct Keyed {
    key: Key,
    violation: Violation,
}

impl PartialEq for Keyed {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Keyed {}

impl PartialOrd for Keyed {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Keyed {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key.cmp(&other.key)
    }
}

/// The violations of one stage: exact counts per subject and the first `limit` in order. Detail
/// draws on no storage cap: the limit bounds it.
struct Violations {
    at: CheckPoint,
    limit: usize,
    /// The kept violations, the last in order on top.
    kept: BinaryHeap<Keyed>,
    counts: [u64; SUBJECTS],
    found: u64,
    /// With no limit, every violation in the order found.
    all: Option<Vec<Violation>>,
}

impl Violations {
    fn new(at: CheckPoint, limit: usize) -> Self {
        Self {
            at,
            limit,
            kept: BinaryHeap::new(),
            counts: [0; SUBJECTS],
            found: 0,
            all: (limit == usize::MAX).then(Vec::new),
        }
    }

    const fn found(&self) -> bool {
        self.found > 0
    }

    fn push(&mut self, reason: Reason, location: Loc) -> Result<(), Exhaustion> {
        self.push_edited(reason, location, None)
    }

    fn push_edited(
        &mut self,
        reason: Reason,
        location: Loc,
        edited: Option<Edited>,
    ) -> Result<(), Exhaustion> {
        let subject = reason.subject();
        let count = self
            .counts
            .get_mut(subject.position())
            .ok_or(Exhaustion::Internal)?;
        *count = count.saturating_add(1);
        let (whole_field, start, end) = match &location {
            Loc::Exact(span) | Loc::Covering(span) => (false, span.start(), span.end()),
            Loc::Disjoint(set) => {
                let span = set.covering_span();
                (false, span.start(), span.end())
            }
            Loc::WholeField => (true, 0, 0),
        };
        let key = Key {
            whole_field,
            start,
            end,
            position: subject.position(),
            found: self.found,
        };
        self.found += 1;
        let violation = Violation {
            at: self.at,
            reason,
            location,
            edited,
        };
        if let Some(all) = &mut self.all {
            all.try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            all.push(violation.clone());
        }
        if self.kept.len() < self.limit {
            self.kept
                .try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
            self.kept.push(Keyed { key, violation });
        } else if let Some(mut last) = self.kept.peek_mut()
            && key < last.key
        {
            *last = Keyed { key, violation };
        }
        Ok(())
    }

    fn finish(
        self,
        ingress: IngressInfo,
        diagnostic: Option<Diagnostic>,
    ) -> Result<(Refused, Vec<Violation>), Exhaustion> {
        if self.kept.is_empty() {
            return Err(Exhaustion::Internal);
        }
        let sorted = self.kept.into_sorted_vec();
        let mut items = Vec::new();
        items
            .try_reserve_exact(sorted.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        items.extend(sorted.into_iter().map(|keyed| keyed.violation));
        Ok((
            Refused {
                at: self.at,
                violations: Detail::new(items, self.found),
                counts: self.counts,
                ingress,
                diagnostic,
            },
            self.all.unwrap_or_default(),
        ))
    }
}

// ---------------------------------------------------------------------------------------------
// Provenance: where violations come from in the original
// ---------------------------------------------------------------------------------------------

pub(crate) const fn output_info() -> SourceInfo {
    SourceInfo::new(OUTPUT_SOURCE, SourceEncoding::Utf8, OffsetUnit::Bytes)
}

/// The original location of `span` in the input to pass `pass_idx`.
fn attribute_pass_span(
    edit_map: &EditMap,
    pass_idx: usize,
    span: &Range<usize>,
) -> Result<Loc, Exhaustion> {
    let (Ok(start), Ok(end)) = (Offset::try_from(span.start), Offset::try_from(span.end)) else {
        return Err(Exhaustion::Internal);
    };
    let attribution = edit_map.try_attribute_pass_range_tracked(pass_idx, start, end, None)?;
    Ok(violation_location(edit_map, attribution))
}

/// The original location of `ranges`, one structural conflict in the input to pass `pass_idx`.
fn attribute_pass_ranges(
    edit_map: &EditMap,
    pass_idx: usize,
    ranges: &[Range<Offset>],
    acct: &mut Accounting<'_>,
) -> Result<Loc, Exhaustion> {
    let attribution = attribute_ranges(edit_map, pass_idx, ranges, acct)?;
    Ok(violation_location(edit_map, attribution))
}

/// A violation's location from its attribution. A location with more than
/// [`MAX_LOCATION_SPANS`] spans becomes its covering span, and one the correspondence cannot
/// establish covers the whole input.
fn violation_location(edit_map: &EditMap, attribution: Attr) -> Loc {
    match attribution {
        Attr::Exact(span) => Loc::Exact(span),
        Attr::Covering(span) => Loc::Covering(span),
        Attr::Disjoint(set) if set.spans().len() > MAX_LOCATION_SPANS => {
            Loc::Covering(set.covering_span())
        }
        Attr::Disjoint(set) => Loc::Disjoint(set),
        Attr::Unavailable => Span::new(
            edit_map.original_source().id(),
            0,
            edit_map.ingress().original_len(),
        )
        .map_or(Loc::WholeField, Loc::Covering),
    }
}

pub(crate) fn attribute_ranges(
    edit_map: &EditMap,
    pass_idx: usize,
    ranges: &[Range<Offset>],
    acct: &mut Accounting<'_>,
) -> Result<Attr, Exhaustion> {
    if ranges.is_empty() {
        return Ok(Attr::Unavailable);
    }
    let mut exact_spans = TrackedVec::<Span>::new();
    let mut approximate = false;
    for r in ranges {
        let mapped = match edit_map.try_attribute_pass_range_raw_tracked(
            pass_idx,
            r.start,
            r.end,
            acct.storage.as_deref_mut(),
        ) {
            Ok(out) => out,
            Err(err) => {
                exact_spans.release(acct.storage.as_deref_mut());
                return Err(err);
            }
        };
        match mapped {
            AttributedOutcome::Exact(span) => {
                if let Err(sf) = exact_spans.try_push(span, acct.storage.as_deref_mut()) {
                    exact_spans.release(acct.storage.as_deref_mut());
                    return Err(Accounting::map_storage_fail(sf));
                }
            }
            AttributedOutcome::Covering(span) => {
                approximate = true;
                if let Err(sf) = exact_spans.try_push(span, acct.storage.as_deref_mut()) {
                    exact_spans.release(acct.storage.as_deref_mut());
                    return Err(Accounting::map_storage_fail(sf));
                }
            }
            AttributedOutcome::Disjoint(mut inner) => {
                for &span in inner.as_slice() {
                    if let Err(sf) = exact_spans.try_push(span, acct.storage.as_deref_mut()) {
                        inner.release(acct.storage.as_deref_mut());
                        exact_spans.release(acct.storage.as_deref_mut());
                        return Err(Accounting::map_storage_fail(sf));
                    }
                }
                inner.release(acct.storage.as_deref_mut());
            }
            AttributedOutcome::Unavailable => {
                exact_spans.release(acct.storage.as_deref_mut());
                return Ok(Attr::Unavailable);
            }
        }
    }
    if exact_spans.as_slice().is_empty() {
        exact_spans.release(acct.storage.as_deref_mut());
        return Ok(Attr::Unavailable);
    }
    merge_spans_to_attribution(&mut exact_spans, approximate, acct.storage.as_deref_mut())
}

pub(crate) fn consumed_signature_on_invalid_encoding(
    input: Input<'_>,
    config: IngressConfig,
    failure: EncodingFailure,
    orig_id: SourceId,
) -> Option<Span> {
    crate::ingress::consumed_signature(input, config.bom, orig_id)
        .filter(|signature| failure.span().start() >= signature.end())
}

#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-arabic-script",
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
))]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

    use super::*;
    use crate::{Action, LimitBounds, PackId, PackSet, PolicyBuilder, PresetId, Repertoire};

    const OPTIONS: Options = Options::for_max_input(65_536);
    const FULL_PATH: Modes = Modes {
        fast_path: false,
        nfc_closure_skip: false,
    };

    fn policy(actions: &[(RuleId, Action)]) -> Policy {
        actions
            .iter()
            .fold(
                PolicyBuilder::new(Edition::U18_0_2026).repertoire(Repertoire::unrestricted()),
                |builder, &(rule, action)| builder.action(rule, action),
            )
            .build()
            .unwrap()
    }

    /// Latin, Greek and Cyrillic.
    fn european() -> PackSet {
        PackSet::new([
            PackId::LATIN_TEXT_V1,
            PackId::GREEK_TEXT_V1,
            PackId::CYRILLIC_TEXT_V1,
        ])
        .unwrap()
    }

    /// Latin, Greek, Cyrillic and CJK.
    fn multilingual() -> PackSet {
        let mut packs = european();
        packs.insert(PackId::EAST_ASIAN_TEXT_V1);
        packs
    }

    fn field(preset: PresetId, packs: PackSet) -> Policy {
        PolicyBuilder::new(Edition::U18_0_2026)
            .preset(preset)
            .repertoire(Repertoire::packs(packs))
            .build()
            .unwrap()
    }

    fn refuse<'a>(policy: &Policy, input: impl Into<Input<'a>>, options: &Options) -> Refused {
        match policy.admit(input, options).unwrap() {
            Admission::Refuse(refused) => refused,
            Admission::Pass(accepted) => panic!("passed as {:?}", accepted.as_str()),
        }
    }

    /// Each witness as `subject location`, such as `controls@1 E[0,1)`.
    fn witnesses(refused: &Refused) -> Vec<String> {
        refused.violations().iter().map(describe).collect()
    }

    fn describe(violation: &Violation) -> String {
        let subject = match violation.reason().subject() {
            Subject::Encoding => "encoding".to_owned(),
            Subject::Rule(rule) => rule.as_str().to_owned(),
            Subject::Repertoire => "repertoire@1".to_owned(),
            Subject::Limit { unit, direction } => format!("{}:{}", unit.id(), direction.id()),
        };
        let conflict = match violation.reason() {
            Reason::RepairConflict { .. } => " conflict",
            _ => "",
        };
        let span = |span: Range<usize>| format!("[{},{})", span.start, span.end);
        let location = match violation.location() {
            Location::Exact(exact) => format!("E{}", span(exact)),
            Location::Disjoint(spans) => {
                format!("D{}", spans.iter().map(span).collect::<String>())
            }
            Location::Covering(covering) => format!("C{}", span(covering)),
            Location::WholeField => "field".to_owned(),
        };
        format!("{subject}{conflict} {location}")
    }

    #[test]
    fn subjects_follow_the_catalogue_with_the_repertoire_before_mixed_script_words() {
        for (index, subject) in Subject::ORDER.iter().enumerate() {
            assert_eq!(subject.position(), index, "{subject:?}");
        }
        let mixed = Subject::Rule(RuleId::MIXED_SCRIPT_WORDS_V1).position();
        assert_eq!(Subject::Repertoire.position() + 1, mixed);
        assert_eq!(Subject::ORDER[0], Subject::Encoding);
        assert_eq!(
            Subject::ORDER[SUBJECTS - 1],
            Subject::Limit {
                unit: Unit::Graphemes,
                direction: Direction::Min
            }
        );
    }

    #[test]
    fn a_refusal_reports_every_violation_of_its_stage() {
        // core-1 row 1: the control and the bidi control both refuse.
        let both = policy(&[
            (RuleId::CONTROLS_V1, Action::Reject),
            (RuleId::BIDI_CONTROLS_V1, Action::Reject),
        ]);
        let refused = refuse(&both, "\x03a\u{202E}", &OPTIONS);
        assert_eq!(refused.at(), CheckPoint::Candidate);
        assert_eq!(
            witnesses(&refused),
            ["controls@1 E[0,1)", "bidi-controls@1 E[2,5)"]
        );
        assert_eq!(refused.total(), 2);
        assert!(!refused.is_truncated());
        assert_eq!(refused.count(Subject::Rule(RuleId::CONTROLS_V1)), 1);
        assert_eq!(refused.count(Subject::Rule(RuleId::BIDI_CONTROLS_V1)), 1);
        assert_eq!(refused.counts().count(), 2);

        // core-1 row 16: the repair stage fails first, so the bidi control is not reported.
        let repair = policy(&[
            (RuleId::BIDI_CONTROLS_V1, Action::Reject),
            (RuleId::PASTE_DEBRIS_V1, Action::Repair),
        ]);
        let refused = refuse(&repair, "\u{202E}a\u{200B}\u{0301}", &OPTIONS);
        assert_eq!(refused.at(), CheckPoint::Repair(RuleId::PASTE_DEBRIS_V1));
        assert_eq!(witnesses(&refused), ["paste-debris@1 conflict D[3,4)[7,9)"]);

        // Every line whose line-end repair would change grapheme boundaries.
        let prose = field(PresetId::PROSE_V1, PackSet::single(PackId::LATIN_TEXT_V1));
        let refused = refuse(&prose, "a \u{0301}\nb \u{0301}", &OPTIONS);
        assert_eq!(
            refused.at(),
            CheckPoint::Repair(RuleId::LINE_END_WHITESPACE_V1)
        );
        assert_eq!(
            witnesses(&refused),
            [
                "line-end-whitespace@1 conflict D[0,1)[2,4)",
                "line-end-whitespace@1 conflict D[5,6)[7,9)"
            ]
        );

        // Ingress reports the first encoding error, as core-1 row 20.
        let refused = refuse(&both, &b"a\xE2\x82"[..], &OPTIONS);
        assert_eq!(refused.at(), CheckPoint::Ingress);
        assert_eq!(witnesses(&refused), ["encoding E[1,3)"]);
    }

    #[test]
    fn overlapping_matches_sort_by_start_end_and_catalogue_order() {
        let rules = policy(&[
            (RuleId::CONTROLS_V1, Action::Reject),
            (RuleId::SPACE_VARIANTS_V1, Action::Reject),
            (RuleId::LINE_END_WHITESPACE_V1, Action::Reject),
            (RuleId::OUTER_WHITESPACE_V1, Action::Reject),
            (RuleId::REPEATED_SPACES_V1, Action::Reject),
        ]);
        let refused = refuse(&rules, "word \u{00A0}\t", &OPTIONS);
        assert_eq!(
            witnesses(&refused),
            [
                "line-end-whitespace@1 E[4,8)",
                "outer-whitespace@1 E[4,8)",
                "repeated-spaces@1 E[4,8)",
                "space-variants@1 E[5,7)",
                "controls@1 E[7,8)",
            ]
        );

        // A shorter repertoire match sorts before a longer rule match at the same start.
        let latin = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1)))
            .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
            .build()
            .unwrap();
        let refused = refuse(&latin, "\u{0430}b", &OPTIONS);
        assert_eq!(
            witnesses(&refused),
            ["repertoire@1 E[0,2)", "mixed-script-words@1 E[0,3)"]
        );
    }

    #[test]
    fn the_output_stage_reports_matches_and_every_violated_bound() {
        // core-1 row 17: the output guard after NFC, here with a maximum and a minimum.
        let policy = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::INVISIBLES_V1, Action::Reject)
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .limit(
                Unit::Bytes,
                LimitBounds {
                    min: None,
                    max: Some(3),
                },
            )
            .limit(
                Unit::Graphemes,
                LimitBounds {
                    min: Some(3),
                    max: None,
                },
            )
            .build()
            .unwrap();
        let refused = refuse(&policy, "\u{0915}\u{0301}\u{094D}\u{200D}", &OPTIONS);
        assert_eq!(refused.at(), CheckPoint::Output);
        assert_eq!(
            witnesses(&refused),
            [
                "invisibles@1 E[8,11)",
                "bytes:max field",
                "graphemes:min field"
            ]
        );
        let limits: Vec<(u64, u64)> = refused
            .violations()
            .iter()
            .filter_map(|violation| match *violation.reason() {
                Reason::Limit { bound, actual, .. } => Some((bound, actual)),
                _ => None,
            })
            .collect();
        assert_eq!(limits, [(3, 11), (3, 1)]);

        // Maxima come before minima, each in unit order.
        let both = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .limit(
                Unit::Bytes,
                LimitBounds {
                    min: Some(4),
                    max: None,
                },
            )
            .limit(
                Unit::Graphemes,
                LimitBounds {
                    min: None,
                    max: Some(2),
                },
            )
            .build()
            .unwrap();
        let refused = refuse(&both, "abc", &OPTIONS);
        assert_eq!(
            witnesses(&refused),
            ["graphemes:max field", "bytes:min field"]
        );
    }

    /// Every catalogue rule refusing, with no repertoire restriction.
    fn every_rule() -> Policy {
        let all: Vec<(RuleId, Action)> = RuleId::ALL
            .iter()
            .map(|&rule| (rule, Action::Reject))
            .collect();
        policy(&all)
    }

    #[test]
    fn a_dense_refusal_keeps_exact_counts_and_the_first_witnesses() {
        // Five rules match each CR. The run is also outer whitespace and a blank field.
        let n = 4096;
        let text = "\r".repeat(n);
        let policy = every_rule();
        let refused = refuse(&policy, text.as_str(), &OPTIONS);
        let (_, every) = admit_unbounded(&policy, Input::str(&text), &OPTIONS).unwrap();
        assert_eq!(refused.total(), 6 * n as u64 + 2);
        assert_eq!(every.len() as u64, refused.total());
        assert_eq!(refused.violations().len(), WITNESSES);
        assert!(refused.is_truncated());
        assert_eq!(
            refused.counts().map(|(_, count)| count).sum::<u64>(),
            refused.total()
        );
        for rule in [
            RuleId::CONTROLS_V1,
            RuleId::CONTROLS_EXCEPT_TAB_LF_V1,
            RuleId::CONTROLS_EXCEPT_LF_V1,
            RuleId::SOURCE_CONTROLS_V1,
            RuleId::CR_V1,
            RuleId::LINE_BREAKS_V1,
        ] {
            assert_eq!(refused.count(Subject::Rule(rule)), n as u64, "{rule}");
        }

        // The witnesses are the first of every violation, sorted independently.
        let mut sorted: Vec<&Violation> = every.iter().collect();
        sorted.sort_by_key(|violation| {
            let (start, end) = match violation.location() {
                Location::Exact(span) | Location::Covering(span) => (span.start, span.end),
                Location::Disjoint(spans) => {
                    let span = spans.covering();
                    (span.start, span.end)
                }
                Location::WholeField => (usize::MAX, usize::MAX),
            };
            (start, end, violation.reason().subject().position())
        });
        let first: Vec<Violation> = sorted[..WITNESSES].iter().map(|&v| v.clone()).collect();
        assert_eq!(refused.violations(), first);
    }

    #[test]
    fn a_location_keeps_at_most_its_span_bound() {
        // Deleting each ZWSP would join the marks around it into one cluster; the conflict
        // covers every one of them.
        let marks = "\u{0301}\u{200B}".repeat(MAX_LOCATION_SPANS + 4);
        let text = format!("a{marks}");
        let repair = policy(&[(RuleId::PASTE_DEBRIS_V1, Action::Repair)]);
        let refused = refuse(&repair, text.as_str(), &OPTIONS);
        for violation in refused.violations() {
            if let Location::Disjoint(spans) = violation.location() {
                assert!(spans.iter().len() <= MAX_LOCATION_SPANS, "{violation:?}");
            }
        }
        assert!(
            refused
                .violations()
                .iter()
                .any(|violation| matches!(violation.location(), Location::Covering(_))),
            "{:?}",
            witnesses(&refused)
        );
    }

    #[test]
    fn the_diagnostic_is_the_refused_text_when_asked_for_and_within_the_output_cap() {
        let prose = field(PresetId::PROSE_V1, PackSet::single(PackId::LATIN_TEXT_V1));
        // The line-end repair runs first; the Kelvin sign then fails the candidate repertoire
        // check.
        let text = "\u{212A} ";
        assert_eq!(refuse(&prose, text, &OPTIONS).diagnostic(), None);
        let asked = OPTIONS.with_diagnostic(true);
        let refused = refuse(&prose, text, &asked);
        let diagnostic = refused.diagnostic().unwrap();
        assert_eq!(diagnostic.at(), CheckPoint::Candidate);
        assert_eq!(diagnostic.text(), "\u{212A}");
        // A diagnostic over the output cap is left out; the refusal stays complete. Borrowed
        // input needs no output until a repair changes it.
        let small = refuse(&prose, "\u{212A}", &asked.with_output_bytes(2));
        assert_eq!(small.diagnostic(), None);
        assert_eq!(witnesses(&small), ["repertoire@1 E[0,3)"]);
    }

    fn assert_same_as_full_path(policy: &Policy, text: &str, options: &Options, context: &str) {
        let fast = admit_with_modes(policy, Input::str(text), options, Modes::ALL);
        let full = admit_with_modes(policy, Input::str(text), options, FULL_PATH);
        assert_eq!(fast, full, "{context}");
    }

    #[test]
    fn the_fast_path_gives_the_full_path_result_across_fields_packs_and_options() {
        let repertoires = [
            ("arabic", PackSet::single(PackId::ARABIC_SCRIPT_V1)),
            ("latin", PackSet::single(PackId::LATIN_TEXT_V1)),
            ("greek", PackSet::single(PackId::GREEK_TEXT_V1)),
            ("cyrillic", PackSet::single(PackId::CYRILLIC_TEXT_V1)),
            ("cjk", PackSet::single(PackId::EAST_ASIAN_TEXT_V1)),
            ("euro", european()),
            ("multi", multilingual()),
        ];
        let mut samples: Vec<String> = [
            "",
            "a",
            " ",
            "\n",
            "  ",
            " \n",
            "\n ",
            " a",
            "a ",
            "\r",
            "\r\n",
            "\t",
            "\x7F",
            "\0",
            "Plain ASCII field with no repairs.",
            "Plain ASCII\nline two\nline three.",
            "Plain  ASCII with  double spaces.",
            "Hyv\u{E4}\u{E4} p\u{E4}iv\u{E4}\u{E4}! \u{2013} \u{C5}bo. \u{2018}test\u{2019} \u{20AC}100",
            "Hawai\u{02BB}i a\u{02BC}b",
            "\u{1DF96}",
            "\u{039A}\u{03B1}\u{03BB}\u{03B7}\u{03BC}\u{03AD}\u{03C1}\u{03B1} Helsinki",
            "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442} Helsinki",
            "\u{6771}\u{4EAC}\u{30AB}\u{30CA} \u{C11C}\u{C6B8}\u{6771}\u{4EAC} \u{3007}\u{3001}\u{3002}\u{300C}\u{300D}",
            "\u{6771}\u{4EAC}\u{3000}\u{30AB}\u{30CA}",
            "\u{3000}x",
            "\u{30AB}\u{30CA}\u{C11C}\u{C6B8}",
            "p\u{0430}ypal",
            "cafe\u{0301}",
            "A\u{00A0}B",
            "A\u{2010}B",
            "A\u{200B}B",
            "\u{202E}abc",
            "abc\u{202E}",
            "\u{1100}\u{1161}",
            "\u{1680}",
            "\u{2B7F7}\u{2E569}",
            "123 + 456 = 579\n(0)",
            "123 + 456 = 579 (0)",
        ]
        .iter()
        .map(|&text| text.to_owned())
        .collect();
        for len in [15, 16, 17, 31, 32, 33, 63, 64, 65, 255, 256, 257, 258, 513] {
            let base = "a".repeat(len);
            samples.push(base.clone());
            samples.push(format!("{}  ", &base[2..]));
            samples.push(format!("{} \n", &base[2..]));
            samples.push(format!("{} ", &base[1..]));
        }
        for tail in ["\u{E4}", "  b", " \nb", "\u{202E}"] {
            samples.push("a".repeat(256) + tail);
        }
        samples.push("a".repeat(257) + "\u{E4}");
        samples.push("a".repeat(513) + " \u{6771}\u{4EAC}");

        let options = [OPTIONS, OPTIONS.with_diagnostic(true)];
        for preset in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
            let mut policies: Vec<(&str, Policy)> = repertoires
                .iter()
                .map(|&(name, packs)| (name, field(preset, packs)))
                .collect();
            policies.push((
                "unrestricted",
                PolicyBuilder::new(Edition::U18_0_2026)
                    .preset(preset)
                    .repertoire(Repertoire::unrestricted())
                    .build()
                    .unwrap(),
            ));
            for (name, policy) in &policies {
                for text in &samples {
                    for options in &options {
                        let context = format!("{preset}/{name}/{text:?}");
                        assert_same_as_full_path(policy, text, options, &context);
                    }
                }
            }
        }
    }

    #[test]
    fn the_fast_path_gives_the_full_path_result_under_limits_and_output_caps() {
        let limits = [
            (Unit::Bytes, Some(2), Some(20)),
            (Unit::Scalars, Some(2), Some(10)),
            (Unit::Utf16Units, None, Some(12)),
            (Unit::Graphemes, Some(2), Some(10)),
        ];
        let options = Options::for_max_input(1024).with_diagnostic(true);
        for preset in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
            for repertoire in [
                Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1)),
                Repertoire::packs(multilingual()),
                Repertoire::unrestricted(),
            ] {
                let policy = limits
                    .iter()
                    .fold(
                        PolicyBuilder::new(Edition::U18_0_2026)
                            .preset(preset)
                            .repertoire(repertoire),
                        |builder, &(unit, min, max)| builder.limit(unit, LimitBounds { min, max }),
                    )
                    .build()
                    .unwrap();
                for text in [
                    "",
                    "a",
                    "ab",
                    "abcdefghij",
                    "abcdefghijk",
                    "\u{E4}\u{F6}\u{E5}\u{E4}\u{F6}\u{E5}\u{E4}\u{F6}\u{E5}\u{E4}",
                    "\u{1DF96}\u{1DF96}\u{1DF96}\u{1DF96}\u{1DF96}\u{1DF96}\u{1DF96}",
                    "\u{6771}\u{4EAC}\u{6771}\u{4EAC}\u{6771}\u{4EAC}",
                    "e\u{0301}e\u{0301}",
                    "ab ",
                ] {
                    for output in [0u64, 1, 2, 10, 1024] {
                        let capped = options.with_output_bytes(output);
                        let context = format!("{preset}/output={output}/{text:?}");
                        assert_same_as_full_path(&policy, text, &capped, &context);
                    }
                }
            }
        }
    }

    #[test]
    fn skipping_the_output_check_after_nfc_gives_the_full_path_result() {
        let options = OPTIONS.with_diagnostic(true);
        for &edition in Edition::installed() {
            // Every marked spelling of every pack.
            for &pack in PackId::ALL {
                for preset in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
                    let policy = PolicyBuilder::new(edition)
                        .preset(preset)
                        .repertoire(Repertoire::packs(PackSet::single(pack)))
                        .build()
                        .unwrap();
                    for spelling in pack.marked_spellings(edition) {
                        for text in [
                            spelling.clone(),
                            format!("prefix {spelling} suffix"),
                            format!("{spelling}\u{3000}\u{3007}"),
                        ] {
                            let context = format!("{edition}/{preset}/{pack}/{text:?}");
                            assert_same_as_full_path(&policy, &text, &options, &context);
                        }
                    }
                }
            }
            // Hangul L+V, L+V+T, LV+T and the contextual triggers.
            for preset in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
                let policy = PolicyBuilder::new(edition)
                    .preset(preset)
                    .repertoire(Repertoire::packs(multilingual()))
                    .build()
                    .unwrap();
                for text in [
                    "\u{1100}\u{1161}",
                    "\u{1100}\u{1161}\u{11A8}",
                    "\u{AC00}\u{11A8}",
                    "e\u{0301} \u{1100}\u{1161}\u{3000}\u{6771}\u{4EAC}",
                    "\u{3000}\u{1100}\u{1161}e\u{0301}",
                    "e\u{0301}\u{200B}x",
                    "e\u{0301}\u{200C}x",
                    "e\u{0301}\u{200D}x",
                    "e\u{0301}\u{00AD}x",
                    "e\u{0301}\u{2060}x",
                    "e\u{0301}\u{FEFF}x",
                    "e\u{0301}\u{1680}x",
                    "a\u{0303}\u{200B}\u{0E01}",
                ] {
                    let context = format!("{edition}/{preset}/multi/{text:?}");
                    assert_same_as_full_path(&policy, text, &options, &context);
                }
            }
        }

        // Before NFC, U+0303 has Thai in its Script_Extensions, so the ZWSP before U+0E01 is
        // exempt. After NFC, U+00E3 does not, so invisibles@1 refuses the ZWSP on the output.
        let witness = "a\u{0303}\u{200B}\u{0E01}";
        let custom = policy(&[
            (RuleId::PASTE_DEBRIS_V1, Action::Repair),
            (RuleId::NON_NFC_V1, Action::Repair),
            (RuleId::INVISIBLES_V1, Action::Reject),
        ]);
        let refused = refuse(&custom, witness, &options);
        assert_eq!(refused.at(), CheckPoint::Output);
        assert_eq!(
            witnesses(&refused),
            ["invisibles@1 E[3,6)", "paste-debris@1 conflict E[3,6)"]
        );
        let multi = field(PresetId::PROSE_V1, multilingual());
        refuse(&multi, witness, &options);
    }

    /// Every storage cap gives the complete result or the storage capacity error, never a
    /// partial result, and a larger cap never turns a result back into an error.
    #[test]
    fn storage_caps_give_the_complete_result_or_the_capacity_error() {
        let prose_latin = field(PresetId::PROSE_V1, PackSet::single(PackId::LATIN_TEXT_V1));
        let label_multi = field(PresetId::LABEL_V1, multilingual());
        let prose_open = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        let long = "a".repeat(300);
        let bidi = "a".repeat(260) + "\u{202E}";
        let cases: &[(&Policy, &str)] = &[
            (&prose_latin, ""),
            (&prose_latin, "Plain ASCII field with no repairs."),
            (&prose_latin, &long),
            (&prose_latin, "Hyv\u{E4}\u{E4} p\u{E4}iv\u{E4}\u{E4}!"),
            (&prose_latin, "a\u{00A0}\u{200B}b\r"),
            (&prose_latin, &bidi),
            (&prose_latin, "a \u{0301}\nb \u{0301}"),
            (
                &label_multi,
                "\u{039A}\u{03B1}\u{03BB}\u{03B7} Helsinki \u{6771}\u{4EAC}",
            ),
            (&label_multi, " leading"),
            (&label_multi, "double  space"),
            (&prose_open, "\u{6771}\u{4EAC} Helsinki\n"),
            (
                &prose_open,
                "\u{0633}\u{0644}\u{0627}\u{0645} \u{0928}\u{092E}\u{0938}\u{094D}\u{0924}\u{0947}",
            ),
        ];
        for (index, &(policy, text)) in cases.iter().enumerate() {
            let units: Vec<u16> = text.encode_utf16().collect();
            for input in [
                Input::str(text),
                Input::utf8_bytes(text.as_bytes()),
                Input::utf16_units(&units),
            ] {
                let full = policy.admit(input, &OPTIONS).unwrap();
                let at = |storage: u64| policy.admit(input, &OPTIONS.with_storage_bytes(storage));
                let (mut low, mut high) = (0u64, OPTIONS.storage_bytes());
                while low < high {
                    let middle = low + (high - low) / 2;
                    if at(middle).is_ok() {
                        high = middle;
                    } else {
                        low = middle + 1;
                    }
                }
                let mut caps: Vec<u64> = (0..20).map(|shift| 1u64 << shift).collect();
                caps.extend([0, low.saturating_sub(1), low, low + 1]);
                for storage in caps {
                    match at(storage) {
                        Ok(admission) => {
                            assert!(storage >= low, "case {index}: result below {low}");
                            assert_eq!(admission, full, "case {index}: storage={storage}");
                        }
                        Err(error) => {
                            assert!(storage < low, "case {index}: error above {low}");
                            assert_eq!(
                                error,
                                OperationError::Capacity {
                                    resource: crate::Resource::Storage,
                                    limit: storage,
                                },
                                "case {index}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_clean_singleton_passes_unchanged_on_the_full_path() {
        let prose = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        let label = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::LABEL_V1)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        let options = Options::for_max_input(1024);
        let tables = Edition::U18_0_2026.tables();
        let (mut latin, mut union) = (0usize, 0usize);
        for scalar in (0..=0x10FFFF).filter_map(char::from_u32) {
            let row = crate::fast_path::singleton_clean_row(tables, scalar);
            let is_latin = crate::fast_path::latin_clean_contains(tables, scalar);
            assert_eq!(is_latin, (row & 8) != 0, "latin mismatch for {scalar:?}");
            latin += usize::from(is_latin);
            if row == 0 {
                continue;
            }
            union += 1;
            let wrapped = format!(".{scalar}.");
            for policy in [&prose, &label] {
                if scalar == '\n' && std::ptr::eq(policy, &label) {
                    continue;
                }
                // label@1 repairs the Latin ligatures, so its fast path leaves at them.
                if std::ptr::eq(policy, &label)
                    && crate::fast_path::is_latin_ligature(tables, scalar)
                {
                    let full = admit_with_modes(policy, Input::str(&wrapped), &options, FULL_PATH);
                    let fast = admit_with_modes(policy, Input::str(&wrapped), &options, Modes::ALL);
                    assert!(matches!(&full, Ok(Admission::Pass(a)) if a.repairs().len() == 1));
                    assert_eq!(fast, full, "{scalar:?}");
                    continue;
                }
                match admit_with_modes(policy, Input::str(&wrapped), &options, FULL_PATH) {
                    Ok(Admission::Pass(accepted)) => {
                        assert_eq!(accepted.as_str(), wrapped);
                        assert!(accepted.repairs().is_empty());
                    }
                    other => panic!("clean singleton {scalar:?}: {other:?}"),
                }
            }
        }
        assert_eq!(latin, 1402);
        assert_eq!(union, 36546);
    }
}
