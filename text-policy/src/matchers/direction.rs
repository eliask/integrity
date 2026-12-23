//! `direction-marks@1`: the three direction marks, wherever they stand.

use super::context::is_direction_mark;
use super::{Emit, Event};
use crate::{Edition, Exhaustion, MatchKind};

/// Each U+200E, U+200F and U+061C, which the repair deletes. Inside a text, a mark can reorder
/// what a reader sees: in a right-to-left context `photo.png U+200F x.exe` displays as
/// `x.exe photo.png`. At the start of a text it can set the direction of a whole paragraph in a
/// viewer, so a source file's first line reads in another order.
pub(super) fn direction_marks(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    for (at, scalar) in text.char_indices() {
        if !is_direction_mark(scalar) {
            continue;
        }
        let classes = edition.classes(scalar);
        emit(Event::repair(
            at..at + scalar.len_utf8(),
            MatchKind::Scalar { scalar, classes },
            "",
        ))?;
    }
    Ok(())
}
