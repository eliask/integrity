//! `direction-marks@1`: the three direction marks, except one that marks an edge of the text.

use super::context::is_direction_mark;
use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind};

/// Each U+200E, U+200F and U+061C, except a mark that is the first or the last scalar of a text
/// that holds something besides direction marks. Inside a text, a mark can reorder what a reader
/// sees: in a right-to-left context `photo.png U+200F x.exe` displays as `x.exe photo.png`. At an
/// edge it only sets the direction of the text beside it, as a name-final mark does.
pub(super) fn direction_marks(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let only_marks = text.chars().all(is_direction_mark);
    let last = text.char_indices().next_back().map(|(at, _)| at);
    for (at, scalar) in text.char_indices() {
        if !is_direction_mark(scalar) {
            continue;
        }
        if !only_marks && (at == 0 || Some(at) == last) {
            continue;
        }
        let classes = edition.classes(scalar);
        emit(Event::complete(
            at..at + scalar.len_utf8(),
            MatchKind::Scalar { scalar, classes },
        ))?;
    }
    Ok(())
}
