use std::cmp::Ordering;
use std::fmt;

use crate::Edition;
use crate::editions::PolicyTables;
use crate::ids::{IndexSet, index_set_words};
use crate::matchers::context::{CJK_PUNCTUATION, is_fullwidth_ascii};
use crate::matchers::{Emit, Event};
#[cfg(any(
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text"
))]
use crate::range_value;
use crate::{BuildError, Exhaustion, MatchKind, UnknownId};

const IDEOGRAPHIC_SPACE: char = '\u{3000}';

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum PackIdInner {
    CyrillicTextV1,
    EastAsianTextV1,
    GreekTextV1,
    LatinTextV1,
}

/// Opaque versioned handle identifying a writing-system repertoire pack.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct PackId(PackIdInner);

impl PackId {
    pub const LATIN_TEXT_V1: Self = Self(PackIdInner::LatinTextV1);
    pub const GREEK_TEXT_V1: Self = Self(PackIdInner::GreekTextV1);
    pub const CYRILLIC_TEXT_V1: Self = Self(PackIdInner::CyrillicTextV1);
    pub const EAST_ASIAN_TEXT_V1: Self = Self(PackIdInner::EastAsianTextV1);

    /// All catalogue packs in canonical ASCII ID order.
    pub const ALL: &'static [Self] = &[
        Self::CYRILLIC_TEXT_V1,
        Self::EAST_ASIAN_TEXT_V1,
        Self::GREEK_TEXT_V1,
        Self::LATIN_TEXT_V1,
    ];

    pub const fn as_str(&self) -> &'static str {
        match self.0 {
            PackIdInner::LatinTextV1 => "latin-text@1",
            PackIdInner::GreekTextV1 => "greek-text@1",
            PackIdInner::CyrillicTextV1 => "cyrillic-text@1",
            PackIdInner::EastAsianTextV1 => "east-asian-text@1",
        }
    }

    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }

    pub const fn from_id(id: &str) -> Option<Self> {
        let mut cursor = Self::ALL;
        while let [candidate, rest @ ..] = cursor {
            if crate::str_eq(candidate.as_str(), id) {
                return Some(*candidate);
            }
            cursor = rest;
        }
        None
    }

    const fn as_pack(&self) -> Pack {
        match self.0 {
            PackIdInner::LatinTextV1 => Pack::Latin,
            PackIdInner::GreekTextV1 => Pack::Greek,
            PackIdInner::CyrillicTextV1 => Pack::Cyrillic,
            PackIdInner::EastAsianTextV1 => Pack::EastAsian,
        }
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    pub(crate) fn contains(self, edition: Edition, scalar: char) -> bool {
        self.as_pack().contains(edition.tables(), scalar)
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    pub(crate) fn marked_spellings(self, edition: Edition) -> Vec<String> {
        self.as_pack().decode_marked_spellings(edition.tables())
    }
}

impl Ord for PackId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for PackId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for PackId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_tuple("PackId").field(&self.as_str()).finish()
    }
}

impl fmt::Display for PackId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for PackId {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::from_id(id).ok_or(UnknownId)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Pack {
    Latin,
    Greek,
    Cyrillic,
    EastAsian,
}

#[cfg(feature = "pack-east-asian-text")]
fn cjk_letter_contains(tables: &PolicyTables, scalar: char) -> bool {
    let cp = u32::from(scalar);
    let Some(&id) = tables.east_asian_letters_index.get((cp >> 9) as usize) else {
        return false;
    };
    let Some(page) = tables.east_asian_letters_pages.get(usize::from(id)) else {
        return false;
    };
    let Some(&byte) = page.get(((cp >> 3) & 63) as usize) else {
        return false;
    };
    (byte & (1u8 << (cp & 7))) != 0
}

#[cfg(any(
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
))]
fn mark_to_id(tables: &PolicyTables, mark: char) -> Option<u8> {
    let cp = u16::try_from(u32::from(mark)).ok()?;
    let idx = tables.marked_marks.binary_search(&cp).ok()?;
    u8::try_from(idx + 1).ok()
}

#[cfg(not(any(
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
)))]
fn mark_to_id(_tables: &PolicyTables, _mark: char) -> Option<u8> {
    None
}

impl Pack {
    fn contains_letter(self, tables: &PolicyTables, scalar: char) -> bool {
        match self {
            Self::Latin => {
                #[cfg(feature = "pack-latin-text")]
                {
                    range_value(tables.latin_letters, scalar)
                }
                #[cfg(not(feature = "pack-latin-text"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
            Self::Greek => {
                #[cfg(feature = "pack-greek-text")]
                {
                    range_value(tables.greek_letters, scalar)
                }
                #[cfg(not(feature = "pack-greek-text"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
            Self::Cyrillic => {
                #[cfg(feature = "pack-cyrillic-text")]
                {
                    range_value(tables.cyrillic_letters, scalar)
                }
                #[cfg(not(feature = "pack-cyrillic-text"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
            Self::EastAsian => {
                #[cfg(feature = "pack-east-asian-text")]
                {
                    cjk_letter_contains(tables, scalar)
                }
                #[cfg(not(feature = "pack-east-asian-text"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
        }
    }

    fn contains(self, tables: &PolicyTables, scalar: char) -> bool {
        shared(scalar)
            || (self == Self::EastAsian
                && (CJK_PUNCTUATION.contains(scalar)
                    || EAST_ASIAN_SYMBOLS.contains(scalar)
                    || is_east_asian_width_form(scalar)))
            || self.contains_letter(tables, scalar)
    }

    fn marked_keys(self, tables: &'static PolicyTables) -> &'static [u32] {
        match self {
            Self::Latin => {
                #[cfg(feature = "pack-latin-text")]
                {
                    tables.latin_marked
                }
                #[cfg(not(feature = "pack-latin-text"))]
                {
                    let _ = tables;
                    &[]
                }
            }
            Self::Greek => {
                #[cfg(feature = "pack-greek-text")]
                {
                    tables.greek_marked
                }
                #[cfg(not(feature = "pack-greek-text"))]
                {
                    let _ = tables;
                    &[]
                }
            }
            Self::Cyrillic => {
                #[cfg(feature = "pack-cyrillic-text")]
                {
                    tables.cyrillic_marked
                }
                #[cfg(not(feature = "pack-cyrillic-text"))]
                {
                    let _ = tables;
                    &[]
                }
            }
            Self::EastAsian => {
                #[cfg(feature = "pack-east-asian-text")]
                {
                    tables.east_asian_marked
                }
                #[cfg(not(feature = "pack-east-asian-text"))]
                {
                    let _ = tables;
                    &[]
                }
            }
        }
    }

    fn marked_prefix_key(self, tables: &'static PolicyTables, key: u32, pad: u32) -> (bool, bool) {
        let spellings = self.marked_keys(tables);
        let idx = spellings.partition_point(|&entry| entry < key);
        if let Some(&entry) = spellings.get(idx)
            && (entry >> pad) == (key >> pad)
        {
            (true, entry == key)
        } else {
            (false, false)
        }
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    fn decode_marked_spellings(self, tables: &'static PolicyTables) -> Vec<String> {
        self.marked_keys(tables)
            .iter()
            .map(|&key| {
                let mut s = String::new();
                if let Some(base) = char::from_u32(key >> 15) {
                    s.push(base);
                }
                for shift in [10, 5, 0] {
                    let id = ((key >> shift) & 0x1F) as usize;
                    if id == 0 {
                        break;
                    }
                    if let Some(&cp) = tables.marked_marks.get(id - 1)
                        && let Some(mark) = char::from_u32(u32::from(cp))
                    {
                        s.push(mark);
                    }
                }
                s
            })
            .collect()
    }
}

const fn str_lt_ascii(a: &str, b: &str) -> bool {
    let mut a = a.as_bytes();
    let mut b = b.as_bytes();
    while let ([fa, ra @ ..], [fb, rb @ ..]) = (a, b) {
        if *fa != *fb {
            return *fa < *fb;
        }
        a = ra;
        b = rb;
    }
    a.len() < b.len()
}

const fn is_strictly_sorted_packs(packs: &[PackId]) -> bool {
    let mut cursor = packs;
    while let [first, rest @ ..] = cursor {
        if let [second, ..] = rest
            && !str_lt_ascii(first.as_str(), second.as_str())
        {
            return false;
        }
        cursor = rest;
    }
    true
}

const _: () = {
    assert!(is_strictly_sorted_packs(PackId::ALL));
};

/// A non-empty union of pack selections in canonical ASCII ID order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct PackSet {
    mask: IndexSet<{ index_set_words(PackId::ALL.len()) }>,
}

impl From<PackId> for PackSet {
    fn from(pack: PackId) -> Self {
        Self::single(pack)
    }
}

impl PackSet {
    /// Construct a non-empty pack set, sorting and deduplicating IDs.
    pub fn new(packs: impl IntoIterator<Item = PackId>) -> Result<Self, BuildError> {
        let mut mask = IndexSet::EMPTY;
        for pack in packs {
            mask.insert(pack.index());
        }
        if mask.is_empty() {
            return Err(BuildError::EmptyPacks);
        }
        Ok(Self { mask })
    }

    pub const fn single(pack: PackId) -> Self {
        Self {
            mask: IndexSet::EMPTY.with(pack.index()),
        }
    }

    pub const fn insert(&mut self, pack: PackId) {
        self.mask.insert(pack.index());
    }

    pub const fn contains(&self, pack: PackId) -> bool {
        self.mask.contains(pack.index())
    }

    pub fn iter(&self) -> impl Iterator<Item = PackId> + '_ {
        PackId::ALL
            .iter()
            .copied()
            .filter(|&pack| self.contains(pack))
    }

    pub const fn len(&self) -> usize {
        self.mask.len()
    }

    pub const fn is_empty(&self) -> bool {
        self.mask.is_empty()
    }

    #[cfg(feature = "pack-latin-text")]
    pub(crate) fn is_latin_only(self) -> bool {
        self == Self::single(PackId::LATIN_TEXT_V1)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
enum RepertoireInner {
    Unrestricted,
    Packs(PackSet),
}

/// Explicit repertoire mode for a policy.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Repertoire(RepertoireInner);

impl Repertoire {
    pub const fn unrestricted() -> Self {
        Self(RepertoireInner::Unrestricted)
    }

    pub const fn packs(packs: PackSet) -> Self {
        Self(RepertoireInner::Packs(packs))
    }

    pub(crate) const fn is_unrestricted(&self) -> bool {
        matches!(self.0, RepertoireInner::Unrestricted)
    }

    /// Return the selected packs, or `None` when the repertoire is unrestricted.
    pub fn pack_set(&self) -> Option<&PackSet> {
        match &self.0 {
            RepertoireInner::Unrestricted => None,
            RepertoireInner::Packs(packs) => Some(packs),
        }
    }
}

impl From<PackSet> for Repertoire {
    fn from(packs: PackSet) -> Self {
        Self::packs(packs)
    }
}

pub(crate) const fn check_pack_feature(pack: PackId) -> Result<(), BuildError> {
    match pack {
        PackId::LATIN_TEXT_V1 if !cfg!(feature = "pack-latin-text") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-latin-text",
                id: pack.as_str(),
            })
        }
        PackId::GREEK_TEXT_V1 if !cfg!(feature = "pack-greek-text") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-greek-text",
                id: pack.as_str(),
            })
        }
        PackId::CYRILLIC_TEXT_V1 if !cfg!(feature = "pack-cyrillic-text") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-cyrillic-text",
                id: pack.as_str(),
            })
        }
        PackId::EAST_ASIAN_TEXT_V1 if !cfg!(feature = "pack-east-asian-text") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-east-asian-text",
                id: pack.as_str(),
            })
        }
        _ => Ok(()),
    }
}

pub(crate) fn check_repertoire_features(repertoire: &Repertoire) -> Result<(), BuildError> {
    if let Some(packs) = repertoire.pack_set() {
        for pack in packs.iter() {
            check_pack_feature(pack)?;
        }
    }
    Ok(())
}

/// What every pack admits besides its own letters: LF, ASCII space, digits, punctuation and
/// symbols, the listed quotes, dashes and ordinary symbols, and the typography `prose@1` keeps.
fn shared(scalar: char) -> bool {
    matches!(scalar, '\n' | ' '..='@' | '['..='`' | '{'..='~')
        || "‘’‚“”„«»‹›–—…¿¡·".contains(scalar)
        || ORDINARY_SYMBOLS.contains(scalar)
        || is_kept_typography(scalar)
}

/// Ordinary symbols every text pack shares, each reviewed on its own: arithmetic, publishing,
/// arrows, degrees and currency. Lookalikes and compatibility forms that NFKC folds to other
/// characters stay out: U+2212 MINUS SIGN, the primes U+2032 and U+2033, U+00B5 MICRO SIGN and
/// the superscript digits U+00B2, U+00B3 and U+00B9.
const ORDINARY_SYMBOLS: &str = "×÷±©®™¼½¾•†‡‰←→°¢£¥€§¶";

/// Symbols the East Asian pack adds to the shared ones, reviewed for Japanese labels: U+3012
/// POSTAL MARK, which starts a postal code, and U+266A EIGHTH NOTE, a common decoration.
const EAST_ASIAN_SYMBOLS: &str = "\u{3012}\u{266A}";

/// The East Asian pack's width forms: the fullwidth forms of ASCII U+FF01..=U+FF5E and the
/// halfwidth katakana and their punctuation U+FF61..=U+FF9D. The halfwidth voicing marks
/// U+FF9E and U+FF9F follow a kana that takes them.
const fn is_east_asian_width_form(scalar: char) -> bool {
    matches!(scalar, '\u{FF01}'..='\u{FF5E}' | '\u{FF61}'..='\u{FF9D}')
}

const fn is_halfwidth_voicing(scalar: char) -> bool {
    matches!(scalar, '\u{FF9E}' | '\u{FF9F}')
}

/// Whether halfwidth `base` takes `voicing`: U+FF9E (dakuten) after the halfwidth katakana for
/// u, the k, s, t and h rows, wa and wo; U+FF9F (handakuten) after the h row.
const fn takes_halfwidth_voicing(base: char, voicing: char) -> bool {
    match voicing {
        '\u{FF9E}' => matches!(
            base,
            '\u{FF73}' | '\u{FF76}'..='\u{FF84}' | '\u{FF8A}'..='\u{FF8E}' | '\u{FF9C}' | '\u{FF66}'
        ),
        '\u{FF9F}' => matches!(base, '\u{FF8A}'..='\u{FF8E}'),
        _ => false,
    }
}

const fn is_line_break(scalar: char) -> bool {
    matches!(scalar, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// The no-break and typographic spaces, the hyphens U+2010 and U+2011 and the soft hyphen,
/// which `prose@1` keeps, so a pack does not refuse correct typography such as French no-break
/// and thin spaces.
const fn is_kept_typography(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{00A0}' | '\u{00AD}' | '\u{2010}' | '\u{2011}' | '\u{202F}' | '\u{205F}'
    ) || matches!(scalar, '\u{2000}'..='\u{200A}')
}

fn cjk_neighbor(tables: &PolicyTables, scalar: char) -> bool {
    #[cfg(feature = "pack-east-asian-text")]
    {
        cjk_letter_contains(tables, scalar)
            || CJK_PUNCTUATION.contains(scalar)
            || is_fullwidth_ascii(scalar)
    }
    #[cfg(not(feature = "pack-east-asian-text"))]
    {
        let _ = (tables, scalar);
        false
    }
}

fn admitted_hangul_pair(
    edition: Edition,
    first: char,
    next: Option<(usize, char)>,
) -> Result<Option<char>, Exhaustion> {
    #[cfg(feature = "pack-east-asian-text")]
    {
        let Some((_, second)) = next else {
            return Ok(None);
        };
        Ok(edition
            .unicode()
            .compose_hangul(first, second)?
            .filter(|&ch| cjk_letter_contains(edition.tables(), ch)))
    }
    #[cfg(not(feature = "pack-east-asian-text"))]
    {
        let _ = (edition, first, next);
        Ok(None)
    }
}

fn cjk_on_right(
    edition: Edition,
    next: Option<(usize, char)>,
    chars: &std::str::CharIndices<'_>,
) -> Result<bool, Exhaustion> {
    let Some((_, scalar)) = next else {
        return Ok(false);
    };
    Ok(cjk_neighbor(edition.tables(), scalar)
        || (edition.unicode().modern_hangul_lead(scalar)
            && admitted_hangul_pair(edition, scalar, chars.clone().next())?.is_some()))
}

/// Each scalar outside the packs with the marks attached to it, each U+3000 with no CJK
/// character beside it under `east-asian-text@1`, each combining sequence with an admitted base that no
/// pack spells, from its base, and each mark without a base.
pub(crate) fn matches(
    edition: Edition,
    packs: &PackSet,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let tables = edition.tables();
    let cjk = packs.contains(PackId::EAST_ASIAN_TEXT_V1);
    let mut previous_cjk = false;
    let mut chars = text.char_indices();
    let mut next = chars.next();
    while let Some((start, scalar)) = next {
        let outside = |scalar: char| {
            Event::complete(
                start..start + scalar.len_utf8(),
                MatchKind::OutsideRepertoire { scalar },
            )
        };
        let detached = edition.unicode().is_mark(scalar);
        let space = cjk && scalar == IDEOGRAPHIC_SPACE;
        let hangul_lead = cjk && edition.unicode().modern_hangul_lead(scalar);
        if cjk && is_halfwidth_voicing(scalar) {
            // A voicing mark spells a voiced kana with the halfwidth kana before it.
            let before = text.get(..start).and_then(|head| head.chars().next_back());
            if !before.is_some_and(|base| takes_halfwidth_voicing(base, scalar)) {
                let base_start = before
                    .filter(|&base| !is_line_break(base))
                    .map_or(start, |base| start - base.len_utf8());
                let kind = if base_start == start {
                    MatchKind::InvalidMarkSequence
                } else {
                    MatchKind::UnsupportedSpelling
                };
                emit(Event::complete(base_start..start + scalar.len_utf8(), kind))?;
            }
            previous_cjk = false;
            next = chars.next();
            continue;
        }
        if !detached
            && !space
            && !hangul_lead
            && !packs.iter().any(|id| id.as_pack().contains(tables, scalar))
        {
            // The marks attached to a letter outside the packs belong to its violation.
            let mut boundaries = edition.unicode().grapheme_boundaries();
            boundaries.starts_cluster(scalar);
            next = chars.next();
            while next.is_some_and(|(_, ch)| {
                edition.unicode().is_mark(ch) && !boundaries.starts_cluster(ch)
            }) {
                next = chars.next();
            }
            let end = next.map_or(text.len(), |(at, _)| at);
            emit(Event::complete(
                start..end,
                MatchKind::OutsideRepertoire { scalar },
            ))?;
            previous_cjk = false;
            continue;
        }
        let mut invalid = detached;
        next = chars.next();
        let mut last_base = scalar;
        let mut current_cjk = cjk && cjk_neighbor(tables, scalar);
        if cjk && let Some(syllable) = admitted_hangul_pair(edition, scalar, next)? {
            last_base = syllable;
            current_cjk = true;
            next = chars.next();
            if hangul_lead && let Some(syllable) = admitted_hangul_pair(edition, syllable, next)? {
                last_base = syllable;
                next = chars.next();
            }
        } else if hangul_lead {
            emit(outside(scalar))?;
            previous_cjk = false;
            continue;
        }
        if space && !previous_cjk && !cjk_on_right(edition, next, &chars)? {
            emit(Event::complete(
                start..start + scalar.len_utf8(),
                MatchKind::IdeographicSpaceContext,
            ))?;
            previous_cjk = false;
            continue;
        }
        if !detached && !next.is_some_and(|(_, ch)| edition.unicode().is_mark(ch)) {
            previous_cjk = current_cjk;
            continue;
        }

        let mut base_key =
            (last_base == scalar && u32::from(scalar) < (1 << 14)).then(|| u32::from(scalar) << 15);
        let mut mark_count = 0u32;
        let mut boundaries = edition.unicode().grapheme_boundaries();
        boundaries.starts_cluster(last_base);
        let mut accepted = !detached;
        while let Some((_, mark)) =
            next.filter(|&(_, ch)| edition.unicode().is_mark(ch) && !boundaries.starts_cluster(ch))
        {
            if !invalid {
                mark_count += 1;
                accepted = false;
                current_cjk = false;
                invalid = true;
                let mark_id = if mark_count <= 3 {
                    mark_to_id(tables, mark)
                } else {
                    None
                };
                if let (Some(key), Some(id)) = (base_key.as_mut(), mark_id) {
                    *key |= u32::from(id) << (15 - 5 * mark_count);
                    let pad = (3 - mark_count) * 5;
                    for id in packs.iter() {
                        let pack = id.as_pack();
                        let (can_extend, exact) = pack.marked_prefix_key(tables, *key, pad);
                        if can_extend {
                            invalid = false;
                            if exact {
                                accepted = true;
                                current_cjk |= id == PackId::EAST_ASIAN_TEXT_V1;
                            }
                        }
                    }
                }
            }
            next = chars.next();
        }
        previous_cjk = accepted && current_cjk;
        if !accepted {
            let end = next.map_or(text.len(), |(at, _)| at);
            // A mark with no base is an invalid sequence; an admitted base with marks that no
            // pack spells is a spelling the packs do not support.
            let kind = if detached {
                MatchKind::InvalidMarkSequence
            } else {
                MatchKind::UnsupportedSpelling
            };
            emit(Event::complete(start..end, kind))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_set_bitmask_is_copy_and_preserves_canonical_order() {
        let mut packs = PackSet::single(PackId::LATIN_TEXT_V1);
        assert_eq!(packs.len(), 1);
        packs.insert(PackId::EAST_ASIAN_TEXT_V1);
        packs.insert(PackId::LATIN_TEXT_V1);
        assert_eq!(packs.len(), 2);
        assert!(packs.contains(PackId::EAST_ASIAN_TEXT_V1));
        assert!(packs.contains(PackId::LATIN_TEXT_V1));
        assert_eq!(
            packs.iter().collect::<Vec<_>>(),
            vec![PackId::EAST_ASIAN_TEXT_V1, PackId::LATIN_TEXT_V1]
        );
        let mut european = PackSet::single(PackId::CYRILLIC_TEXT_V1);
        european.insert(PackId::GREEK_TEXT_V1);
        european.insert(PackId::LATIN_TEXT_V1);
        assert_eq!(
            PackSet::new([
                PackId::LATIN_TEXT_V1,
                PackId::GREEK_TEXT_V1,
                PackId::CYRILLIC_TEXT_V1
            ]),
            Ok(european)
        );
        let mut multilingual = european;
        multilingual.insert(PackId::EAST_ASIAN_TEXT_V1);
        assert_eq!(
            PackSet::new([
                PackId::EAST_ASIAN_TEXT_V1,
                PackId::LATIN_TEXT_V1,
                PackId::CYRILLIC_TEXT_V1,
                PackId::GREEK_TEXT_V1
            ]),
            Ok(multilingual)
        );
    }
}
