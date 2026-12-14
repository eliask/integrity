use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::ops::Range;

use bounded_unicode::Edition;

#[cfg(feature = "pack-cjk")]
use crate::generated_properties::{CJK_LIMITED_LETTERS, CJK_LIMITED_MARKED};
#[cfg(feature = "pack-cyrillic")]
use crate::generated_properties::{CYRILLIC_LIMITED_LETTERS, CYRILLIC_LIMITED_MARKED};
#[cfg(feature = "pack-greek")]
use crate::generated_properties::{GREEK_LIMITED_LETTERS, GREEK_LIMITED_MARKED};
#[cfg(feature = "pack-latin")]
use crate::generated_properties::{LATIN_LETTERS, LATIN_MARKED};
use crate::{BuildError, Error, Kind, UnknownId, Work, range_value};

const CJK_PUNCTUATION: &str = "、。「」『』【】・〜！？（），：；";
const IDEOGRAPHIC_SPACE: char = '\u{3000}';

struct PackData {
    letters: &'static [(u32, u32, bool)],
    marked: &'static [&'static str],
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum PackIdInner {
    CjkLimitedV1,
    CyrillicLimitedV1,
    GreekLimitedV1,
    LatinV1,
}

/// Opaque versioned handle identifying a writing-system repertoire pack.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct PackId(PackIdInner);

impl PackId {
    pub const LATIN_V1: Self = Self(PackIdInner::LatinV1);
    pub const GREEK_LIMITED_V1: Self = Self(PackIdInner::GreekLimitedV1);
    pub const CYRILLIC_LIMITED_V1: Self = Self(PackIdInner::CyrillicLimitedV1);
    pub const CJK_LIMITED_V1: Self = Self(PackIdInner::CjkLimitedV1);

    /// All catalogue packs in canonical ASCII ID order.
    pub const ALL: &'static [Self] = &[
        Self::CJK_LIMITED_V1,
        Self::CYRILLIC_LIMITED_V1,
        Self::GREEK_LIMITED_V1,
        Self::LATIN_V1,
    ];

    pub const fn as_str(&self) -> &'static str {
        match self.0 {
            PackIdInner::LatinV1 => "latin@1",
            PackIdInner::GreekLimitedV1 => "greek-limited@1",
            PackIdInner::CyrillicLimitedV1 => "cyrillic-limited@1",
            PackIdInner::CjkLimitedV1 => "cjk-limited@1",
        }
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

    pub const fn as_pack(&self) -> Pack {
        match self.0 {
            PackIdInner::LatinV1 => Pack::Latin,
            PackIdInner::GreekLimitedV1 => Pack::GreekLimited,
            PackIdInner::CyrillicLimitedV1 => Pack::CyrillicLimited,
            PackIdInner::CjkLimitedV1 => Pack::CjkLimited,
        }
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "pack-latin",
        feature = "pack-greek",
        feature = "pack-cyrillic",
        feature = "pack-cjk"
    ))]
    pub(crate) fn contains(self, scalar: char) -> bool {
        self.as_pack().contains(scalar)
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "pack-latin",
        feature = "pack-greek",
        feature = "pack-cyrillic",
        feature = "pack-cjk"
    ))]
    pub(crate) const fn marked_spellings(self) -> &'static [&'static str] {
        self.as_pack().marked_spellings()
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

/// A versioned writing-system repertoire.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Pack {
    Latin,
    GreekLimited,
    CyrillicLimited,
    CjkLimited,
}

impl Pack {
    // Keep this array in ID order, including when adding versions.
    const ALL: [Self; 4] = [
        Self::CjkLimited,
        Self::CyrillicLimited,
        Self::GreekLimited,
        Self::Latin,
    ];

    pub const fn id(self) -> &'static str {
        self.as_pack_id().as_str()
    }

    pub const fn as_pack_id(self) -> PackId {
        match self {
            Self::Latin => PackId::LATIN_V1,
            Self::GreekLimited => PackId::GREEK_LIMITED_V1,
            Self::CyrillicLimited => PackId::CYRILLIC_LIMITED_V1,
            Self::CjkLimited => PackId::CJK_LIMITED_V1,
        }
    }

    pub(super) fn contains(self, scalar: char) -> bool {
        shared(scalar)
            || (self == Self::CjkLimited && CJK_PUNCTUATION.contains(scalar))
            || range_value(self.repertoire().letters, scalar)
    }

    pub(super) const fn marked_spellings(self) -> &'static [&'static str] {
        self.repertoire().marked
    }

    fn marked_prefix(self, prefix: &str) -> Option<&'static str> {
        let spellings = self.marked_spellings();
        spellings
            .get(spellings.partition_point(|&spelling| spelling < prefix))
            .copied()
            .filter(|spelling| spelling.starts_with(prefix))
    }

    const fn repertoire(self) -> PackData {
        match self {
            Self::Latin => PackData {
                #[cfg(feature = "pack-latin")]
                letters: LATIN_LETTERS,
                #[cfg(not(feature = "pack-latin"))]
                letters: &[],
                #[cfg(feature = "pack-latin")]
                marked: LATIN_MARKED,
                #[cfg(not(feature = "pack-latin"))]
                marked: &[],
            },
            Self::GreekLimited => PackData {
                #[cfg(feature = "pack-greek")]
                letters: GREEK_LIMITED_LETTERS,
                #[cfg(not(feature = "pack-greek"))]
                letters: &[],
                #[cfg(feature = "pack-greek")]
                marked: GREEK_LIMITED_MARKED,
                #[cfg(not(feature = "pack-greek"))]
                marked: &[],
            },
            Self::CyrillicLimited => PackData {
                #[cfg(feature = "pack-cyrillic")]
                letters: CYRILLIC_LIMITED_LETTERS,
                #[cfg(not(feature = "pack-cyrillic"))]
                letters: &[],
                #[cfg(feature = "pack-cyrillic")]
                marked: CYRILLIC_LIMITED_MARKED,
                #[cfg(not(feature = "pack-cyrillic"))]
                marked: &[],
            },
            Self::CjkLimited => PackData {
                #[cfg(feature = "pack-cjk")]
                letters: CJK_LIMITED_LETTERS,
                #[cfg(not(feature = "pack-cjk"))]
                letters: &[],
                #[cfg(feature = "pack-cjk")]
                marked: CJK_LIMITED_MARKED,
                #[cfg(not(feature = "pack-cjk"))]
                marked: &[],
            },
        }
    }
}

impl From<PackId> for Pack {
    fn from(id: PackId) -> Self {
        id.as_pack()
    }
}

impl From<Pack> for PackId {
    fn from(pack: Pack) -> Self {
        pack.as_pack_id()
    }
}

impl std::str::FromStr for Pack {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|pack| pack.id() == id)
            .ok_or(UnknownId)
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

/// A non-empty union of pack selections in canonical ASCII ID order.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct PackSet {
    packs: Cow<'static, [PackId]>,
}

impl From<PackId> for PackSet {
    fn from(pack: PackId) -> Self {
        Self::single(pack)
    }
}

impl From<Pack> for PackSet {
    fn from(pack: Pack) -> Self {
        Self::single(pack.as_pack_id())
    }
}

const EUROPEAN_LIMITED_PACKS: &[PackId] = &[
    PackId::CYRILLIC_LIMITED_V1,
    PackId::GREEK_LIMITED_V1,
    PackId::LATIN_V1,
];

const MULTILINGUAL_LIMITED_PACKS: &[PackId] = &[
    PackId::CJK_LIMITED_V1,
    PackId::CYRILLIC_LIMITED_V1,
    PackId::GREEK_LIMITED_V1,
    PackId::LATIN_V1,
];

const _: () = {
    assert!(is_strictly_sorted_packs(PackId::ALL));
    assert!(is_strictly_sorted_packs(EUROPEAN_LIMITED_PACKS));
    assert!(is_strictly_sorted_packs(MULTILINGUAL_LIMITED_PACKS));
};

impl PackSet {
    /// Latin, Greek and Cyrillic.
    pub const EUROPEAN_LIMITED: Self = Self {
        packs: Cow::Borrowed(EUROPEAN_LIMITED_PACKS),
    };

    /// Latin, Greek, Cyrillic and CJK.
    pub const MULTILINGUAL_LIMITED: Self = Self {
        packs: Cow::Borrowed(MULTILINGUAL_LIMITED_PACKS),
    };

    /// Construct a non-empty pack set, sorting and deduplicating IDs.
    pub fn new(packs: impl IntoIterator<Item = PackId>) -> Result<Self, BuildError> {
        let mut list: Vec<PackId> = packs.into_iter().collect();
        list.sort_unstable();
        list.dedup();
        if list.is_empty() {
            return Err(BuildError::EmptyPacks);
        }
        Ok(Self {
            packs: Cow::Owned(list),
        })
    }

    pub fn single(pack: PackId) -> Self {
        Self {
            packs: Cow::Owned(vec![pack]),
        }
    }

    pub fn insert(&mut self, pack: PackId) {
        if let Err(index) = self.packs.binary_search(&pack) {
            self.packs.to_mut().insert(index, pack);
        }
    }

    pub fn union(&self, other: &Self) -> Self {
        let mut merged = self.clone();
        for pack in other.iter() {
            merged.insert(pack);
        }
        merged
    }

    pub fn contains(&self, pack: PackId) -> bool {
        self.packs.binary_search(&pack).is_ok()
    }

    pub fn iter(&self) -> impl Iterator<Item = PackId> + '_ {
        self.packs.iter().copied()
    }

    pub fn len(&self) -> usize {
        self.packs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packs.is_empty()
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

    pub const fn is_unrestricted(&self) -> bool {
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
        PackId::LATIN_V1 if !cfg!(feature = "pack-latin") => Err(BuildError::FeatureDisabled {
            feature: "pack-latin",
            id: pack.as_str(),
        }),
        PackId::GREEK_LIMITED_V1 if !cfg!(feature = "pack-greek") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-greek",
                id: pack.as_str(),
            })
        }
        PackId::CYRILLIC_LIMITED_V1 if !cfg!(feature = "pack-cyrillic") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-cyrillic",
                id: pack.as_str(),
            })
        }
        PackId::CJK_LIMITED_V1 if !cfg!(feature = "pack-cjk") => Err(BuildError::FeatureDisabled {
            feature: "pack-cjk",
            id: pack.as_str(),
        }),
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

fn shared(scalar: char) -> bool {
    matches!(scalar, '\n' | ' '..='@' | '['..='`' | '{'..='~')
        || "‘’‚“”„«»‹›–—…¿¡€£°§·".contains(scalar)
}

fn cjk_neighbor(scalar: char) -> bool {
    #[cfg(feature = "pack-cjk")]
    {
        range_value(CJK_LIMITED_LETTERS, scalar) || CJK_PUNCTUATION.contains(scalar)
    }
    #[cfg(not(feature = "pack-cjk"))]
    {
        let _ = scalar;
        false
    }
}

fn admitted_hangul_pair(
    edition: Edition,
    first: char,
    next: Option<(usize, char)>,
) -> Result<Option<char>, Error> {
    #[cfg(feature = "pack-cjk")]
    {
        let Some((_, second)) = next else {
            return Ok(None);
        };
        Ok(edition
            .compose_hangul(first, second)?
            .filter(|&ch| range_value(CJK_LIMITED_LETTERS, ch)))
    }
    #[cfg(not(feature = "pack-cjk"))]
    {
        let _ = (edition, first, next);
        Ok(None)
    }
}

fn cjk_on_right(
    edition: Edition,
    next: Option<(usize, char)>,
    chars: &std::str::CharIndices<'_>,
    work: &mut Work<'_>,
) -> Result<bool, Error> {
    let Some((_, scalar)) = next else {
        return Ok(false);
    };
    Ok(cjk_neighbor(scalar)
        || (edition.modern_hangul_lead(scalar)
            && admitted_hangul_pair(edition, scalar, work.next_char_index(&mut chars.clone())?)?
                .is_some()))
}

pub(crate) fn matches(
    edition: Edition,
    packs: &PackSet,
    text: &str,
    work: &mut Work<'_>,
    mut emit: impl FnMut(Option<Range<usize>>, Kind, &mut Work<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let cjk = packs.contains(PackId::CJK_LIMITED_V1);
    let mut previous_cjk = false;
    let mut chars = text.char_indices();
    let mut next = work.next_char_index(&mut chars)?;
    while let Some((start, scalar)) = next {
        let detached = edition.is_mark(scalar);
        let space = cjk && scalar == IDEOGRAPHIC_SPACE;
        let hangul_lead = cjk && edition.modern_hangul_lead(scalar);
        if !detached
            && !space
            && !hangul_lead
            && !packs.iter().any(|id| id.as_pack().contains(scalar))
        {
            emit(
                Some(start..start + scalar.len_utf8()),
                Kind::OutsideRepertoire { scalar },
                work,
            )?;
            previous_cjk = false;
            next = work.next_char_index(&mut chars)?;
            continue;
        }
        let mut invalid = detached;
        if invalid {
            emit(None, Kind::InvalidMarkSequence, work)?;
        }
        next = work.next_char_index(&mut chars)?;
        let mut last_base = scalar;
        let mut current_cjk = cjk && cjk_neighbor(scalar);
        if cjk && let Some(syllable) = admitted_hangul_pair(edition, scalar, next)? {
            last_base = syllable;
            current_cjk = true;
            next = work.next_char_index(&mut chars)?;
            if hangul_lead && let Some(syllable) = admitted_hangul_pair(edition, syllable, next)? {
                last_base = syllable;
                next = work.next_char_index(&mut chars)?;
            }
        } else if hangul_lead {
            emit(
                Some(start..start + scalar.len_utf8()),
                Kind::OutsideRepertoire { scalar },
                work,
            )?;
            previous_cjk = false;
            continue;
        }
        if space && !previous_cjk && !cjk_on_right(edition, next, &chars, work)? {
            emit(
                Some(start..start + scalar.len_utf8()),
                Kind::IdeographicSpaceContext,
                work,
            )?;
            previous_cjk = false;
            continue;
        }
        if !detached && !next.is_some_and(|(_, ch)| edition.is_mark(ch)) {
            previous_cjk = current_cjk;
            continue;
        }

        let mut boundaries = edition.grapheme_boundaries();
        boundaries.starts_cluster(last_base);
        let mut accepted = !detached;
        while let Some((at, mark)) =
            next.filter(|&(_, ch)| edition.is_mark(ch) && !boundaries.starts_cluster(ch))
        {
            if !invalid {
                let prefix = text
                    .get(start..at + mark.len_utf8())
                    .ok_or(Error::Internal)?;
                accepted = false;
                current_cjk = false;
                invalid = true;
                for id in packs.iter() {
                    let pack = id.as_pack();
                    if let Some(spelling) = pack.marked_prefix(prefix) {
                        invalid = false;
                        if spelling == prefix {
                            accepted = true;
                            current_cjk |= id == PackId::CJK_LIMITED_V1;
                        }
                    }
                }
                // Once no spelling can extend this prefix, only the range needs lookahead.
                if invalid {
                    emit(None, Kind::InvalidMarkSequence, work)?;
                }
            }
            next = work.next_char_index(&mut chars)?;
        }
        previous_cjk = accepted && current_cjk;
        if !accepted {
            let end = next.map_or(text.len(), |(at, _)| at);
            emit(Some(start..end), Kind::InvalidMarkSequence, work)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_set_storage_is_not_capped_at_32_entries() {
        let mut packs = PackSet {
            packs: Cow::Owned(vec![PackId::LATIN_V1; 40]),
        };
        assert_eq!(packs.len(), 40);
        packs.insert(PackId::CJK_LIMITED_V1);
        assert_eq!(packs.len(), 41);
        assert!(packs.contains(PackId::CJK_LIMITED_V1));
        assert!(packs.contains(PackId::LATIN_V1));
    }
}
