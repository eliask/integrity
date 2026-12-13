#![forbid(unsafe_code)]

//! Metered Unicode normalization, grapheme segmentation and property lookups.

pub mod emoji;
mod generated_properties;
pub mod grapheme;
pub mod normalization;

pub use generated_properties::{
    CLASS_BIDI_CONTROL, CLASS_CANCEL_TAG, CLASS_CC, CLASS_CF, CLASS_CN, CLASS_CO,
    CLASS_DEFAULT_IGNORABLE_CODE_POINT, CLASS_JOIN_CONTROL, CLASS_LANGUAGE_TAG,
    CLASS_NONCHARACTER_CODE_POINT, CLASS_TAG_PAYLOAD, CLASS_VARIATION_SELECTOR, CLASS_WHITE_SPACE,
};

use generated_properties::{FLAG_IDS, JOINING_TYPE, LETTER_SCRIPTS, MARKS, SCALAR_CLASSES};

/// Unicode Character Database release used by the generated tables.
pub const UNICODE_VERSION: &str = "18.0.0";
/// Unicode Emoji release used by the generated tables.
pub const EMOJI_VERSION: &str = "18.0";
/// CLDR release used for flag tag identifiers.
pub const CLDR_VERSION: &str = "49";

/// Caller-supplied accounting for Unicode processing.
pub trait Accounting {
    type Error;

    fn charge(&mut self, steps: usize) -> Result<(), Self::Error>;
    fn record_reads(&mut self, units: usize);
    fn next_char_index(
        &mut self,
        chars: &mut std::str::CharIndices<'_>,
    ) -> Result<Option<(usize, char)>, Self::Error>;
    fn next_entry<'a, T>(
        &mut self,
        entries: &mut std::slice::Iter<'a, T>,
    ) -> Result<Option<&'a T>, Self::Error>;
}

/// Return the available general category and binary property flags.
pub fn scalar_classes(scalar: char) -> u16 {
    range_value(SCALAR_CLASSES, scalar)
}

pub fn is_mark(scalar: char) -> bool {
    range_value(MARKS, scalar)
}

/// Effective scripts for a letter, excluding Common and Inherited.
/// Nonletters return `None`. A Common or Inherited letter can have an empty set.
pub fn letter_scripts(scalar: char) -> Option<[u64; 3]> {
    range_value(LETTER_SCRIPTS, scalar)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum JoiningType {
    #[default]
    NonJoining,
    JoinCausing,
    Dual,
    Left,
    Right,
    Transparent,
}

pub fn joining_type(scalar: char) -> JoiningType {
    range_value(JOINING_TYPE, scalar)
}

pub fn is_flag_id(id: &str) -> bool {
    FLAG_IDS.binary_search(&id).is_ok()
}

pub fn range_value<T: Copy + Default>(table: &[(u32, u32, T)], scalar: char) -> T {
    let cp = u32::from(scalar);
    let next = table.partition_point(|&(start, _, _)| start <= cp);
    next.checked_sub(1)
        .and_then(|i| table.get(i))
        .filter(|&&(_, end, _)| cp <= end)
        .map_or_else(T::default, |&(_, _, value)| value)
}
