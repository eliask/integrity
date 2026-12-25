//! Inspection facts: complete counts and bounded spans over the decoded original text,
//! independent of any policy decision.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use text_policy::Edition;
use text_policy::inspection::{
    CountUnit, DetailRequest, FEATURE_DIGEST_DOMAIN, FeatureKind, FeatureSelection, Inspection,
    InspectionOutcome, InspectionRequest, Vocabulary, inspect,
};
use text_policy::{
    Action, Admission, Location, OperationError, Options, PackId, PackSet, PolicyBuilder, Reason,
    Repertoire, RuleId,
};

/// Every feature, keeping up to `spans` occurrences of each.
fn plan(spans: usize) -> InspectionRequest {
    InspectionRequest::new(Edition::U18_0_2026)
        .unwrap()
        .detail(DetailRequest::NONE.occurrences(usize::MAX, spans))
}

const OPTIONS: Options = Options::for_max_input(1 << 16);

fn inspect_text(request: &InspectionRequest, text: &str) -> Inspection {
    match inspect(text, request, &OPTIONS).unwrap() {
        InspectionOutcome::Complete(inspection) => inspection,
        other @ InspectionOutcome::InvalidEncoding(..) => panic!("{text:?}: {other:?}"),
    }
}

/// Nonzero counts by feature ID.
fn counts(request: &InspectionRequest, text: &str) -> BTreeMap<String, u64> {
    inspect_text(request, text)
        .features()
        .iter()
        .filter(|feature| feature.count() > 0)
        .map(|feature| (feature.kind().to_string(), feature.count()))
        .collect()
}

fn count(counts: &BTreeMap<String, u64>, id: &str) -> u64 {
    counts.get(id).copied().unwrap_or(0)
}

fn spans(inspection: &Inspection, id: &str) -> Vec<(usize, usize)> {
    inspection
        .occurrences()
        .items()
        .iter()
        .filter(|occurrence| occurrence.feature().to_string() == id)
        .map(|occurrence| (occurrence.location().start, occurrence.location().end))
        .collect()
}

/// Nonzero rule, repertoire and exemption counts only.
fn occurrences(request: &InspectionRequest, text: &str) -> BTreeMap<String, u64> {
    counts(request, text)
        .into_iter()
        .filter(|(id, _)| {
            id.starts_with("rule/") || id.starts_with("repertoire/") || id.starts_with("exempt/")
        })
        .collect()
}

fn expect(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
    pairs.iter().map(|&(id, n)| (id.to_owned(), n)).collect()
}

const THAI_WORD_BREAK: &str = "\u{0E20}\u{0E32}\u{0E29}\u{0E32}\u{200B}\u{0E44}\u{0E17}\u{0E22}";

#[test]
fn zero_width_space_in_thai_word_break_is_a_fact_without_a_rule_match() {
    let plan = plan(8);
    let thai = counts(&plan, THAI_WORD_BREAK);
    assert_eq!(count(&thai, "exempt/invisibles@1/word-break-zwsp"), 1);
    assert_eq!(count(&thai, "prop/gc/Cf@1"), 1);
    assert_eq!(count(&thai, "script/sc/Thai@1"), 7);
    assert_eq!(count(&thai, "rule/invisibles@1"), 0);
    assert_eq!(count(&thai, "rule/paste-debris@1"), 0);

    // Between Latin letters the same scalar matches both rules that cover it, once each.
    let latin = inspect_text(&plan, "a\u{200B}b");
    assert_eq!(spans(&latin, "rule/invisibles@1"), [(1, 4)]);
    assert_eq!(spans(&latin, "rule/paste-debris@1"), [(1, 4)]);
    assert_eq!(spans(&latin, "exempt/invisibles@1/word-break-zwsp"), []);
}

#[test]
fn registered_variation_pair_passes_and_an_unregistered_selector_matches() {
    let plan = plan(8);
    // U+0030 U+FE00 is a standardized variation sequence; U+0061 U+FE00 is not.
    let registered = occurrences(&plan, "0\u{FE00}");
    assert_eq!(
        registered,
        expect(&[
            ("exempt/invisibles@1/registered-variation", 1),
            ("repertoire/arabic-script@1", 1),
            ("repertoire/east-asian-text@1", 1),
            ("repertoire/cyrillic-text@1", 1),
            ("repertoire/greek-text@1", 1),
            ("repertoire/latin-text@1", 1),
        ])
    );
    // The selector attaches to the letter, so only the invisible rule matches it.
    let unregistered = occurrences(&plan, "a\u{FE00}");
    assert_eq!(count(&unregistered, "rule/invisibles@1"), 1);
    assert_eq!(count(&unregistered, "rule/detached-marks@1"), 0);
    assert_eq!(
        count(&unregistered, "exempt/invisibles@1/registered-variation"),
        0
    );
}

#[test]
fn joiners_in_their_contexts_are_counted_by_exemption() {
    let plan = plan(8);
    // Persian "mi-khwaham": ZWNJ between a dual-joining YEH and a dual-joining KHAH.
    let persian = "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}";
    let persian = occurrences(&plan, persian);
    assert_eq!(count(&persian, "exempt/invisibles@1/joining-zwnj"), 1);
    assert_eq!(count(&persian, "rule/invisibles@1"), 0);
    // Hindi conjunct with an explicit virama followed by ZWJ.
    let hindi = "\u{0915}\u{094D}\u{200D}\u{0937}";
    let hindi = occurrences(&plan, hindi);
    assert_eq!(count(&hindi, "exempt/invisibles@1/virama-joiner"), 1);
    assert_eq!(count(&hindi, "rule/invisibles@1"), 0);
    // A family emoji's joiners are part of a listed spelling.
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    let family = occurrences(&plan, family);
    assert_eq!(count(&family, "exempt/invisibles@1/emoji-sequence"), 2);
    assert_eq!(count(&family, "rule/emoji@1"), 1);
    assert_eq!(count(&family, "rule/invisibles@1"), 0);
}

#[test]
fn superscript_in_a_unit_matches_no_rule_but_the_pack() {
    let plan = plan(8);
    let unit = counts(&plan, "5 m\u{00B2}");
    assert_eq!(count(&unit, "rule/styled-alphanumerics@1"), 0);
    // Squared, after a digit, it is a styled digit.
    assert_eq!(
        count(&counts(&plan, "5\u{00B2}"), "rule/styled-alphanumerics@1"),
        1
    );
    assert_eq!(count(&unit, "prop/gc/No@1"), 1);
    assert_eq!(count(&unit, "rule/non-nfc@1"), 0);
    assert_eq!(count(&unit, "repertoire/latin-text@1"), 1);
}

#[test]
fn an_excessive_mark_run_is_one_occurrence() {
    let plan = plan(8);
    // Eight acute accents exceed the six-mark limit by two marks but form one run, reported
    // over the marks.
    let text = format!("a{}b", "\u{0301}".repeat(8));
    let inspection = inspect_text(&plan, &text);
    assert_eq!(spans(&inspection, "rule/excessive-marks@1"), [(1, 17)]);
    let all = occurrences(&plan, &text);
    assert_eq!(count(&all, "rule/excessive-marks@1"), 1);
    assert_eq!(count(&all, "rule/non-nfc@1"), 1);
    assert_eq!(count(&all, "rule/detached-marks@1"), 0);
}

#[test]
fn a_trailing_whitespace_run_counts_once_per_rule() {
    let plan = plan(8);
    // The run matches all three rules across all four bytes. Each reports one completed span,
    // although two of their matchers announce the match early before the run ends.
    let text = "word \u{00A0}\t";
    let inspection = inspect_text(&plan, text);
    for rule in [
        "rule/line-end-whitespace@1",
        "rule/outer-whitespace@1",
        "rule/repeated-spaces@1",
    ] {
        assert_eq!(spans(&inspection, rule), [(4, 8)], "{rule}");
    }
    // U+1680 is excluded from line-end-whitespace@1 and outer-whitespace@1.
    let ogham = inspect_text(&plan, "word \u{1680}\t");
    assert_eq!(spans(&ogham, "rule/repeated-spaces@1"), [(4, 9)]);
    for rule in ["rule/line-end-whitespace@1", "rule/outer-whitespace@1"] {
        assert_eq!(spans(&ogham, rule), [(8, 9)], "{rule}");
    }
    let all = occurrences(&plan, text);
    assert_eq!(count(&all, "rule/space-variants@1"), 1);
    assert_eq!(count(&all, "rule/controls@1"), 1);
    assert_eq!(count(&all, "rule/controls-except-lf@1"), 1);
    assert_eq!(count(&all, "rule/controls-except-tab-lf@1"), 0);
    // A field that is all whitespace has one outer run.
    assert_eq!(
        count(&occurrences(&plan, "   "), "rule/outer-whitespace@1"),
        1
    );
    assert_eq!(
        count(&occurrences(&plan, " a "), "rule/outer-whitespace@1"),
        2
    );
}

#[test]
fn a_noncharacter_is_unassigned_and_counted_separately() {
    let plan = plan(8);
    let nonchar = counts(&plan, "\u{FDD0}");
    assert_eq!(count(&nonchar, "rule/unassigned@1"), 1);
    assert_eq!(count(&nonchar, "prop/gc/Cn@1"), 1);
    assert_eq!(count(&nonchar, "prop/Noncharacter_Code_Point@1"), 1);
    let reserved = counts(&plan, "\u{0378}");
    assert_eq!(count(&reserved, "rule/unassigned@1"), 1);
    assert_eq!(count(&reserved, "prop/gc/Cn@1"), 1);
    assert_eq!(count(&reserved, "prop/Noncharacter_Code_Point@1"), 0);
}

#[test]
fn a_mixed_script_word_is_one_occurrence_over_the_word() {
    let plan = plan(8);
    let text = "pay p\u{0430}ypal";
    let inspection = inspect_text(&plan, text);
    assert_eq!(spans(&inspection, "rule/mixed-script-words@1"), [(4, 11)]);
    let all = counts(&plan, text);
    assert_eq!(count(&all, "script/sc/Latn@1"), 8);
    assert_eq!(count(&all, "script/sc/Cyrl@1"), 1);
    assert_eq!(count(&all, "script/sc/Zyyy@1"), 1);
    assert_eq!(count(&all, "rule/mixed-script-words@1"), 1);
}

#[test]
fn shared_scalars_count_once_per_script_extension() {
    let plan = plan(0);
    // Arabic letters, the Arabic comma (seven scripts) and a space.
    let all = counts(&plan, "\u{0645}\u{0631}\u{060C} ");
    assert_eq!(count(&all, "script/sc/Arab@1"), 2);
    assert_eq!(count(&all, "script/sc/Zyyy@1"), 2);
    assert_eq!(count(&all, "script/scx/Arab@1"), 3);
    assert_eq!(count(&all, "script/scx/Syrc@1"), 1);
    assert_eq!(count(&all, "script/scx/Zyyy@1"), 1);
}

const SAMPLES: &[&str] = &[
    "",
    "plain ASCII text.",
    "a\u{200B}b",
    THAI_WORD_BREAK,
    "\u{0E01}\u{200B}\u{200B}\u{0E02}",
    "\u{0E01}\u{00AD}\u{200B}\u{0E02}",
    "0\u{FE00} a\u{FE00} \u{FE00}",
    "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645} \u{200C}a",
    "\u{0915}\u{094D}\u{200D}\u{0937} \u{200D}",
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
    "tag \u{E0041}\u{E0042} run",
    "5 m\u{00B2} and \u{1D400}\u{2460}",
    "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}b",
    "e\u{0301} caf\u{00E9} \u{0301}x",
    "word \u{00A0}\t",
    " leading\r\nCRLF\rCR\nLF\u{2028}LS\u{0085}",
    "\u{FDD0}\u{0378}\u{E000}",
    "pay p\u{0430}ypal \u{30C6}\u{30B9}\u{30C8}test \u{0442}\u{0435}\u{0441}\u{0442}",
    "\u{3000}\u{65E5}\u{672C} a\u{3000}b \u{1680}\u{169B}",
    "co\u{2010}op 10\u{00A0}000 \u{202E}evil\u{202C}",
    "\u{FEFF}bom \u{2060}joiner \u{00AD}soft",
    "\u{2800}\u{2800}",
    "\u{3164}",
    "\u{00C0}\u{0300}\u{0323} y\u{0323}\u{0301} \u{1EB9}\u{0301}",
    "\u{7A7A}\u{3000}\u{3000}\u{6D77} \u{3000}\u{3000}",
    "\u{AC00}\u{11A8} \u{1100}\u{1161}",
];

fn finding_spans(
    rule_or_pack: Result<RuleId, PackId>,
    text: &str,
) -> Option<BTreeSet<(usize, usize)>> {
    let builder = PolicyBuilder::new(Edition::U18_0_2026);
    let builder = match rule_or_pack {
        Ok(rule) => builder
            .action(rule, Action::Reject)
            .repertoire(Repertoire::unrestricted()),
        Err(pack) => builder.repertoire(Repertoire::packs(PackSet::single(pack))),
    };
    let policy = builder.build().unwrap();
    match policy.admit(text, &OPTIONS).unwrap() {
        Admission::Pass(_) => None,
        Admission::Refuse(refused) => {
            assert!(!refused.is_truncated(), "{text:?}");
            Some(
                refused
                    .violations()
                    .iter()
                    .filter(|violation| {
                        matches!(
                            violation.reason(),
                            Reason::Rule { .. } | Reason::OutsideRepertoire { .. }
                        )
                    })
                    .map(|violation| match violation.location() {
                        Location::Exact(span) => (span.start, span.end),
                        other => panic!("{text:?}: {other:?}"),
                    })
                    .collect(),
            )
        }
    }
}

#[test]
fn incidence_agrees_with_rejection_only_policies() {
    let plan = plan(4096);
    for text in SAMPLES {
        let inspection = inspect_text(&plan, text);
        for feature in inspection.features() {
            let (id, n) = (feature.kind().to_string(), feature.count());
            let selected = match feature.kind() {
                FeatureKind::Rule(rule) => Ok(rule),
                FeatureKind::Repertoire(pack) => Err(pack),
                _ => continue,
            };
            let spans: BTreeSet<(usize, usize)> = spans(&inspection, &id).into_iter().collect();
            assert_eq!(spans.len() as u64, n, "{text:?} {id}: distinct spans");
            match finding_spans(selected, text) {
                None => assert_eq!(n, 0, "{text:?} {id} passes the policy"),
                Some(matches) => assert_eq!(spans, matches, "{text:?} {id}"),
            }
        }
    }
}

#[test]
fn counts_do_not_depend_on_retained_spans() {
    let none = plan(0);
    let all = plan(4096);
    for text in SAMPLES {
        let without = inspect_text(&none, text);
        let with = inspect_text(&all, text);
        assert_eq!(without.features(), with.features(), "{text:?}");
        assert!(without.occurrences().items().is_empty());
        assert!(!with.occurrences().is_truncated(), "{text:?}");
        let occurs = without
            .features()
            .iter()
            .any(|feature| feature.kind().has_occurrences() && feature.count() > 0);
        assert_eq!(without.occurrences().is_truncated(), occurs, "{text:?}");
    }
    // One retained span per feature keeps the first and marks the rest as omitted.
    let one = plan(1);
    let text = "a\u{200B}b\u{200B}c";
    let inspection = inspect_text(&one, text);
    assert_eq!(spans(&inspection, "rule/invisibles@1"), [(1, 4)]);
    assert_eq!(count(&counts(&one, text), "rule/invisibles@1"), 2);
    assert!(inspection.occurrences().is_truncated());
}

/// The occurrences kept within a cap are the first of the whole list, by feature in vocabulary
/// order and then by location, although `invisibles@1` reports its exemptions, which come last,
/// before the rules after it run.
#[test]
fn kept_occurrences_are_the_first_by_feature_whatever_order_they_are_found_in() {
    let listed = |inspection: &Inspection| -> Vec<(String, usize, usize)> {
        inspection
            .occurrences()
            .items()
            .iter()
            .map(|o| {
                let at = o.location();
                (o.feature().to_string(), at.start, at.end)
            })
            .collect()
    };
    let capped = |occurrences| {
        InspectionRequest::new(Edition::U18_0_2026)
            .unwrap()
            .detail(DetailRequest::NONE.occurrences(occurrences, usize::MAX))
    };
    // Arabic letters joined across a non-joiner, three times, with a trailing space. The
    // exemptions are reported before outer-whitespace@1 runs.
    let text = "\u{0628}\u{200C}\u{0628} ".repeat(3);
    let two = capped(2).features(
        FeatureSelection::PROPERTIES
            .with_rule(RuleId::INVISIBLES_V1)
            .with_rule(RuleId::OUTER_WHITESPACE_V1),
    );
    let two = inspect_text(&two, &text);
    assert_eq!(
        listed(&two)
            .iter()
            .map(|(feature, _, _)| feature.as_str())
            .collect::<Vec<_>>(),
        [
            "rule/outer-whitespace@1",
            "exempt/invisibles@1/joining-zwnj"
        ]
    );
    assert!(two.occurrences().is_truncated());
    for text in SAMPLES.iter().copied().chain([text.as_str()]) {
        let whole = listed(&inspect_text(&capped(usize::MAX), text));
        for cap in [0, 1, 2, 3, 5, 8, 13] {
            let kept = listed(&inspect_text(&capped(cap), text));
            assert_eq!(kept, whole[..cap.min(whole.len())], "{text:?} {cap}");
        }
    }
}

#[test]
fn scalar_features_partition_the_text() {
    let plan = plan(0);
    for text in SAMPLES {
        let inspection = inspect_text(&plan, text);
        let mut categories = 0;
        let mut scripts = 0;
        for feature in inspection.features() {
            match feature.kind() {
                FeatureKind::GeneralCategory(_) => categories += feature.count(),
                FeatureKind::Script(_) => scripts += feature.count(),
                _ => {}
            }
        }
        let lengths = inspection.counts();
        assert_eq!(categories, lengths.scalars as u64, "{text:?}");
        assert_eq!(scripts, lengths.scalars as u64, "{text:?}");
        assert_eq!(lengths.bytes, text.len());
        assert_eq!(lengths.scalars, text.chars().count());
        assert_eq!(lengths.utf16_units, text.encode_utf16().count());
    }
}

#[test]
fn budgets_and_encoding_give_explicit_outcomes() {
    let plan = plan(4);
    assert_eq!(
        inspect("five!", &plan, &Options::for_max_input(4)),
        Err(OperationError::InputTooLarge {
            limit: 4,
            size: Some(5)
        })
    );
    let Ok(InspectionOutcome::InvalidEncoding(failure, ingress)) =
        inspect(&b"a\xFFb"[..], &plan, &OPTIONS)
    else {
        panic!("expected InvalidEncoding");
    };
    assert_eq!(failure.location(), 1..2);
    assert_eq!(ingress.encoding(), text_policy::SourceEncoding::Utf8);
    assert_eq!(ingress.offset_unit(), text_policy::OffsetUnit::Bytes);
    assert_eq!(ingress.consumed_signature(), None);
    // A byte-order mark is part of the original text.
    let bom = counts(&plan, "\u{FEFF}a");
    assert_eq!(count(&bom, "rule/paste-debris@1"), 1);
}

#[test]
fn vocabulary_comes_from_the_rule_registry_and_edition_data() {
    let plan = Vocabulary::new(Edition::U18_0_2026).unwrap();
    let rules: Vec<&str> = plan
        .features()
        .iter()
        .filter_map(|feature| match feature.kind() {
            FeatureKind::Rule(rule) => Some(rule.as_str()),
            _ => None,
        })
        .collect();
    let registry: Vec<&str> = RuleId::ALL.iter().map(RuleId::as_str).collect();
    assert_eq!(rules, registry);
    assert_eq!(rules.len(), 33);
    assert!(plan.unavailable().is_empty());
    let ids: BTreeSet<&str> = plan.features().iter().map(|f| f.id()).collect();
    assert_eq!(ids.len(), plan.features().len(), "feature IDs are unique");
    assert!(
        ids.iter()
            .all(|id| id.bytes().all(|b| b.is_ascii_graphic()))
    );
    let scripts = Edition::U18_0_2026.unicode().raw_scripts().count();
    let count_kind =
        |pred: fn(FeatureKind) -> bool| plan.features().iter().filter(|f| pred(f.kind())).count();
    assert_eq!(count_kind(|k| matches!(k, FeatureKind::Script(_))), scripts);
    assert_eq!(
        count_kind(|k| matches!(k, FeatureKind::ScriptExtension(_))),
        scripts
    );
    assert_eq!(
        count_kind(|k| matches!(k, FeatureKind::GeneralCategory(_))),
        29
    );
    for feature in plan.features() {
        let occurrence = matches!(
            feature.kind(),
            FeatureKind::Rule(_) | FeatureKind::Repertoire(_)
        );
        assert_eq!(feature.unit() == CountUnit::Occurrence, occurrence);
    }
    // The digest covers the canonical manifest, which lists every feature in order.
    assert_eq!(plan.feature_digest().len(), 64);
    let manifest = plan.manifest_json();
    let mut at = 0;
    for feature in plan.features() {
        let needle = format!("\"id\":\"{}\"", feature.id());
        at += manifest[at..].find(&needle).unwrap();
    }
    assert_eq!(
        Vocabulary::new(Edition::U18_0_2026)
            .unwrap()
            .feature_digest(),
        plan.feature_digest()
    );
    // The published corpus counts were made with this vocabulary, and the corpus report
    // recomputes the digest with the library's domain.
    let root = env!("CARGO_MANIFEST_DIR");
    let read = |path: &str| std::fs::read_to_string(format!("{root}/{path}")).unwrap();
    let evidence = "docs/evidence/corpus";
    assert_eq!(
        read(&format!("{evidence}/features.manifest.json")).trim_end(),
        manifest
    );
    let summary_digest = format!("\"feature_digest\":\"{}\"", plan.feature_digest());
    assert!(read(&format!("{evidence}/incidence.summary.json")).contains(&summary_digest));
    let domain = std::str::from_utf8(FEATURE_DIGEST_DOMAIN).unwrap();
    let report_domain = format!("b\"{}\\0\"", domain.trim_end_matches('\0'));
    assert!(
        read("tools/corpus/report.py").contains(&report_domain),
        "report.py must hash with {report_domain}"
    );
}
