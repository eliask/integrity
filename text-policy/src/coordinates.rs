//! The public coordinate views: half-open ranges in one declared coordinate space, and borrowed
//! lists of disjoint ranges. Every range a result returns says in its documentation which space
//! it counts: the original input's units (bytes, or UTF-16 code units for native UTF-16 input),
//! the UTF-8 bytes of a repair pass's input, or the UTF-8 bytes of the accepted text.

use std::fmt;
use std::ops::Range;

use crate::location::Span;

/// A span's offsets as a range. Offsets never exceed the 32-bit input and output ceilings, so
/// they fit in `usize` on every supported target.
pub(crate) fn range_of(span: Span) -> Range<usize> {
    to_usize(span.start())..to_usize(span.end())
}

fn to_usize(offset: u64) -> usize {
    usize::try_from(offset).unwrap_or(usize::MAX)
}

fn pair_range(&(start, end): &(u32, u32)) -> Range<usize> {
    start as usize..end as usize
}

/// Two or more ordered ranges, each ending before the next starts with a gap between them,
/// borrowed from the result that owns them. Iterating allocates nothing; collect them to keep
/// them.
#[derive(Clone, Copy)]
pub struct Spans<'a>(Repr<'a>);

/// A repair ledger keeps its disjoint sources as 32-bit pairs; a refusal keeps each disjoint
/// location's spans with the violation.
#[derive(Clone, Copy)]
enum Repr<'a> {
    Pairs(&'a [(u32, u32)]),
    Spans(&'a [Span]),
}

impl<'a> Spans<'a> {
    pub(crate) const fn from_pairs(pairs: &'a [(u32, u32)]) -> Self {
        Self(Repr::Pairs(pairs))
    }

    pub(crate) const fn from_spans(spans: &'a [Span]) -> Self {
        Self(Repr::Spans(spans))
    }

    /// The ranges in order.
    pub fn iter(&self) -> SpansIter<'a> {
        SpansIter(self.0)
    }

    /// The smallest range covering every range: from the first start to the last end.
    pub fn covering(&self) -> Range<usize> {
        let mut ranges = self.iter();
        let first = ranges.next().unwrap_or(0..0);
        let end = ranges.next_back().map_or(first.end, |last| last.end);
        first.start..end
    }
}

impl PartialEq for Spans<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl Eq for Spans<'_> {}

impl fmt::Debug for Spans<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_list().entries(self.iter()).finish()
    }
}

impl<'a> IntoIterator for Spans<'a> {
    type Item = Range<usize>;
    type IntoIter = SpansIter<'a>;

    fn into_iter(self) -> SpansIter<'a> {
        self.iter()
    }
}

/// The ranges of [`Spans`], in order.
#[derive(Clone)]
pub struct SpansIter<'a>(Repr<'a>);

impl Iterator for SpansIter<'_> {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Range<usize>> {
        match &mut self.0 {
            Repr::Pairs(pairs) => {
                let (first, rest) = pairs.split_first()?;
                *pairs = rest;
                Some(pair_range(first))
            }
            Repr::Spans(spans) => {
                let (first, rest) = spans.split_first()?;
                *spans = rest;
                Some(range_of(*first))
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = match self.0 {
            Repr::Pairs(pairs) => pairs.len(),
            Repr::Spans(spans) => spans.len(),
        };
        (len, Some(len))
    }
}

impl DoubleEndedIterator for SpansIter<'_> {
    fn next_back(&mut self) -> Option<Range<usize>> {
        match &mut self.0 {
            Repr::Pairs(pairs) => {
                let (last, rest) = pairs.split_last()?;
                *pairs = rest;
                Some(pair_range(last))
            }
            Repr::Spans(spans) => {
                let (last, rest) = spans.split_last()?;
                *spans = rest;
                Some(range_of(*last))
            }
        }
    }
}

impl ExactSizeIterator for SpansIter<'_> {}

impl fmt::Debug for SpansIter<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_list().entries(self.clone()).finish()
    }
}

/// Where a repair's replaced text came from in the original input, in the original input's
/// units: bytes, or UTF-16 code units for native UTF-16 input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attribution<'a> {
    /// One range, established exactly.
    Exact(Range<usize>),
    /// Two or more exact ranges with gaps between them: the replaced text joins pieces of the
    /// original that an earlier repair brought together.
    Disjoint(Spans<'a>),
    /// A conservative range covering everything that may have contributed, where an earlier
    /// repair's replacement and later text cannot be told apart byte for byte.
    Covering(Range<usize>),
}

/// Where a violation is in the original input, in the original input's units: bytes, or UTF-16
/// code units for native UTF-16 input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Location<'a> {
    /// One range, established exactly.
    Exact(Range<usize>),
    /// Two to [`MAX_LOCATION_SPANS`](crate::MAX_LOCATION_SPANS) exact ranges with gaps between
    /// them.
    Disjoint(Spans<'a>),
    /// A conservative range covering everything that may have contributed.
    Covering(Range<usize>),
    /// The whole field, as for a length limit.
    WholeField,
}
