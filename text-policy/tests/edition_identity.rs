//! An edition is installed for every entry point or for none. A policy that the builder makes for an
//! edition must come back with the same digest from its own `tp1:` string and from a policy
//! document, so no entry point can pair an edition with another edition's tables, and short
//! policies and builder defaults must pick the same edition: the newest installed one.
//! [What an ID promises](../docs/policies.md#what-an-id-promises)
#![allow(clippy::panic)]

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
fn every_installed_edition_resolves_from_the_builder_strings_and_documents() {
    for &edition in Edition::installed() {
        let document = format!(
            r#"{{"schema":1,"edition":"{}","field":"prose@1","repertoire":{{"mode":"unrestricted"}}}}"#,
            edition.id()
        );
        let from_document = PolicySpec::parse(document.as_bytes())
            .and_then(|spec| spec.resolve())
            .map(|policy| policy.policy_digest_hex());
        let Some(built) = build(Some(edition)) else {
            panic!("the builder refuses installed edition {}", edition.id());
        };
        let string = built.to_policy_string().unwrap_or_default();
        let from_string =
            ResolvedPolicy::from_policy_string(&string).map(|policy| policy.policy_digest_hex());
        let digest = built.policy_digest_hex();
        assert_eq!(
            from_string.ok(),
            Some(digest.clone()),
            "the builder writes {string}"
        );
        assert_eq!(from_document.ok(), Some(digest), "{}", edition.id());
    }
}

#[test]
fn builder_default_edition_is_the_short_policy_edition() {
    let short = ResolvedPolicy::from_policy_string("prose@1:any").map(|p| p.edition());
    let built = build(None).map(|p| p.edition());
    assert_eq!(short.ok(), built);
    assert_eq!(built, Edition::newest());
}

#[test]
fn an_edition_this_build_does_not_install_is_refused_everywhere() {
    let absent = "u99.0.0-e99.0-cldr99-r1";
    assert_eq!(Edition::from_id(absent), None);
    let document = format!(
        r#"{{"schema":1,"edition":"{absent}","field":"prose@1","repertoire":{{"mode":"unrestricted"}}}}"#
    );
    assert!(
        PolicySpec::parse(document.as_bytes())
            .and_then(|spec| spec.resolve())
            .is_err()
    );
    let string = format!("tp1:{absent}:prose@1:any:0000000000000000");
    assert!(ResolvedPolicy::from_policy_string(&string).is_err());
}
