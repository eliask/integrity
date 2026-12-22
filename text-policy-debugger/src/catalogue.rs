#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};

use text_policy::{Edition, PackId, PresetId, RuleId};

use crate::codec::{CORE_OPTIONS, FallibleString, write_str};
use crate::generated_catalogue::{ExampleDoc, field_doc, pack_doc, rule_doc};
use crate::sha256::sha256_hex;

#[derive(Clone, Debug)]
pub(crate) struct ProviderConfig {
    pub(crate) build_id: String,
    pub(crate) artifact_sha256: Option<String>,
}

impl ProviderConfig {
    /// A build ID from the crate version and the installed edition set.
    pub(crate) fn default_for_build() -> Self {
        let mut fingerprint = format!("text-policy-debugger:{}", env!("CARGO_PKG_VERSION"),);
        for edition in Edition::installed() {
            let _ = write!(
                fingerprint,
                ":{}:{}:anatomy={}:scalar-names={}",
                edition.id(),
                edition.digest(),
                edition.unicode().has_anatomy(),
                edition.unicode().has_scalar_names()
            );
        }
        Self {
            build_id: sha256_hex(fingerprint.as_bytes()),
            artifact_sha256: None,
        }
    }
}

/// The provider, which the `capabilities` reply alone names: its build, which the page's worker
/// client holds every later worker to, and every edition it installs.
fn write_provider_identity(provider: &ProviderConfig, out: &mut FallibleString) -> fmt::Result {
    let artifact_hex = provider
        .artifact_sha256
        .as_deref()
        .unwrap_or("0000000000000000000000000000000000000000000000000000000000000000");
    out.write_str("{\"adapter\":{\"artifact_sha256\":")?;
    write_str(out, artifact_hex)?;
    out.write_str(",\"build_id\":")?;
    write_str(out, &provider.build_id)?;
    out.write_str("},\"editions\":[")?;
    for (idx, ed) in Edition::installed().iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"digest\":")?;
        write_str(out, ed.digest())?;
        out.write_str(",\"id\":")?;
        write_str(out, ed.id())?;
        out.write_char('}')?;
    }
    out.write_str("]}")
}

fn write_examples_json(examples: &[ExampleDoc], out: &mut FallibleString) -> fmt::Result {
    out.write_char('[')?;
    for (idx, ex) in examples.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"expect_verdict\":")?;
        write_str(out, ex.expect_verdict)?;
        out.write_str(",\"id\":")?;
        write_str(out, ex.id)?;
        out.write_str(",\"kind\":")?;
        write_str(out, ex.kind)?;
        out.write_str(",\"label\":")?;
        write_str(out, ex.label)?;
        out.write_str(",\"note\":")?;
        write_str(out, ex.note)?;
        out.write_str(",\"text\":")?;
        write_str(out, ex.text)?;
        out.write_char('}')?;
    }
    out.write_char(']')
}

/// The packs, the presets with the rules each sets, and every rule in execution order.
pub(crate) fn write_catalogue_json(out: &mut FallibleString) -> fmt::Result {
    out.write_str("{\"packs\":[")?;
    for (idx, &pack) in PackId::ALL.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let Some(doc) = pack_doc(pack.as_str()) else {
            return Err(fmt::Error);
        };
        out.write_str("{\"description\":")?;
        write_str(out, doc.description)?;
        out.write_str(",\"doc_target\":")?;
        write_str(out, doc.doc_target)?;
        out.write_str(",\"examples\":")?;
        write_examples_json(doc.examples, out)?;
        out.write_str(",\"id\":")?;
        write_str(out, pack.as_str())?;
        out.write_str(",\"short_label\":")?;
        write_str(out, doc.short_label)?;
        out.write_str(",\"summary\":")?;
        write_str(out, doc.summary)?;
        out.write_str(",\"title\":")?;
        write_str(out, doc.title)?;
        out.write_char('}')?;
    }

    out.write_str("],\"presets\":[")?;
    for (idx, &preset) in PresetId::ALL.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let Some(doc) = field_doc(preset.as_str()) else {
            return Err(fmt::Error);
        };
        out.write_str("{\"description\":")?;
        write_str(out, doc.description)?;
        out.write_str(",\"doc_target\":")?;
        write_str(out, doc.doc_target)?;
        out.write_str(",\"examples\":")?;
        write_examples_json(doc.examples, out)?;
        out.write_str(",\"expansion\":{")?;
        for (rule_idx, (rule, action)) in preset.expansion().iter().enumerate() {
            if rule_idx > 0 {
                out.write_char(',')?;
            }
            write_str(out, rule.as_str())?;
            out.write_char(':')?;
            write_str(out, action.as_str())?;
        }
        out.write_str("},\"id\":")?;
        write_str(out, preset.as_str())?;
        out.write_str(",\"summary\":")?;
        write_str(out, doc.summary)?;
        out.write_str(",\"title\":")?;
        write_str(out, doc.title)?;
        out.write_char('}')?;
    }

    out.write_str("],\"rules\":[")?;
    for (idx, &rule) in RuleId::ALL.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let Some(doc) = rule_doc(rule.as_str()) else {
            return Err(fmt::Error);
        };
        out.write_str("{\"description\":")?;
        write_str(out, doc.description)?;
        out.write_str(",\"doc_target\":")?;
        write_str(out, doc.doc_target)?;
        out.write_str(",\"examples\":")?;
        write_examples_json(doc.examples, out)?;
        out.write_str(",\"id\":")?;
        write_str(out, rule.as_str())?;
        if let Some(effect) = doc.repair_effect {
            out.write_str(",\"repair_effect\":")?;
            write_str(out, effect)?;
        }
        out.write_str(",\"summary\":")?;
        write_str(out, doc.summary)?;
        out.write_str(",\"supports_repair\":")?;
        out.write_str(if rule.repair_impact().is_some() {
            "true"
        } else {
            "false"
        })?;
        out.write_str(",\"title\":")?;
        write_str(out, doc.title)?;
        out.write_char('}')?;
    }
    out.write_str("]}")
}

/// Error returned when serializing the dynamic catalogue fails allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogueBuildError;

impl fmt::Display for CatalogueBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("failed to allocate catalogue JSON")
    }
}

impl std::error::Error for CatalogueBuildError {}

/// Dynamically serialize the workspace `Catalogue` JSON from `text_policy` descriptors.
pub fn demo_catalogue_json() -> Result<String, CatalogueBuildError> {
    let mut out = FallibleString::new();
    write_catalogue_json(&mut out).map_err(|_| CatalogueBuildError)?;
    Ok(out.into_string())
}

/// What the page needs before it checks text: the catalogue it lists, the caps it passes to every
/// evaluation (those text-policy gives an entry point whose largest input is the largest
/// specimen), and the provider.
pub(crate) fn write_capabilities_json(
    provider: &ProviderConfig,
    out: &mut FallibleString,
) -> fmt::Result {
    out.write_str("{\"catalogue\":")?;
    write_catalogue_json(out)?;
    write!(
        out,
        ",\"core_options\":{{\"input_bytes\":\"{}\",\"output_bytes\":\"{}\",\"storage_bytes\":\"{}\"}}",
        CORE_OPTIONS.input_bytes(),
        CORE_OPTIONS.output_bytes(),
        CORE_OPTIONS.storage_bytes()
    )?;
    out.write_str(",\"provider\":")?;
    write_provider_identity(provider, out)?;
    out.write_char('}')
}
