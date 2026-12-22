//! An owned copy of a violation's location or a repair's source, so a test can write the one it
//! expects as a value: the library's views borrow a disjoint location's ranges from the result.
#![allow(dead_code)]

use std::ops::Range;

use text_policy::{Attribution, Location};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Exact(Range<usize>),
    Disjoint(Vec<Range<usize>>),
    Covering(Range<usize>),
    WholeField,
}

impl Place {
    pub fn location(location: Location<'_>) -> Self {
        match location {
            Location::Exact(range) => Self::Exact(range),
            Location::Disjoint(spans) => Self::Disjoint(spans.iter().collect()),
            Location::Covering(range) => Self::Covering(range),
            Location::WholeField => Self::WholeField,
        }
    }

    /// A repair's source, which is never the whole field.
    pub fn source(source: Attribution<'_>) -> Self {
        match source {
            Attribution::Exact(range) => Self::Exact(range),
            Attribution::Disjoint(spans) => Self::Disjoint(spans.iter().collect()),
            Attribution::Covering(range) => Self::Covering(range),
        }
    }
}
