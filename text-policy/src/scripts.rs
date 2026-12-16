//! The writing systems a text uses, from the pinned edition's `Script_Extensions` data.

use std::borrow::Cow;

use bounded_unicode::{Edition, RawScript};

use crate::accounting::{Accounting, WorkMeter};
use crate::execution::{ExecutionUsage, StorageAccount, input_byte_len};
use crate::ingress::{TrackedIngressDecode, decode_ingress_tracked};
use crate::{Budget, EncodingFailure, Exhaustion, IngressConfig, Input, SourceId};

const ORIGINAL_SOURCE: SourceId = SourceId::new(1);
const DECODED_SOURCE: SourceId = SourceId::new(2);

/// The scalars of a text that have one `Script_Extensions` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptCount {
    scripts: &'static [RawScript],
    scalars: u64,
}

impl ScriptCount {
    /// The value: one script, or several for a character that writing systems share, such as
    /// the Arabic comma, which Arabic, Syriac, Thaana and four other scripts use.
    pub const fn scripts(&self) -> &'static [RawScript] {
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
    usage: ExecutionUsage,
}

impl ScriptsReport {
    /// Pinned Unicode edition whose `Script_Extensions` data was used.
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// One entry per distinct `Script_Extensions` value, most scalars first, then in script
    /// code order. Common, Inherited and Unknown scalars are not counted.
    pub fn counts(&self) -> &[ScriptCount] {
        &self.counts
    }

    /// Resources this call used.
    pub const fn usage(&self) -> ExecutionUsage {
        self.usage
    }
}

/// Outcome of [`scripts_present`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptsOutcome {
    Complete(ScriptsReport),
    InvalidEncoding(EncodingFailure),
    Incomplete(Exhaustion),
}

/// Count the scripts `input` uses under [`Edition::latest`], within `budget`.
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
/// Decoding charges `input_bytes` and `output_bytes` like [`crate::inspect_input`]; each scalar
/// charges one unit of `work`, and the table of counts charges `working_storage_bytes`.
pub fn scripts_present<'a>(input: impl Into<Input<'a>>, budget: Budget) -> ScriptsOutcome {
    let input = input.into();
    let Some(edition) = Edition::latest() else {
        return ScriptsOutcome::Incomplete(Exhaustion::Internal);
    };
    let mut storage = StorageAccount::new(budget.working_storage_bytes());
    let mut acct = Accounting::new(
        WorkMeter::with_cancel(budget.work(), None),
        Some(&mut storage),
    );
    let text = match decode_ingress_tracked(
        input,
        IngressConfig::default(),
        ORIGINAL_SOURCE,
        DECODED_SOURCE,
        budget.input_bytes(),
        budget.output_bytes(),
        &mut acct,
    ) {
        TrackedIngressDecode::Decoded(decoded) => decoded.into_parts().0,
        TrackedIngressDecode::InvalidEncoding(failure) => {
            return ScriptsOutcome::InvalidEncoding(failure);
        }
        TrackedIngressDecode::Incomplete(ex) => return ScriptsOutcome::Incomplete(ex),
    };
    let counts = match count_scripts(edition, &text, &mut acct) {
        Ok(counts) => counts,
        Err(ex) => return ScriptsOutcome::Incomplete(ex),
    };
    let work = acct.work.spent();
    let usage = ExecutionUsage {
        input_bytes: input_byte_len(input).unwrap_or(0),
        output_bytes: match text {
            Cow::Owned(ref owned) => u64::try_from(owned.len()).unwrap_or(u64::MAX),
            Cow::Borrowed(_) => 0,
        },
        work,
        optional_work: 0,
        live_working_storage_bytes: 0,
        peak_working_storage_bytes: storage.peak_bytes(),
        live_optional_storage_bytes: 0,
        peak_optional_storage_bytes: 0,
    };
    ScriptsOutcome::Complete(ScriptsReport {
        edition,
        counts,
        usage,
    })
}

fn count_scripts(
    edition: Edition,
    text: &str,
    acct: &mut Accounting<'_>,
) -> Result<Vec<ScriptCount>, Exhaustion> {
    // Kept sorted by value while counting, so each scalar costs one binary search.
    let mut counts: Vec<ScriptCount> = Vec::new();
    let mut requested_cap = 0usize;
    let mut chars = text.char_indices();
    while let Some((_, scalar)) = acct.work.next_char_index(&mut chars)? {
        let scripts = edition
            .script_extensions(scalar)
            .ok_or(Exhaustion::Internal)?;
        if let [only] = scripts
            && (only.is_common() || only.is_inherited() || only.is_unknown())
        {
            continue;
        }
        match counts.binary_search_by(|entry| entry.scripts.cmp(scripts)) {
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
            .then_with(|| a.scripts.cmp(b.scripts))
    });
    Ok(counts)
}
