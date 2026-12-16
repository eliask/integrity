//! An edition is installed for every entry point or for none. A policy pinned to an edition reads
//! back from its `tp1:` string with that edition and evaluates under it, whatever edition a short
//! form would expand under, so no entry point can pair an edition with another edition's tables.
//! An edition this build does not install is refused.
//! [What an ID promises](../docs/policies.md#what-an-id-promises)
#![allow(clippy::panic, clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;

use text_policy::{
    Action, Budget, Edition, Outcome, Policy, PolicyBuilder, PolicyStringErrorKind, Repertoire,
    ReportOptions, RuleId,
};

const SHORT: &str = "any:non-nfc@1=repair";

fn build(edition: Edition) -> Policy {
    PolicyBuilder::new(edition)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap()
}

#[test]
fn a_pinned_policy_reads_back_and_evaluates_under_its_own_edition() {
    for &edition in Edition::installed() {
        let built = build(edition);
        assert_eq!(built.edition(), edition);
        assert!(
            built
                .as_str()
                .starts_with(&format!("tp1:{}:any:", edition.id())),
            "{built}"
        );
        assert_eq!(Policy::parse_or_expand(SHORT, edition).unwrap(), built);

        let read = Policy::parse(built.as_str()).unwrap();
        assert_eq!(read, built);
        assert_eq!(read.edition(), edition);
        for &other in Edition::installed() {
            let typed = Policy::parse_or_expand(built.as_str(), other).unwrap();
            assert_eq!(typed.edition(), edition, "short forms use {}", other.id());
        }

        let evaluation = read.evaluate_with_options(
            "e\u{0301}",
            Budget::new()
                .with_input_bytes(64)
                .with_work(4096)
                .with_output_bytes(64),
            &ReportOptions::default(),
        );
        assert_eq!(evaluation.edition(), edition);
        let Outcome::Pass(accepted) = evaluation.outcome() else {
            panic!("expected a pass under {}: {evaluation:?}", edition.id());
        };
        assert_eq!(accepted.edition(), edition);
        assert_eq!(accepted.as_str(), "\u{E9}");
    }
}

#[test]
fn an_edition_this_build_does_not_install_is_refused() {
    let absent = "u99.0.0-e99.0-cldr99-r1";
    assert_eq!(Edition::from_id(absent), None);
    let body = format!("tp1:{absent}:any:non-nfc@1=repair");
    let check: String = sha256::sha256(body.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let pinned = format!("{body}:{check}");
    let error = Policy::parse(&pinned).unwrap_err();
    assert_eq!(error.kind(), PolicyStringErrorKind::UnsupportedEdition);
    assert_eq!(&pinned[error.span()], absent);
}
