//! Character names for reports, from the edition of the policy or inspection being reported.

use std::borrow::Cow;

use text_policy::Edition;

/// The name of `scalar` under `edition`, a label such as `PRIVATE USE`, or `U+XXXX`.
pub(super) fn name(edition: Edition, scalar: char) -> Cow<'static, str> {
    edition
        .unicode()
        .scalar_display_name(scalar)
        .unwrap_or_else(|| Cow::Owned(format!("U+{:04X}", u32::from(scalar))))
}
