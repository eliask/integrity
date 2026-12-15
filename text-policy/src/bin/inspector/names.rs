use std::borrow::Cow;

use bounded_unicode::Edition;
use text_policy::{Classes, FindingKind};

pub(super) fn opt_name(scalar: char) -> Option<Cow<'static, str>> {
    Edition::latest().and_then(|edition| edition.scalar_name(scalar))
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
