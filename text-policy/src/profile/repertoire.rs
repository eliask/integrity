use std::cmp::Ordering;
use std::fmt;
use std::ops::Range;

use crate::Edition;
use crate::accounting::{MatchControl, WorkMeter};
use crate::editions::PolicyTables;
use crate::ids::{IndexSet, index_set_words};
#[cfg(any(
    feature = "pack-latin",
    feature = "pack-greek",
    feature = "pack-cyrillic"
))]
use crate::range_value;
use crate::{BuildError, Exhaustion, FindingKind, UnknownId};

const CJK_PUNCTUATION: &str = "、。「」『』【】・〜！？（），：；";
const IDEOGRAPHIC_SPACE: char = '\u{3000}';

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

    const fn index(self) -> usize {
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
    pub(crate) fn contains(self, edition: Edition, scalar: char) -> bool {
        self.as_pack().contains(edition.tables(), scalar)
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "pack-latin",
        feature = "pack-greek",
        feature = "pack-cyrillic",
        feature = "pack-cjk"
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
    GreekLimited,
    CyrillicLimited,
    CjkLimited,
}

#[cfg(feature = "pack-cjk")]
fn cjk_letter_contains(tables: &PolicyTables, scalar: char) -> bool {
    let cp = u32::from(scalar);
    let Some(&id) = tables.cjk_limited_letters_index.get((cp >> 9) as usize) else {
        return false;
    };
    let Some(page) = tables.cjk_limited_letters_pages.get(usize::from(id)) else {
        return false;
    };
    let Some(&byte) = page.get(((cp >> 3) & 63) as usize) else {
        return false;
    };
    (byte & (1u8 << (cp & 7))) != 0
}

#[cfg(any(
    feature = "pack-latin",
    feature = "pack-greek",
    feature = "pack-cyrillic",
    feature = "pack-cjk"
))]
fn mark_to_id(tables: &PolicyTables, mark: char) -> Option<u8> {
    let cp = u16::try_from(u32::from(mark)).ok()?;
    let idx = tables.marked_marks.binary_search(&cp).ok()?;
    u8::try_from(idx + 1).ok()
}

#[cfg(not(any(
    feature = "pack-latin",
    feature = "pack-greek",
    feature = "pack-cyrillic",
    feature = "pack-cjk"
)))]
fn mark_to_id(_tables: &PolicyTables, _mark: char) -> Option<u8> {
    None
}

impl Pack {
    fn contains_letter(self, tables: &PolicyTables, scalar: char) -> bool {
        match self {
            Self::Latin => {
                #[cfg(feature = "pack-latin")]
                {
                    range_value(tables.latin_letters, scalar)
                }
                #[cfg(not(feature = "pack-latin"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
            Self::GreekLimited => {
                #[cfg(feature = "pack-greek")]
                {
                    range_value(tables.greek_limited_letters, scalar)
                }
                #[cfg(not(feature = "pack-greek"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
            Self::CyrillicLimited => {
                #[cfg(feature = "pack-cyrillic")]
                {
                    range_value(tables.cyrillic_limited_letters, scalar)
                }
                #[cfg(not(feature = "pack-cyrillic"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
            Self::CjkLimited => {
                #[cfg(feature = "pack-cjk")]
                {
                    cjk_letter_contains(tables, scalar)
                }
                #[cfg(not(feature = "pack-cjk"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
        }
    }

    fn contains(self, tables: &PolicyTables, scalar: char) -> bool {
        shared(scalar)
            || (self == Self::CjkLimited && CJK_PUNCTUATION.contains(scalar))
            || self.contains_letter(tables, scalar)
    }

    fn marked_keys(self, tables: &'static PolicyTables) -> &'static [u32] {
        match self {
            Self::Latin => {
                #[cfg(feature = "pack-latin")]
                {
                    tables.latin_marked
                }
                #[cfg(not(feature = "pack-latin"))]
                {
                    let _ = tables;
                    &[]
                }
            }
            Self::GreekLimited => {
                #[cfg(feature = "pack-greek")]
                {
                    tables.greek_limited_marked
                }
                #[cfg(not(feature = "pack-greek"))]
                {
                    let _ = tables;
                    &[]
                }
            }
            Self::CyrillicLimited => {
                #[cfg(feature = "pack-cyrillic")]
                {
                    tables.cyrillic_limited_marked
                }
                #[cfg(not(feature = "pack-cyrillic"))]
                {
                    let _ = tables;
                    &[]
                }
            }
            Self::CjkLimited => {
                #[cfg(feature = "pack-cjk")]
                {
                    tables.cjk_limited_marked
                }
                #[cfg(not(feature = "pack-cjk"))]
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
        feature = "pack-latin",
        feature = "pack-greek",
        feature = "pack-cyrillic",
        feature = "pack-cjk"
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
    /// Latin, Greek and Cyrillic.
    pub const EUROPEAN_LIMITED: Self = Self::single(PackId::CYRILLIC_LIMITED_V1)
        .with(PackId::GREEK_LIMITED_V1)
        .with(PackId::LATIN_V1);

    /// Latin, Greek, Cyrillic and CJK.
    pub const MULTILINGUAL_LIMITED: Self = Self::EUROPEAN_LIMITED.with(PackId::CJK_LIMITED_V1);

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

    const fn with(mut self, pack: PackId) -> Self {
        self.insert(pack);
        self
    }

    pub const fn insert(&mut self, pack: PackId) {
        self.mask.insert(pack.index());
    }

    pub const fn union(&self, other: &Self) -> Self {
        Self {
            mask: self.mask.union(&other.mask),
        }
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

    #[cfg(feature = "pack-latin")]
    pub(crate) fn is_latin_only(self) -> bool {
        self == Self::single(PackId::LATIN_V1)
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

fn cjk_neighbor(tables: &PolicyTables, scalar: char) -> bool {
    #[cfg(feature = "pack-cjk")]
    {
        cjk_letter_contains(tables, scalar) || CJK_PUNCTUATION.contains(scalar)
    }
    #[cfg(not(feature = "pack-cjk"))]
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
    #[cfg(feature = "pack-cjk")]
    {
        let Some((_, second)) = next else {
            return Ok(None);
        };
        Ok(edition
            .compose_hangul(first, second)?
            .filter(|&ch| cjk_letter_contains(edition.tables(), ch)))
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
    work: &mut WorkMeter,
) -> Result<bool, Exhaustion> {
    let Some((_, scalar)) = next else {
        return Ok(false);
    };
    Ok(cjk_neighbor(edition.tables(), scalar)
        || (edition.modern_hangul_lead(scalar)
            && admitted_hangul_pair(edition, scalar, work.next_char_index(&mut chars.clone())?)?
                .is_some()))
}

const fn is_contextual_trigger(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{200B}'
            | '\u{200C}'
            | '\u{200D}'
            | '\u{00AD}'
            | '\u{2060}'
            | '\u{FEFF}'
            | '\u{3000}'
            | '\u{1680}'
    )
}

pub(crate) fn matches(
    edition: Edition,
    packs: &PackSet,
    text: &str,
    work: &mut WorkMeter,
    emit: impl FnMut(
        Option<Range<usize>>,
        FindingKind,
        &mut WorkMeter,
    ) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut saw_trigger = false;
    matches_with_triggers(edition, packs, text, work, &mut saw_trigger, emit)
}

pub(crate) fn matches_with_triggers(
    edition: Edition,
    packs: &PackSet,
    text: &str,
    work: &mut WorkMeter,
    saw_trigger: &mut bool,
    mut emit: impl FnMut(
        Option<Range<usize>>,
        FindingKind,
        &mut WorkMeter,
    ) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let tables = edition.tables();
    let cjk = packs.contains(PackId::CJK_LIMITED_V1);
    let mut previous_cjk = false;
    let mut chars = text.char_indices();
    let mut next = work.next_char_index(&mut chars)?;
    while let Some((start, scalar)) = next {
        if is_contextual_trigger(scalar) {
            *saw_trigger = true;
        }
        let detached = edition.is_mark(scalar);
        let space = cjk && scalar == IDEOGRAPHIC_SPACE;
        let hangul_lead = cjk && edition.modern_hangul_lead(scalar);
        if !detached
            && !space
            && !hangul_lead
            && !packs.iter().any(|id| id.as_pack().contains(tables, scalar))
        {
            if matches!(
                emit(
                    Some(start..start + scalar.len_utf8()),
                    FindingKind::OutsideRepertoire { scalar },
                    work,
                )?,
                MatchControl::Decided(())
            ) {
                return Ok(MatchControl::Decided(()));
            }
            previous_cjk = false;
            next = work.next_char_index(&mut chars)?;
            continue;
        }
        let mut invalid = detached;
        if invalid
            && matches!(
                emit(None, FindingKind::InvalidMarkSequence, work)?,
                MatchControl::Decided(())
            )
        {
            return Ok(MatchControl::Decided(()));
        }
        next = work.next_char_index(&mut chars)?;
        let mut last_base = scalar;
        let mut current_cjk = cjk && cjk_neighbor(tables, scalar);
        if cjk && let Some(syllable) = admitted_hangul_pair(edition, scalar, next)? {
            last_base = syllable;
            current_cjk = true;
            next = work.next_char_index(&mut chars)?;
            if hangul_lead && let Some(syllable) = admitted_hangul_pair(edition, syllable, next)? {
                last_base = syllable;
                next = work.next_char_index(&mut chars)?;
            }
        } else if hangul_lead {
            if matches!(
                emit(
                    Some(start..start + scalar.len_utf8()),
                    FindingKind::OutsideRepertoire { scalar },
                    work,
                )?,
                MatchControl::Decided(())
            ) {
                return Ok(MatchControl::Decided(()));
            }
            previous_cjk = false;
            continue;
        }
        if space && !previous_cjk && !cjk_on_right(edition, next, &chars, work)? {
            if matches!(
                emit(
                    Some(start..start + scalar.len_utf8()),
                    FindingKind::IdeographicSpaceContext,
                    work,
                )?,
                MatchControl::Decided(())
            ) {
                return Ok(MatchControl::Decided(()));
            }
            previous_cjk = false;
            continue;
        }
        if !detached && !next.is_some_and(|(_, ch)| edition.is_mark(ch)) {
            previous_cjk = current_cjk;
            continue;
        }

        let mut base_key =
            (last_base == scalar && u32::from(scalar) < (1 << 14)).then(|| u32::from(scalar) << 15);
        let mut mark_count = 0u32;
        let mut boundaries = edition.grapheme_boundaries();
        boundaries.starts_cluster(last_base);
        let mut accepted = !detached;
        while let Some((_, mark)) =
            next.filter(|&(_, ch)| edition.is_mark(ch) && !boundaries.starts_cluster(ch))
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
                                current_cjk |= id == PackId::CJK_LIMITED_V1;
                            }
                        }
                    }
                }
                // Once no spelling can extend this prefix, only the range needs lookahead.
                if invalid
                    && matches!(
                        emit(None, FindingKind::InvalidMarkSequence, work)?,
                        MatchControl::Decided(())
                    )
                {
                    return Ok(MatchControl::Decided(()));
                }
            }
            next = work.next_char_index(&mut chars)?;
        }
        previous_cjk = accepted && current_cjk;
        if !accepted {
            let end = next.map_or(text.len(), |(at, _)| at);
            if matches!(
                emit(Some(start..end), FindingKind::InvalidMarkSequence, work)?,
                MatchControl::Decided(())
            ) {
                return Ok(MatchControl::Decided(()));
            }
        }
    }
    Ok(MatchControl::Continue)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_set_bitmask_is_copy_and_preserves_canonical_order() {
        let mut packs = PackSet::single(PackId::LATIN_V1);
        assert_eq!(packs.len(), 1);
        packs.insert(PackId::CJK_LIMITED_V1);
        packs.insert(PackId::LATIN_V1);
        assert_eq!(packs.len(), 2);
        assert!(packs.contains(PackId::CJK_LIMITED_V1));
        assert!(packs.contains(PackId::LATIN_V1));
        assert_eq!(
            packs.iter().collect::<Vec<_>>(),
            vec![PackId::CJK_LIMITED_V1, PackId::LATIN_V1]
        );
        assert_eq!(
            PackSet::new([
                PackId::LATIN_V1,
                PackId::GREEK_LIMITED_V1,
                PackId::CYRILLIC_LIMITED_V1
            ]),
            Ok(PackSet::EUROPEAN_LIMITED)
        );
        assert_eq!(
            PackSet::EUROPEAN_LIMITED.union(&PackSet::single(PackId::CJK_LIMITED_V1)),
            PackSet::MULTILINGUAL_LIMITED
        );
    }
}
