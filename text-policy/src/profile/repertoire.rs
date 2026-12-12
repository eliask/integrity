use std::ops::Range;

use crate::{
    Error, Kind, UnknownId, Work,
    generated_properties::{
        LATIN_LETTERS, LATIN_MARKED, LATIN_MAX_MARKED_SCALARS, REPERTOIRE_MARKS,
    },
    grapheme, normalization, range_value,
};

/// A versioned writing-system repertoire.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Pack {
    Latin,
}

impl Pack {
    // Keep this array in ID order, including when adding versions.
    const ALL: [Self; 1] = [Self::Latin];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Latin => "latin@1",
        }
    }

    pub(super) fn contains(self, scalar: char) -> bool {
        shared(scalar)
            || match self {
                Self::Latin => range_value(LATIN_LETTERS, scalar),
            }
    }

    pub(super) const fn marked_spellings(self) -> &'static [&'static str] {
        match self {
            Self::Latin => LATIN_MARKED,
        }
    }

    const fn max_marked_scalars(self) -> usize {
        match self {
            Self::Latin => LATIN_MAX_MARKED_SCALARS,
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
        Self {
            bits: 1 << (pack as u32),
            unknown: false,
        }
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
    pub const fn union(self, other: Self) -> Self {
        Self {
            bits: self.bits | other.bits,
            unknown: self.unknown || other.unknown,
        }
    }

    pub fn iter(self) -> impl Iterator<Item = Pack> {
        Pack::ALL
            .into_iter()
            .filter(move |&pack| self.bits & Self::from(pack).bits != 0)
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

pub(super) fn matches(
    packs: PackSet,
    text: &str,
    work: &mut Work,
    mut emit: impl FnMut(Option<Range<usize>>, Kind, &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    let max = packs
        .iter()
        .map(Pack::max_marked_scalars)
        .max()
        .ok_or(Error::Internal)?;
    let mut chars = text.char_indices();
    let mut next = work.next_char_index(&mut chars)?;
    while let Some((start, scalar)) = next {
        let detached = is_mark(scalar);
        if !detached && !packs.iter().any(|pack| pack.contains(scalar)) {
            emit(
                Some(start..start + scalar.len_utf8()),
                Kind::OutsideRepertoire { scalar },
                work,
            )?;
            next = work.next_char_index(&mut chars)?;
            continue;
        }
        let mut invalid = detached;
        if invalid {
            emit(None, Kind::InvalidMarkSequence, work)?;
        }
        next = work.next_char_index(&mut chars)?;
        if !detached && !next.is_some_and(|(_, ch)| is_mark(ch)) {
            continue;
        }

        let mut boundaries = grapheme::Boundaries::default();
        boundaries.starts_cluster(scalar);
        let mut length = 1;
        while next.is_some_and(|(_, ch)| is_mark(ch) && !boundaries.starts_cluster(ch)) {
            length += 1;
            // Canonical decomposition never shortens a sequence.
            if length > max && !invalid {
                emit(None, Kind::InvalidMarkSequence, work)?;
                invalid = true;
            }
            next = work.next_char_index(&mut chars)?;
        }
        if length > 1 && !invalid {
            let end = next.map_or(text.len(), |(at, _)| at);
            let spelling = text.get(start..end).ok_or(Error::Internal)?;
            let nfd = normalization::ordered_decomposition(spelling, work)?;
            invalid = !packs.iter().any(|pack| {
                pack.marked_spellings()
                    .binary_search_by(|known| known.chars().cmp(nfd.iter().map(|&(_, _, ch)| ch)))
                    .is_ok()
            });
        }
        if invalid {
            let end = next.map_or(text.len(), |(at, _)| at);
            emit(Some(start..end), Kind::InvalidMarkSequence, work)?;
        }
    }
    Ok(())
}
