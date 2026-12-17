//! The writing systems a text uses, from an edition's `Script_Extensions` data.

use crate::Edition;

use crate::accounting::Accounting;
use crate::admission::{DECODED_SOURCE, ORIGINAL_SOURCE};
use crate::execution::StorageAccount;
use crate::ingress::{TrackedIngressDecode, decode_ingress_tracked};
use crate::inspection::{ScriptCount, count_scripts};
use crate::{EncodingFailure, IngressConfig, Input, OperationError, Options};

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

/// Count the scripts `input` uses under `edition`, within `options`, as
/// [`Inspection::scripts`](crate::inspection::Inspection::scripts) does.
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
