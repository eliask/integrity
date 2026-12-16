//! The writing systems a text uses, from an edition's `Script_Extensions` data.

use crate::Edition;
use bounded_unicode::ScriptExtensions;

use crate::accounting::Accounting;
use crate::execution::StorageAccount;
use crate::ingress::{TrackedIngressDecode, decode_ingress_tracked};
use crate::{EncodingFailure, Exhaustion, IngressConfig, Input, OperationError, Options, SourceId};

const ORIGINAL_SOURCE: SourceId = SourceId::new(1);
const DECODED_SOURCE: SourceId = SourceId::new(2);

/// The scalars of a text that have one `Script_Extensions` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptCount {
    scripts: ScriptExtensions,
    scalars: u64,
}

impl ScriptCount {
    /// The value: one script, or several for a character that writing systems share, such as
    /// the Arabic comma, which Arabic, Syriac, Thaana and four other scripts use.
    pub const fn scripts(&self) -> ScriptExtensions {
        self.scripts
    }

    /// How many scalars of the text have this value.
    pub const fn scalars(&self) -> u64 {
        self.scalars
    }
}

/// The scripts a text uses, from [`scripts_present`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptsReport {
    edition: Edition,
    counts: Vec<ScriptCount>,
}

impl ScriptsReport {
    /// The edition whose `Script_Extensions` data was used.
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// One entry per distinct `Script_Extensions` value, most scalars first, then in script
    /// code order. Common, Inherited and Unknown scalars are not counted.
    pub fn counts(&self) -> &[ScriptCount] {
        &self.counts
    }
}

/// Outcome of [`scripts_present`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptsOutcome {
    Complete(ScriptsReport),
    InvalidEncoding(EncodingFailure),
}

/// Count the scripts `input` uses under `edition`, within `options`.
///
/// Each scalar counts once, under its whole `Script_Extensions` value. A character used by a
/// single script, such as a Thai letter, counts under that script. A character that several
/// writing systems share counts once under the set of them, never once under each: the Arabic
/// comma counts under the seven scripts that use it together, so text with Arabic letters and
/// commas reports Arabic alone and that set of seven. Scalars whose value is Common (`Zyyy`,
/// such as ASCII digits, spaces and most punctuation), Inherited (`Zinh`, such as variation
/// selectors) or Unknown (`Zzzz`, unassigned and private-use code points) are not counted.
/// Many combining accents are not Inherited: the acute accent counts under the eight scripts
/// that use it.
///
/// `options` caps the input, the decoded text and the storage of the table of counts.
pub fn scripts_present<'a>(
    edition: Edition,
    input: impl Into<Input<'a>>,
    options: Options,
) -> Result<ScriptsOutcome, OperationError> {
    let input = input.into();
    options.admit_input(input)?;
    let mut storage = StorageAccount::new(options.storage_bytes());
    let mut acct = Accounting::new(Some(&mut storage));
    let text = match decode_ingress_tracked(
        input,
        IngressConfig::default(),
        ORIGINAL_SOURCE,
        DECODED_SOURCE,
        options.output_bytes(),
        &mut acct,
    ) {
        TrackedIngressDecode::Decoded(decoded) => decoded.into_parts().0,
        TrackedIngressDecode::InvalidEncoding(failure) => {
            return Ok(ScriptsOutcome::InvalidEncoding(failure));
        }
        TrackedIngressDecode::Failed(ex) => return Err(options.error(ex)),
    };
    let counts = count_scripts(edition, &text, &mut acct).map_err(|ex| options.error(ex))?;
    Ok(ScriptsOutcome::Complete(ScriptsReport { edition, counts }))
}

fn count_scripts(
    edition: Edition,
    text: &str,
    acct: &mut Accounting<'_>,
) -> Result<Vec<ScriptCount>, Exhaustion> {
    // Kept sorted by value while counting, so each scalar costs one binary search.
    let mut counts: Vec<ScriptCount> = Vec::new();
    let mut requested_cap = 0usize;
    for scalar in text.chars() {
        let scripts = edition
            .script_extensions(scalar)
            .ok_or(Exhaustion::Internal)?;
        let mut values = scripts.iter();
        if let (Some(only), None) = (values.next(), values.next())
            && (only.is_common() || only.is_inherited() || only.is_unknown())
        {
            continue;
        }
        match counts.binary_search_by(|entry| entry.scripts.cmp(&scripts)) {
            Ok(index) => {
                let entry = counts.get_mut(index).ok_or(Exhaustion::Internal)?;
                entry.scalars = entry.scalars.saturating_add(1);
            }
            Err(index) => {
                acct.reserve_tracked_vec(&mut counts, &mut requested_cap, 1, true)?;
                counts.insert(
                    index,
                    ScriptCount {
                        scripts,
                        scalars: 1,
                    },
                );
            }
        }
    }
    // Values are distinct, so this order is total.
    counts.sort_unstable_by(|a, b| {
        b.scalars
            .cmp(&a.scalars)
            .then_with(|| a.scripts.cmp(&b.scripts))
    });
    Ok(counts)
}
