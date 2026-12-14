use std::borrow::Cow;

use text_policy::{Classes, FindingKind};

#[path = "generated_names.rs"]
mod generated_names;

use generated_names::SCALAR_NAME_PREFIXES;
#[cfg(feature = "scalar-names")]
use generated_names::SCALAR_NAMES;

pub(super) fn opt_name(scalar: char) -> Option<Cow<'static, str>> {
    let cp = u32::from(scalar);
    let next = SCALAR_NAME_PREFIXES.partition_point(|&(start, _, _)| start <= cp);
    if let Some(&(_, end, prefix)) = next
        .checked_sub(1)
        .and_then(|i| SCALAR_NAME_PREFIXES.get(i))
        && cp <= end
    {
        return Some(Cow::Owned(format!("{prefix}{cp:04X}")));
    }
    if (0xAC00..=0xD7A3).contains(&cp) {
        return Some(Cow::Owned(hangul_name(cp)));
    }
    #[cfg(feature = "scalar-names")]
    {
        SCALAR_NAMES
            .binary_search_by_key(&cp, |&(value, _)| value)
            .ok()
            .and_then(|index| SCALAR_NAMES.get(index))
            .map(|&(_, name)| Cow::Borrowed(name))
    }
    #[cfg(not(feature = "scalar-names"))]
    {
        None
    }
}

pub(super) fn name(scalar: char) -> Cow<'static, str> {
    opt_name(scalar).unwrap_or_else(|| {
        Cow::Borrowed(
            FindingKind::Scalar {
                scalar,
                classes: Classes::of(scalar),
            }
            .name(),
        )
    })
}

// Unicode 18, section 3.12, Hangul Syllable Name Generation.
#[allow(clippy::indexing_slicing)] // The syllable range bounds all three indices.
fn hangul_name(cp: u32) -> String {
    const LEAD: [&str; 19] = [
        "G", "GG", "N", "D", "DD", "R", "M", "B", "BB", "S", "SS", "", "J", "JJ", "C", "K", "T",
        "P", "H",
    ];
    const VOWEL: [&str; 21] = [
        "A", "AE", "YA", "YAE", "EO", "E", "YEO", "YE", "O", "WA", "WAE", "OE", "YO", "U", "WEO",
        "WE", "WI", "YU", "EU", "YI", "I",
    ];
    const TRAIL: [&str; 28] = [
        "", "G", "GG", "GS", "N", "NJ", "NH", "D", "L", "LG", "LM", "LB", "LS", "LT", "LP", "LH",
        "M", "B", "BS", "S", "SS", "NG", "J", "C", "K", "T", "P", "H",
    ];
    let syllable = (cp - 0xAC00) as usize;
    let lead = LEAD[syllable / (21 * 28)];
    let vowel = VOWEL[syllable / 28 % 21];
    let trail = TRAIL[syllable % 28];
    format!("HANGUL SYLLABLE {lead}{vowel}{trail}")
}
