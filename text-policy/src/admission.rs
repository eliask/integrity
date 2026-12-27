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

use crate::accounting::Accounting;
use crate::coordinates::range_of;
use crate::execution::StorageAccount;
use crate::ingress::{IngressDecode, decode_ingress};
use crate::location::{IngressMap, Loc};
use crate::matchers::Start;
use crate::{
    ConflictCause, Counts, Edition, EncodingErrorKind, Exhaustion, Input, Location, MatchKind,
    Offset, OffsetUnit, OperationError, Options, Policy, RepairLedger, RuleId, SourceEncoding,
    SourceId, SourceInfo, Span, Spans, Unit,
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
    pub(crate) const fn new(
        text: Cow<'a, str>,
        counts: Counts,
        repairs: RepairLedger,
        ingress: IngressInfo,
    ) -> Self {
        Self {
            text,
            counts,
            repairs,
            ingress,
        }
    }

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

    pub(crate) const fn from_parts(
        encoding: SourceEncoding,
        offset_unit: OffsetUnit,
        consumed_signature: Option<Span>,
    ) -> Self {
        Self {
            encoding,
            offset_unit,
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

pub(crate) const SUBJECTS: usize = 1 + RuleId::ALL.len() + 1 + 2 * Unit::ALL.len();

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
    pub(crate) const ORDER: [Self; SUBJECTS] = {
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
    pub(crate) const fn position(self) -> usize {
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
    pub(crate) const fn new(at: CheckPoint, text: String) -> Self {
        Self { at, text }
    }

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
}

impl Modes {
    pub(crate) const ALL: Self = Self { fast_path: true };
}

#[cfg(any(all(test, feature = "edition-u18"), feature = "unstable-fuzz-oracle"))]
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
    // Fast whole-clean path for UTF-8 byte inputs: fold UTF-8 validation directly into the SIMD
    // ASCII / certified 0xC3 Latin-1 scanner before falling back to `decode_ingress`.
    if modes.fast_path
        && let Input::Utf8Bytes(raw) = input
    {
        let plan = policy.plan();
        let certs = &plan.skim.certs;
        if certs.ascii_label || certs.ascii_prose {
            let mut dec = crate::stream::StreamDecoder::utf8(ingress_config.bom);
            if let Some(body) = dec.resolve_bom_slice_utf8(raw) {
                let total_bytes = u64::try_from(body.len()).unwrap_or(u64::MAX);
                let max_bytes_ok = plan
                    .max_limits
                    .get(Unit::Bytes as usize)
                    .copied()
                    .flatten()
                    .is_none_or(|max| total_bytes <= max);
                let allow_lf = certs.ascii_prose && !certs.reject_lf;
                let allow_tab = certs.ascii_source;
                let allow_latin1 = certs.latin1_c3;
                let rej_dd = certs.reject_double_space;
                let rej_sl = certs.reject_space_lf;
                let rej_outer = certs.reject_outer_ws;
                let edge_bad = (rej_outer
                    && (matches!(body.first(), Some(b' ' | b'\n' | b'\t'))
                        || matches!(body.last(), Some(b' ' | b'\n' | b'\t'))))
                    || (rej_sl && matches!(body.last(), Some(b' ' | b'\t')));
                if max_bytes_ok && !edge_bad {
                    let (full_str, sp) = crate::simd::scan_ascii_span_or_full_str(
                        body,
                        allow_lf,
                        allow_tab,
                        allow_latin1,
                        rej_dd,
                        rej_sl,
                        false,
                    );
                    if let Some(validated) = full_str
                        && sp.consumed == body.len()
                        && (!certs.reject_blank || sp.has_non_ws)
                    {
                        let vals = [total_bytes, sp.scalars, sp.scalars, sp.scalars];
                        let mut limits_ok = true;
                        for (idx, &val) in vals.iter().enumerate() {
                            if plan
                                .max_limits
                                .get(idx)
                                .copied()
                                .flatten()
                                .is_some_and(|max| val > max)
                                || plan
                                    .min_limits
                                    .get(idx)
                                    .copied()
                                    .flatten()
                                    .is_some_and(|min| val < min)
                            {
                                limits_ok = false;
                                break;
                            }
                        }
                        let sig = dec
                            .consumed_signature()
                            .and_then(|r| Span::new(ORIGINAL_SOURCE, r.start, r.end));
                        if limits_ok {
                            crate::accounting::require_output_bytes(
                                total_bytes,
                                options.output_bytes(),
                            )
                            .map_err(|ex| options.error(ex))?;
                            let s = usize::try_from(sp.scalars).unwrap_or(usize::MAX);
                            return Ok((
                                Admission::Pass(Accepted::new(
                                    Cow::Borrowed(validated),
                                    Counts {
                                        bytes: body.len(),
                                        scalars: s,
                                        utf16_units: s,
                                        graphemes: s,
                                        unicode_version: plan.edition.unicode_version(),
                                    },
                                    RepairLedger::default(),
                                    IngressInfo::of(input, sig),
                                )),
                                Vec::new(),
                            ));
                        }
                    }
                    if let Some(body_str) = full_str
                        && sp.consumed > 0
                        && sp.consumed < body.len()
                        && let Ok(decoded_len) = Offset::try_from(body_str.len())
                    {
                        let orig_info = input.source_info(ORIGINAL_SOURCE);
                        let dec_info = SourceInfo::new(
                            DECODED_SOURCE,
                            SourceEncoding::Utf8,
                            OffsetUnit::Bytes,
                        );
                        let sig = dec
                            .consumed_signature()
                            .and_then(|r| Span::new(ORIGINAL_SOURCE, r.start, r.end));
                        let text_start = sig.map_or(0, |s| s.end());
                        if let Some(ingress_map) = IngressMap::utf8_with_signature(
                            orig_info,
                            dec_info,
                            decoded_len,
                            text_start,
                        ) {
                            let start = if sig.is_some() {
                                Start::Later
                            } else {
                                Start::Input
                            };
                            let ingress = IngressInfo::of(input, sig);
                            return match crate::stream::admit::run_whole(
                                policy,
                                ingress,
                                Cow::Borrowed(body_str),
                                ingress_map,
                                start,
                                options,
                                modes.fast_path,
                                witnesses,
                                &mut acct,
                            ) {
                                Ok(res) => Ok(res),
                                Err(ex) => Err(options.error(ex)),
                            };
                        }
                    }
                }
            }
        }
    }
    let decoded = match decode_ingress(
        input,
        ingress_config,
        ORIGINAL_SOURCE,
        DECODED_SOURCE,
        options.output_bytes(),
        &mut acct,
    ) {
        IngressDecode::Decoded(decoded) => decoded,
        IngressDecode::InvalidEncoding(failure, signature) => {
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
    match crate::stream::admit::run_whole(
        policy,
        ingress,
        decoded,
        ingress_map,
        start,
        options,
        modes.fast_path,
        witnesses,
        &mut acct,
    ) {
        Ok(res) => Ok(res),
        Err(ex) => Err(options.error(ex)),
    }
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
pub(crate) struct Violations {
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
    pub(crate) fn new(at: CheckPoint, limit: usize) -> Self {
        Self {
            at,
            limit,
            kept: BinaryHeap::new(),
            counts: [0; SUBJECTS],
            found: 0,
            all: (limit == usize::MAX).then(Vec::new),
        }
    }

    pub(crate) fn take_out(&mut self) -> Self {
        std::mem::replace(self, Self::new(self.at, self.limit))
    }

    pub(crate) const fn found(&self) -> bool {
        self.found > 0
    }

    /// True iff no further violation starting at or after original byte `orig_start` can enter
    /// `kept` (and `all` is not being collected).
    #[inline]
    pub(crate) fn is_saturated_after(&self, orig_start: u64) -> bool {
        self.all.is_none()
            && self.kept.len() >= self.limit
            && self
                .kept
                .peek()
                .is_some_and(|last| !last.key.whole_field && last.key.start < orig_start)
    }

    #[inline]
    pub(crate) fn record_bulk(&mut self, subject: Subject, count: u64) {
        if count == 0 {
            return;
        }
        if let Some(slot) = self.counts.get_mut(subject.position()) {
            *slot = slot.saturating_add(count);
        }
        self.found = self.found.saturating_add(count);
    }

    pub(crate) fn push(&mut self, reason: Reason, location: Loc) -> Result<(), Exhaustion> {
        self.push_edited(reason, location, None)
    }

    pub(crate) fn push_edited(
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

    pub(crate) fn finish(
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

#[cfg(all(test, feature = "edition-u18"))]
pub(crate) mod surface_parity;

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
    const FULL_PATH: Modes = Modes { fast_path: false };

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
    fn admission_metadata_ids_positions_and_formatting() {
        // CheckPoint::id and Direction::id.
        assert_eq!(CheckPoint::Ingress.id(), "ingress");
        assert_eq!(CheckPoint::Candidate.id(), "candidate");
        assert_eq!(CheckPoint::Output.id(), "output");
        assert_eq!(Direction::Min.id(), "min");
        assert_eq!(Direction::Max.id(), "max");

        // unit_words singular and plural.
        assert_eq!(unit_words(Unit::Bytes, 1), "byte");
        assert_eq!(unit_words(Unit::Bytes, 2), "bytes");
        assert_eq!(unit_words(Unit::Scalars, 1), "scalar");
        assert_eq!(unit_words(Unit::Utf16Units, 1), "UTF-16 unit");
        assert_eq!(unit_words(Unit::Graphemes, 2), "grapheme clusters");

        // Subject::id and Subject::position bijection across Subject::ORDER.
        assert_eq!(Subject::Encoding.id(), "encoding");
        assert_eq!(Subject::Rule(RuleId::CR_V1).id(), "rule");
        assert_eq!(Subject::Repertoire.id(), "repertoire");
        assert_eq!(
            Subject::Limit {
                unit: Unit::Bytes,
                direction: Direction::Max
            }
            .id(),
            "limit"
        );
        for (idx, &subj) in Subject::ORDER.iter().enumerate() {
            assert_eq!(subj.position(), idx, "{subj:?}");
        }

        // Reason::id, Reason::kind, DescribedReason Debug/Display.
        let inv = Reason::InvalidEncoding(EncodingErrorKind::InvalidUtf8);
        assert_eq!(inv.id(), "invalid_encoding");
        assert_eq!(inv.kind(), None);
        let rule_reason = Reason::Rule {
            id: RuleId::CR_V1,
            kind: MatchKind::Cr,
        };
        assert_eq!(rule_reason.id(), "rule");
        assert_eq!(rule_reason.kind(), Some(MatchKind::Cr));
        let desc = rule_reason.describe(Edition::U18_0_2026);
        assert!(!format!("{desc:?}").is_empty());
        assert!(!format!("{desc}").is_empty());

        // Refused::total, is_truncated, counts, Violation Debug, IngressInfo Debug/signature.
        let policy = PolicyBuilder::new(Edition::U18_0_2026)
            .action(RuleId::INVISIBLES_V1, Action::Reject)
            .bom(crate::BomMode::StripEncodedSignature)
            .build()
            .unwrap();
        let mut raw = vec![0xEF, 0xBB, 0xBF];
        raw.extend_from_slice("\u{200B}a".repeat(WITNESSES + 5).as_bytes());
        let refused = match policy
            .admit(Input::Utf8Bytes(&raw), &Options::for_max_input(512))
            .unwrap()
        {
            Admission::Refuse(r) => r,
            Admission::Pass(_) => panic!("expected refusal"),
        };
        assert_eq!(refused.total(), (WITNESSES + 5) as u64);
        assert!(refused.is_truncated());
        assert_eq!(refused.ingress().consumed_signature(), Some(0..3));
        assert!(format!("{:?}", refused.ingress()).contains("consumed_signature"));
        assert!(!format!("{:?}", refused.violations()[0]).is_empty());
        let counts: Vec<_> = refused.counts().collect();
        assert_eq!(
            counts,
            vec![(Subject::Rule(RuleId::INVISIBLES_V1), (WITNESSES + 5) as u64)]
        );

        // Accepted::into_cow and try_cow_into_owned.
        let accepted = match policy
            .admit(Input::Str("hello"), &Options::for_max_input(64))
            .unwrap()
        {
            Admission::Pass(a) => a,
            Admission::Refuse(_) => panic!("expected pass"),
        };
        assert_eq!(accepted.into_cow().as_ref(), "hello");
        assert_eq!(
            try_cow_into_owned(Cow::Borrowed("abc")).unwrap().as_ref(),
            "abc"
        );
        assert_eq!(
            try_cow_into_owned(Cow::Owned("xyz".to_owned()))
                .unwrap()
                .as_ref(),
            "xyz"
        );

        // Keyed ordering compares by key only.
        let v = refused.violations()[0].clone();
        let k1 = Keyed {
            key: Key {
                whole_field: false,
                start: 1,
                end: 2,
                position: 0,
                found: 0,
            },
            violation: v.clone(),
        };
        let k2 = Keyed {
            key: k1.key,
            violation: v.clone(),
        };
        let k3 = Keyed {
            key: Key {
                whole_field: false,
                start: 2,
                end: 3,
                position: 0,
                found: 0,
            },
            violation: v,
        };
        assert!(k1 == k2);
        assert!(k1 != k3);
        assert_eq!(k1.partial_cmp(&k3), Some(Ordering::Less));
    }
}
