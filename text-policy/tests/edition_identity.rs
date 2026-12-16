//! An edition is installed for every entry point or for none. A policy that the builder makes for an
//! edition must come back with the same digest from its own `tp1:` string and from a policy
//! document, so no entry point can pair an edition with another edition's tables, and short
//! policies and builder defaults must pick the same edition.
//! [What an ID promises](../docs/policies.md#what-an-id-promises)

use text_policy::{Edition, FieldId, PolicyBuilder, PolicySpec, Repertoire, ResolvedPolicy};

fn build(edition: Option<Edition>) -> Option<ResolvedPolicy> {
    let builder = PolicyBuilder::new()
        .field(FieldId::PROSE_V1)
        .repertoire(Repertoire::unrestricted());
    match edition {
        Some(edition) => builder.edition(edition),
        None => builder,
    }
    .build()
    .ok()
}

#[test]
fn every_edition_is_installed_for_all_entry_points_or_none() {
    for &edition in Edition::SUPPORTED {
        let document = format!(
            r#"{{"schema":1,"edition":"{}","field":"prose@1","repertoire":{{"mode":"unrestricted"}}}}"#,
            edition.id()
        );
        let from_document = PolicySpec::parse(document.as_bytes())
            .and_then(|spec| spec.resolve())
            .map(|policy| policy.policy_digest_hex());
        match build(Some(edition)) {
            Some(built) => {
                let string = built.to_policy_string().unwrap_or_default();
                let from_string = ResolvedPolicy::from_policy_string(&string)
                    .map(|policy| policy.policy_digest_hex());
                let digest = built.policy_digest_hex();
                assert_eq!(
                    from_string.ok(),
                    Some(digest.clone()),
                    "the builder writes {string}"
                );
                assert_eq!(from_document.ok(), Some(digest), "{}", edition.id());
            }
            None => assert!(
                from_document.is_err(),
                "only the builder refuses {}",
                edition.id()
            ),
        }
    }
}

#[test]
fn builder_default_edition_is_the_short_policy_edition() {
    let short = ResolvedPolicy::from_policy_string("prose@1:any").map(|p| p.edition().id());
    let built = build(None).map(|p| p.edition().id());
    assert_eq!(short.ok(), built);
}
