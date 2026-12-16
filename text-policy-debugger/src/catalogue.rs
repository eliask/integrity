#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};

use text_policy::{ACCOUNTING_EDITION, Edition, FieldId, PackId, ResolvedPolicy, RuleId};

use crate::codec::{
    FallibleString, MAX_FRAME_BYTES, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, MAX_SPECIMEN_BYTES,
    MAX_SPECIMEN_UTF16_UNITS, MAX_TRACE_EVENTS, write_known_str, write_schema, write_str,
};
use crate::generated_catalogue::{ExampleDoc, field_doc, pack_doc, rule_doc};
use crate::sha256::sha256_hex;

#[derive(Clone, Debug)]
pub(crate) struct ProviderConfig {
    pub(crate) id: String,
    pub(crate) build_id: String,
    pub(crate) artifact_sha256: Option<String>,
}

impl ProviderConfig {
    /// A build ID from the crate version and the installed edition set.
    pub(crate) fn default_for_build() -> Self {
        let mut fingerprint = format!(
            "text-policy-debugger:{}:{ACCOUNTING_EDITION}",
            env!("CARGO_PKG_VERSION"),
        );
        for edition in Edition::installed() {
            let _ = write!(
                fingerprint,
                ":{}:{}:anatomy={}:scalar-names={}",
                edition.id(),
                edition.digest(),
                edition.has_anatomy(),
                edition.has_scalar_names()
            );
        }
        Self {
            id: "text-policy-debugger".to_owned(),
            build_id: sha256_hex(fingerprint.as_bytes()),
            artifact_sha256: None,
        }
    }
}

/// The provider: its build, the algorithms it runs and every edition it installs. Each result
/// names the edition it was made with.
pub(crate) fn write_provider_identity(
    provider: &ProviderConfig,
    out: &mut FallibleString,
) -> fmt::Result {
    let installed = Edition::installed();
    let artifact_hex = provider
        .artifact_sha256
        .as_deref()
        .unwrap_or("0000000000000000000000000000000000000000000000000000000000000000");

    out.write_str("{\"adapter\":{\"artifact_sha256\":")?;
    write_str(out, artifact_hex)?;
    out.write_str(",\"build_id\":")?;
    write_str(out, &provider.build_id)?;
    out.write_str("},\"algorithms\":[")?;
    let mut algs: Vec<(&str, Option<&str>)> = vec![
        ("core@1", Some("1")),
        ("policy-document@1", Some("1")),
        (ACCOUNTING_EDITION, Some("1")),
        ("strict-decode", Some("1")),
    ];
    // The Unicode algorithms run in the version of each installed edition.
    for alg_id in [
        "uax29-grapheme",
        "uax15-nfc",
        "canonical-construction",
        "ucd-anatomy",
    ] {
        let mut versions: Vec<&str> = installed.iter().map(|e| e.unicode_version()).collect();
        versions.sort_unstable();
        versions.dedup();
        if versions.is_empty() {
            algs.push((alg_id, None));
        }
        algs.extend(versions.into_iter().map(|version| (alg_id, Some(version))));
    }
    for (idx, (alg_id, ver)) in algs.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"id\":")?;
        write_str(out, alg_id)?;
        out.write_str(",\"version\":")?;
        write_known_str(out, *ver, "edition disabled in build")?;
        out.write_char('}')?;
    }
    out.write_char(']')?;

    out.write_str(",\"data_sets\":[")?;
    for (idx, ed) in installed.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"digest\":")?;
        write_str(out, ed.digest())?;
        out.write_str(",\"id\":")?;
        write_str(out, ed.id())?;
        out.write_str(
            ",\"purpose\":\"Pinned UCD, Emoji, CLDR, anatomy, and scalar-names tables\"}",
        )?;
    }
    out.write_str("],\"editions\":[")?;
    for (idx, ed) in installed.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"digest\":")?;
        write_str(out, ed.digest())?;
        out.write_str(",\"id\":")?;
        write_str(out, ed.id())?;
        out.write_char('}')?;
    }
    out.write_char(']')?;

    out.write_str(",\"id\":")?;
    write_str(out, &provider.id)?;
    out.write_str(",\"implementation\":{\"artifact_sha256\":")?;
    write_known_str(
        out,
        provider.artifact_sha256.as_deref(),
        "assigned by outer build manifest",
    )?;
    out.write_str(",\"name\":")?;
    write_known_str(out, Some("text-policy-debugger"), "")?;
    out.write_str(",\"version\":")?;
    write_known_str(out, Some(env!("CARGO_PKG_VERSION")), "")?;
    out.write_str("},\"kind\":\"pinned-engine\"}")
}

fn write_recipe_rules_from_field(
    field: FieldId,
    force_reject: bool,
    out: &mut FallibleString,
) -> fmt::Result {
    out.write_char('{')?;
    let mut entries: Vec<_> = ResolvedPolicy::field_definition_rules(field).to_vec();
    entries.sort_by_key(|e| e.id.matcher_priority());
    for (idx, entry) in entries.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let action = if force_reject {
            "reject"
        } else {
            entry.action.as_str()
        };
        write_str(out, entry.id.as_str())?;
        out.write_str(":{\"action\":")?;
        write_str(out, action)?;
        out.write_str(",\"parameters\":{}}")?;
    }
    out.write_char('}')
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

pub(crate) fn write_catalogue_json(out: &mut FallibleString) -> fmt::Result {
    out.write_str("{\"fields\":[")?;
    for (idx, &field) in FieldId::ALL.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let Some(doc) = field_doc(field.as_str()) else {
            return Err(fmt::Error);
        };
        out.write_str("{\"description\":")?;
        write_str(out, doc.description)?;
        out.write_str(",\"doc_target\":")?;
        write_str(out, doc.doc_target)?;
        out.write_str(",\"examples\":")?;
        write_examples_json(doc.examples, out)?;
        out.write_str(",\"id\":")?;
        write_str(out, field.as_str())?;
        out.write_str(",\"summary\":")?;
        write_str(out, doc.summary)?;
        out.write_str(",\"title\":")?;
        write_str(out, doc.title)?;
        out.write_char('}')?;
    }

    out.write_str("],\"packs\":[")?;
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

    out.write_str("],\"recipes\":[")?;
    // Recipe 1: no-rules (custom unrestricted inspection policy)
    out.write_str("{\"id\":\"no-rules\",\"label\":\"No rules (unrestricted)\",\"source_policy\":{\"field\":null,\"limits\":{},\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":{},\"schema\":\"policy-document@1\"}}")?;
    // Recipe 2: minimal-nfc (custom unrestricted NFC repair only)
    out.write_str(",{\"id\":\"minimal-nfc\",\"label\":\"Minimal NFC repair\",\"source_policy\":{\"field\":null,\"limits\":{},\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":{\"non-nfc@1\":{\"action\":\"repair\",\"parameters\":{}}},\"schema\":\"policy-document@1\"}}")?;
    // Recipe 3: reject-only-prose (custom field: null with prose@1 rules set to reject)
    out.write_str(",{\"id\":\"reject-only-prose\",\"label\":\"Reject-only prose (no repairs)\",\"source_policy\":{\"field\":null,\"limits\":{},\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":")?;
    write_recipe_rules_from_field(FieldId::PROSE_V1, true, out)?;
    out.write_str(",\"schema\":\"policy-document@1\"}}")?;
    // Recipe 4: prose-with-emoji-refusal (custom field: null with prose@1 rules & unrestricted)
    out.write_str(",{\"id\":\"prose-with-emoji-refusal\",\"label\":\"Prose rules with emoji refusal (custom)\",\"source_policy\":{\"field\":null,\"limits\":{},\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":")?;
    write_recipe_rules_from_field(FieldId::PROSE_V1, false, out)?;
    out.write_str(",\"schema\":\"policy-document@1\"}}")?;

    out.write_str("],\"rules\":[")?;
    for (idx, &rule) in RuleId::ALL.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let desc = rule.descriptor();
        let Some(doc) = rule_doc(desc.id()) else {
            return Err(fmt::Error);
        };
        out.write_str("{\"description\":")?;
        write_str(out, doc.description)?;
        out.write_str(",\"doc_target\":")?;
        write_str(out, doc.doc_target)?;
        out.write_str(",\"examples\":")?;
        write_examples_json(doc.examples, out)?;
        out.write_str(",\"id\":")?;
        write_str(out, desc.id())?;
        write!(out, ",\"matcher_priority\":{}", desc.matcher_priority())?;
        out.write_str(",\"parameters\":[]")?;
        if let Some(effect) = doc.repair_effect {
            out.write_str(",\"repair_effect\":")?;
            write_str(out, effect)?;
        }
        if let Some(rp) = desc.repair_priority() {
            write!(out, ",\"repair_priority\":{rp}")?;
        }
        out.write_str(",\"summary\":")?;
        write_str(out, doc.summary)?;
        out.write_str(",\"title\":")?;
        write_str(out, doc.title)?;
        write!(
            out,
            ",\"supports_repair\":{}}}",
            if desc.is_repairable() {
                "true"
            } else {
                "false"
            }
        )?;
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

struct CapSpec<'a> {
    id: &'a str,
    available: bool,
    reason: Option<&'a str>,
    input_kinds: &'a [&'a str],
    algorithm_ids: &'a [&'a str],
    limits: &'a [(&'a str, usize)],
}

fn write_cap_entry(cap: &CapSpec<'_>, out: &mut FallibleString) -> fmt::Result {
    out.write_str("{\"algorithm_ids\":[")?;
    for (i, alg) in cap.algorithm_ids.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write_str(out, alg)?;
    }
    out.write_str("],\"id\":")?;
    write_str(out, cap.id)?;
    out.write_str(",\"input_kinds\":[")?;
    for (i, ik) in cap.input_kinds.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write_str(out, ik)?;
    }
    out.write_str("],\"limits\":{")?;
    for (i, (k, v)) in cap.limits.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write_str(out, k)?;
        write!(out, ":\"{v}\"")?;
    }
    out.write_char('}')?;
    if let Some(reason) = cap.reason {
        out.write_str(",\"reason\":")?;
        write_str(out, reason)?;
    }
    out.write_str(",\"revision\":\"0.1\",\"status\":")?;
    write_str(
        out,
        if cap.available {
            "available"
        } else {
            "unavailable"
        },
    )?;
    out.write_char('}')
}

pub(crate) fn write_capabilities_json(
    provider: &ProviderConfig,
    out: &mut FallibleString,
) -> fmt::Result {
    let installed = Edition::installed();
    let has_edition = !installed.is_empty();
    let has_anatomy = has_edition && installed.iter().all(|e| e.has_anatomy());
    let has_scalar_names = has_edition && installed.iter().all(|e| e.has_scalar_names());

    let caps = [
        CapSpec {
            id: "register-specimen",
            available: true,
            reason: None,
            input_kinds: &["bytes", "utf16-units"],
            algorithm_ids: &[],
            limits: &[
                ("max_input_bytes", MAX_SPECIMEN_BYTES),
                ("max_input_utf16_units", MAX_SPECIMEN_UTF16_UNITS),
            ],
        },
        CapSpec {
            id: "release-specimen",
            available: true,
            reason: None,
            input_kinds: &["bytes", "utf16-units"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "anatomy",
            available: has_edition && has_anatomy,
            reason: if has_edition && has_anatomy {
                None
            } else {
                Some("anatomy tables disabled in build")
            },
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &[
                "strict-decode",
                "ucd-anatomy",
                "uax29-grapheme",
                "uax15-nfc",
            ],
            limits: &[
                ("max_page_items", MAX_PAGE_ITEMS),
                ("max_response_bytes", MAX_PAGE_BYTES),
                ("max_input_bytes", MAX_SPECIMEN_BYTES),
                ("max_input_utf16_units", MAX_SPECIMEN_UTF16_UNITS),
            ],
        },
        CapSpec {
            id: "scalar-names",
            available: has_edition && has_scalar_names,
            reason: if has_edition && has_scalar_names {
                None
            } else {
                Some("scalar-names table disabled in build")
            },
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["ucd-scalar-names"],
            limits: &[],
        },
        CapSpec {
            id: "unicode-names",
            available: has_edition && has_scalar_names,
            reason: if has_edition && has_scalar_names {
                None
            } else {
                Some("scalar-names table disabled in build")
            },
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["ucd-scalar-names"],
            limits: &[],
        },
        CapSpec {
            id: "compile-policy",
            available: has_edition,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["policy-document@1", "core@1"],
            limits: &[("max_policy_bytes", 65_536)],
        },
        CapSpec {
            id: "evaluate",
            available: has_edition,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["core@1", ACCOUNTING_EDITION],
            limits: &[
                ("max_input_bytes", MAX_SPECIMEN_BYTES),
                ("max_input_utf16_units", MAX_SPECIMEN_UTF16_UNITS),
                ("max_frame_bytes", MAX_FRAME_BYTES),
            ],
        },
        CapSpec {
            id: "page",
            available: has_edition,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &[],
            limits: &[
                ("max_page_items", MAX_PAGE_ITEMS),
                ("max_response_bytes", MAX_PAGE_BYTES),
            ],
        },
        CapSpec {
            id: "read-value",
            available: true,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &[],
            limits: &[("max_response_bytes", MAX_PAGE_BYTES)],
        },
        CapSpec {
            id: "release-run",
            available: true,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "glyphs",
            available: false,
            reason: Some("Glyph shaping unavailable (no qualified shaping provider attached)"),
            input_kinds: &["decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "bidi",
            available: false,
            reason: Some(
                "UAX #9 Bidi embedding levels unavailable (bidi controls are inspected as scalars only)",
            ),
            input_kinds: &["decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "nfkc",
            available: false,
            reason: Some(
                "Pinned NFKC/NFKD compatibility normalization unavailable in current provider",
            ),
            input_kinds: &["decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "stages",
            available: has_edition,
            reason: if has_edition {
                None
            } else {
                Some("edition disabled in build")
            },
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["core@1", ACCOUNTING_EDITION],
            limits: &[
                ("max_trace_events", MAX_TRACE_EVENTS),
                ("max_frame_bytes", MAX_FRAME_BYTES),
            ],
        },
        CapSpec {
            id: "normalization",
            available: has_edition,
            reason: if has_edition {
                None
            } else {
                Some("edition disabled in build")
            },
            input_kinds: &["decoded-text"],
            algorithm_ids: &["uax15-nfc", "canonical-construction"],
            limits: &[
                ("max_page_items", MAX_PAGE_ITEMS),
                ("max_response_bytes", MAX_PAGE_BYTES),
            ],
        },
        CapSpec {
            id: "name-aliases",
            available: false,
            reason: Some("NameAliases.txt not pinned in current edition"),
            input_kinds: &["decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
    ];

    out.write_str("{\"capabilities\":[")?;
    for (idx, cap) in caps.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        write_cap_entry(cap, out)?;
    }
    out.write_str("],\"catalogue\":")?;
    write_catalogue_json(out)?;
    out.write_str(",\"provider\":")?;
    write_provider_identity(provider, out)?;
    out.write_str(",\"schema\":")?;
    write_schema(out)?;
    out.write_char('}')
}
