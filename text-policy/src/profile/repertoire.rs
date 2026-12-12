use std::ops::Range;

use crate::{
    Error, Kind, UnknownId, Work, generated_properties::*, grapheme, normalization, range_value,
};

const CJK_PUNCTUATION: &str = "、。「」『』【】・〜！？（），：；";
const IDEOGRAPHIC_SPACE: char = '\u{3000}';

struct Repertoire {
    letters: &'static [(u32, u32, bool)],
    marked: &'static [&'static str],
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
        match self {
            Self::Latin => "latin@1",
            Self::GreekLimited => "greek-limited@1",
            Self::CyrillicLimited => "cyrillic-limited@1",
            Self::CjkLimited => "cjk-limited@1",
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

    const fn repertoire(self) -> Repertoire {
        match self {
            Self::Latin => Repertoire {
                letters: LATIN_LETTERS,
                marked: LATIN_MARKED,
            },
            Self::GreekLimited => Repertoire {
                letters: GREEK_LIMITED_LETTERS,
                marked: GREEK_LIMITED_MARKED,
            },
            Self::CyrillicLimited => Repertoire {
                letters: CYRILLIC_LIMITED_LETTERS,
                marked: CYRILLIC_LIMITED_MARKED,
            },
            Self::CjkLimited => Repertoire {
                letters: CJK_LIMITED_LETTERS,
                marked: CJK_LIMITED_MARKED,
            },
        }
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

/// A union of pack selections. Repeated selections have no effect.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PackSet {
    bits: u32,
    unknown: bool,
}

impl From<Pack> for PackSet {
    fn from(pack: Pack) -> Self {
        Self::singleton(pack)
    }
}

impl From<&str> for PackSet {
    fn from(id: &str) -> Self {
        match id.parse::<Pack>() {
            Ok(pack) => pack.into(),
            Err(_) => Self {
                bits: 0,
                unknown: true,
            },
        }
    }
}

impl PackSet {
    /// Latin, Greek and Cyrillic.
    pub const EUROPEAN_LIMITED: Self = Self::singleton(Pack::Latin)
        .union(Self::singleton(Pack::GreekLimited))
        .union(Self::singleton(Pack::CyrillicLimited));

    /// Latin, Greek, Cyrillic and CJK.
    pub const MULTILINGUAL_LIMITED: Self =
        Self::EUROPEAN_LIMITED.union(Self::singleton(Pack::CjkLimited));

    const fn singleton(pack: Pack) -> Self {
        Self {
            bits: 1 << (pack as u32),
            unknown: false,
        }
    }

    pub const fn union(self, other: Self) -> Self {
        Self {
            bits: self.bits | other.bits,
            unknown: self.unknown || other.unknown,
        }
    }

    pub fn iter(self) -> impl Iterator<Item = Pack> {
        Pack::ALL.into_iter().filter(move |&pack| self.has(pack))
    }

    const fn has(self, pack: Pack) -> bool {
        self.bits & Self::singleton(pack).bits != 0
    }

    pub(super) const fn is_empty(self) -> bool {
        self.bits == 0
    }

    pub(super) const fn has_unknown(self) -> bool {
        self.unknown
    }
}

fn shared(scalar: char) -> bool {
    matches!(scalar, '\n' | ' '..='@' | '['..='`' | '{'..='~')
        || "‘’‚“”„«»‹›–—…¿¡€£°§·".contains(scalar)
}

pub(super) fn is_mark(scalar: char) -> bool {
    range_value(REPERTOIRE_MARKS, scalar)
}

fn cjk_neighbor(scalar: char) -> bool {
    range_value(CJK_LIMITED_LETTERS, scalar) || CJK_PUNCTUATION.contains(scalar)
}

fn admitted_hangul_pair(first: char, next: Option<(usize, char)>) -> Result<Option<char>, Error> {
    let Some((_, second)) = next else {
        return Ok(None);
    };
    Ok(normalization::compose_hangul(first, second)?
        .filter(|&ch| range_value(CJK_LIMITED_LETTERS, ch)))
}

fn cjk_on_right(
    next: Option<(usize, char)>,
    chars: &std::str::CharIndices<'_>,
    work: &mut Work,
) -> Result<bool, Error> {
    let Some((_, scalar)) = next else {
        return Ok(false);
    };
    Ok(cjk_neighbor(scalar)
        || (normalization::modern_hangul_lead(scalar)
            && admitted_hangul_pair(scalar, work.next_char_index(&mut chars.clone())?)?.is_some()))
}

pub(super) fn matches(
    packs: PackSet,
    text: &str,
    work: &mut Work,
    mut emit: impl FnMut(Option<Range<usize>>, Kind, &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    let cjk = packs.has(Pack::CjkLimited);
    let mut previous_cjk = false;
    let mut chars = text.char_indices();
    let mut next = work.next_char_index(&mut chars)?;
    while let Some((start, scalar)) = next {
        let detached = is_mark(scalar);
        let space = cjk && scalar == IDEOGRAPHIC_SPACE;
        let hangul_lead = cjk && normalization::modern_hangul_lead(scalar);
        if !detached && !space && !hangul_lead && !packs.iter().any(|pack| pack.contains(scalar)) {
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
        if cjk && let Some(syllable) = admitted_hangul_pair(scalar, next)? {
            last_base = syllable;
            current_cjk = true;
            next = work.next_char_index(&mut chars)?;
            if hangul_lead && let Some(syllable) = admitted_hangul_pair(syllable, next)? {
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
        if space && !previous_cjk && !cjk_on_right(next, &chars, work)? {
            emit(
                Some(start..start + scalar.len_utf8()),
                Kind::IdeographicSpaceContext,
                work,
            )?;
            previous_cjk = false;
            continue;
        }
        if !detached && !next.is_some_and(|(_, ch)| is_mark(ch)) {
            previous_cjk = current_cjk;
            continue;
        }

        let mut boundaries = grapheme::Boundaries::default();
        boundaries.starts_cluster(last_base);
        let mut accepted = !detached;
        while let Some((at, mark)) =
            next.filter(|&(_, ch)| is_mark(ch) && !boundaries.starts_cluster(ch))
        {
            if !invalid {
                let prefix = text
                    .get(start..at + mark.len_utf8())
                    .ok_or(Error::Internal)?;
                accepted = false;
                current_cjk = false;
                invalid = true;
                for pack in packs.iter() {
                    if let Some(spelling) = pack.marked_prefix(prefix) {
                        invalid = false;
                        if spelling == prefix {
                            accepted = true;
                            current_cjk |= pack == Pack::CjkLimited;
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
