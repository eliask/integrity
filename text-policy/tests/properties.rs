#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;
use json::{JcsValue, ParseLimits};
#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;
use sha256::{Sha256, hex_digest};

mod support {
    pub mod coordinates;
    pub mod replay;
}

use support::coordinates::Place;
use support::replay::{RawReplayRecord, Replay, replay_raw};

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use bounded_unicode::{MajorCategory, ScalarClasses};
use text_policy::Edition;
use text_policy::inspection::{DetailRequest, InspectionOutcome, InspectionRequest, inspect};
use text_policy::{
    Accepted, Action, Admission, Attribution, BomMode, CheckPoint, ConflictCause, Direction,
    EncodingErrorKind, Input, LimitBounds, Location, OperationError, Options, PackId, PackSet,
    Policy, PolicyBuilder, PresetId, Reason, Refused, RepairImpact, RepairLedger, Repertoire,
    Resource, RuleId, SourceEncoding, Subject, Unit,
};
use unicode_normalization::UnicodeNormalization;

type TestResult = Result<(), String>;

const PACKS: [PackId; 4] = [
    PackId::LATIN_TEXT,
    PackId::GREEK_TEXT,
    PackId::CYRILLIC_TEXT,
    PackId::EAST_ASIAN_TEXT,
];

const PACK_COMBINATIONS: usize = 1 << PACKS.len();

const GENEROUS: Options = Options::for_max_input(16_384);

fn pack_set_for_mask(mask: usize) -> Result<PackSet, String> {
    let packs = PACKS
        .iter()
        .enumerate()
        .filter(|(idx, _)| (mask & (1usize << *idx)) != 0)
        .map(|(_, &pack)| pack);
    PackSet::new(packs).map_err(|err| format!("PackSet::new({mask}) failed: {err:?}"))
}

fn preset_policy_for_mask(preset: PresetId, mask: usize) -> Result<Policy, String> {
    let packs = pack_set_for_mask(mask)?;
    PolicyBuilder::new(Edition::U18)
        .preset(preset)
        .repertoire(Repertoire::packs(packs))
        .build()
        .map_err(|err| format!("build {preset} with pack mask {mask} failed: {err:?}"))
}

/// `policy`'s admission of `input` under generous caps.
fn admit<'a>(policy: &Policy, input: impl Into<Input<'a>>) -> Result<Admission<'a>, String> {
    policy
        .admit(input, &GENEROUS)
        .map_err(|err| err.to_string())
}

/// The text `policy` accepts from `input` under generous caps, or `None` when it refuses.
fn accepted<'a>(
    policy: &Policy,
    input: impl Into<Input<'a>>,
) -> Result<Option<Accepted<'a>>, String> {
    Ok(match admit(policy, input)? {
        Admission::Pass(accepted) => Some(accepted),
        Admission::Refuse(_) => None,
    })
}

/// Each kept violation as `subject location`, such as `controls E[0,1)`, with ` conflict`
/// after the subject of a repair conflict.
fn witnesses(refused: &Refused) -> Vec<String> {
    refused
        .violations()
        .iter()
        .map(|violation| {
            let subject = match violation.reason().subject() {
                Subject::Encoding => "encoding".to_owned(),
                Subject::Rule(rule) => rule.as_str().to_owned(),
                Subject::Repertoire => "repertoire".to_owned(),
                Subject::Limit { unit, direction } => {
                    format!("{}:{}", unit.id(), direction.id())
                }
                other => format!("{other:?}"),
            };
            let conflict = match violation.reason() {
                Reason::RepairConflict { .. } => " conflict",
                _ => "",
            };
            let span = |span: Range<usize>| format!("[{},{})", span.start, span.end);
            let location = match violation.location() {
                Location::Exact(exact) => format!("E{}", span(exact)),
                Location::Disjoint(spans) => {
                    format!("D{}", spans.iter().map(span).collect::<String>())
                }
                Location::Covering(covering) => format!("C{}", span(covering)),
                Location::WholeField => "field".to_owned(),
            };
            format!("{subject}{conflict} {location}")
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LedgerEntrySnapshot {
    rule: RuleId,
    impact: Option<RepairImpact>,
    start: usize,
    end: usize,
    replacement: String,
    final_span: Option<Range<usize>>,
}

/// An admission without its original locations, which depend on the input's encoding: a pass's
/// output and ledger in output coordinates, or a refusal's stage and the reasons of its
/// violations in order.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AdmissionSnapshot {
    Pass {
        output: Vec<u8>,
        ledger: Vec<LedgerEntrySnapshot>,
    },
    Refuse {
        at: CheckPoint,
        reasons: Vec<Reason>,
        total: u64,
    },
}

type IngressForm<'a> = (
    &'static str,
    Input<'a>,
    SourceEncoding,
    Option<Range<usize>>,
);
type MalformedIngressCase<'a> = (
    &'static str,
    Input<'a>,
    EncodingErrorKind,
    Range<usize>,
    Option<Range<usize>>,
);

fn snapshot(admission: &Admission<'_>) -> AdmissionSnapshot {
    match admission {
        Admission::Pass(acc) => {
            let ledger = acc
                .repairs()
                .iter()
                .map(|rec| {
                    let range = rec.before();
                    LedgerEntrySnapshot {
                        rule: rec.rule(),
                        impact: rec.rule().repair_impact(),
                        start: range.start,
                        end: range.end,
                        replacement: rec.replacement().to_owned(),
                        final_span: rec.surviving(),
                    }
                })
                .collect();
            AdmissionSnapshot::Pass {
                output: acc.as_str().as_bytes().to_vec(),
                ledger,
            }
        }
        Admission::Refuse(refused) => AdmissionSnapshot::Refuse {
            at: refused.at(),
            reasons: refused
                .violations()
                .iter()
                .map(|violation| *violation.reason())
                .collect(),
            total: refused.total(),
        },
    }
}

fn encode_utf16_le(text: &str, with_bom: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if with_bom {
        out.extend_from_slice(&[0xFF, 0xFE]);
    }
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn encode_utf16_be(text: &str, with_bom: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if with_bom {
        out.extend_from_slice(&[0xFE, 0xFF]);
    }
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_be_bytes());
    }
    out
}

fn encode_utf8_bom(text: &str) -> Vec<u8> {
    let mut out = vec![0xEF, 0xBB, 0xBF];
    out.extend_from_slice(text.as_bytes());
    out
}

fn pack_union_corpus() -> Vec<&'static str> {
    vec![
        "",
        "hello world",
        "Hyvää päivää, ystävä!",
        "e\u{0301}",
        "hy\u{00AD}phen\u{00A0}e\u{0301}",
        "a\u{200B}\r \n",
        "\t\u{00A0}a\u{2010}e\u{0301} \r\n",
        "Καλημέρα σας, πώς είστε;",
        "α\u{0301}β",
        "Всё хорошо, ещё увидимся.",
        "Українська мова єднає, ґанок біля хати.",
        "今天我们一起学习中文。",
        "二〇二六年に会いましょう。",
        "안녕하세요! 같이 한글을 읽어요.",
        "ㄱ자 모양",
        "「おはよう」\u{3000}みんな",
        "Tシャツ iPhone用 K팝",
        "p\u{0430}ypal",
        "A漢한",
        "a  b",
        "a\nb",
        " \t ",
        "a \u{0301}",
        "a\u{202E}b",
        "\x00abc",
        "\u{212A}",
        "\u{E000}",
        "\u{0378}",
        "😀",
        "a \u{0301} \n",
        "Kalāʻau",
        "𠮷田",
        "𠮷\u{3000}田",
        "สวัสดี\u{200B}ครับ",
        "#\u{FE0F}\u{20E3}",
        "\u{2800}",
        "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
        " \u{0E33}\u{3000}",
        "a \u{0EB3} \nb",
        "a \u{FF9E} \n",
        "\u{00A0}\u{1F3FB}\u{2009}",
        "กำ",
        "ກຳ",
        "ｶﾞ",
        "👍🏻",
    ]
}

// 1. Pack union never turns Pass into Refuse.
#[test]
fn pack_union_never_turns_pass_into_refuse() -> TestResult {
    let corpus = pack_union_corpus();

    for &preset in PresetId::ALL {
        let profiles: Vec<Policy> = (1..PACK_COMBINATIONS)
            .map(|mask| preset_policy_for_mask(preset, mask))
            .collect::<Result<_, _>>()?;

        for &input in &corpus {
            let mut snapshots = Vec::with_capacity(profiles.len());
            for profile in &profiles {
                snapshots.push(snapshot(&admit(profile, input)?));
            }

            for (idx, snap) in snapshots.iter().enumerate() {
                let AdmissionSnapshot::Pass { output, .. } = snap else {
                    continue;
                };
                let mask = idx + 1;
                for bit in 0..PACKS.len() {
                    if (mask & (1usize << bit)) != 0 {
                        continue;
                    }
                    let expanded_mask = mask | (1usize << bit);
                    let Some(expanded_snap) = snapshots.get(expanded_mask - 1) else {
                        return Err(format!("missing snapshot for mask {expanded_mask}"));
                    };
                    match expanded_snap {
                        AdmissionSnapshot::Pass {
                            output: expanded_out,
                            ..
                        } => {
                            assert_eq!(
                                expanded_out,
                                output,
                                "{preset}: adding pack {} changed output for {input:?} (mask {mask} -> {expanded_mask})",
                                PACKS.get(bit).map_or("?", |p| p.as_str())
                            );
                        }
                        other @ AdmissionSnapshot::Refuse { .. } => {
                            return Err(format!(
                                "{preset}: adding pack {} turned Pass into {other:?} for {input:?} (mask {mask} -> {expanded_mask})",
                                PACKS.get(bit).map_or("?", |p| p.as_str())
                            ));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

// 2. Idempotence for named fields and documented custom counterexample.
#[test]
fn idempotence_for_named_fields_and_custom_counterexample() -> TestResult {
    let corpus = pack_union_corpus();

    for &preset in PresetId::ALL {
        for mask in 1..PACK_COMBINATIONS {
            let profile = preset_policy_for_mask(preset, mask)?;
            for &input in &corpus {
                let Some(acc) = accepted(&profile, input)? else {
                    continue;
                };
                let accepted_str = acc.as_str();

                // Re-enter with the same caps.
                let Admission::Pass(re_acc) = admit(&profile, accepted_str)? else {
                    return Err(format!(
                        "{preset} mask={mask} re-entry refused: {:?}",
                        admit(&profile, accepted_str)?
                    ));
                };
                assert_eq!(re_acc.as_str().as_bytes(), accepted_str.as_bytes());
                assert!(re_acc.repairs().is_empty());
            }
        }
    }

    // Unrestricted field profiles (prose, label): idempotent on all accepted outputs,
    // and "a \u{0301} \n" is refused on the first pass of unrestricted prose by detached-marks.
    for &preset in PresetId::ALL {
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .map_err(|err| format!("build unrestricted {preset} failed: {err:?}"))?;

        for &input in &corpus {
            let admission = admit(&profile, input)?;
            if preset == PresetId::PROSE && input == "a \u{0301} \n" {
                match &admission {
                    Admission::Refuse(refused) => {
                        assert_eq!(refused.at(), CheckPoint::Candidate);
                        assert_eq!(witnesses(refused), ["detached-marks@1 E[2,4)"]);
                    }
                    other @ Admission::Pass(_) => {
                        return Err(format!(
                            "prose unrestricted on \"a \\u{{0301}} \\n\": expected detached-marks refusal, got {other:?}"
                        ));
                    }
                }
            }

            let Admission::Pass(acc) = admission else {
                continue;
            };
            let accepted_str = acc.as_str();

            let Admission::Pass(re_acc) = admit(&profile, accepted_str)? else {
                return Err(format!(
                    "{preset} unrestricted re-entry refused on {input:?}: {:?}",
                    admit(&profile, accepted_str)?
                ));
            };
            assert_eq!(re_acc.as_str().as_bytes(), accepted_str.as_bytes());
            assert!(re_acc.repairs().is_empty());
        }
    }

    // Known documented exception: unrestricted custom repair(line-end-whitespace) on "a \u{0301} \n".
    let custom = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
        .build()
        .map_err(|err| format!("build custom policy failed: {err:?}"))?;

    let sample = "a \u{0301} \n";
    let first = admit(&custom, sample)?;
    let Admission::Pass(first_acc) = first else {
        return Err(format!("expected first custom pass, got {first:?}"));
    };
    assert_eq!(first_acc.as_str(), "a \u{0301}\n");
    assert_eq!(first_acc.repairs().len(), 1);

    match admit(&custom, first_acc.as_str())? {
        Admission::Refuse(refused) => {
            assert_eq!(
                refused.at(),
                CheckPoint::Repair(RuleId::LINE_END_WHITESPACE)
            );
            assert_eq!(
                witnesses(&refused),
                ["line-end-whitespace@1 conflict D[0,1)[2,4)"]
            );
            assert_eq!(
                refused
                    .violations()
                    .first()
                    .map(|violation| *violation.reason()),
                Some(Reason::RepairConflict {
                    id: RuleId::LINE_END_WHITESPACE,
                    cause: ConflictCause::ChangesGraphemeSegmentation,
                })
            );
        }
        other @ Admission::Pass(_) => {
            return Err(format!(
                "expected RepairConflict on re-entry, got {other:?}"
            ));
        }
    }

    Ok(())
}

/// Whether two admissions are the same apart from a refusal's diagnostic.
fn same_apart_from_diagnostic(a: &Admission<'_>, b: &Admission<'_>) -> bool {
    match (a, b) {
        (Admission::Pass(a), Admission::Pass(b)) => a == b,
        (Admission::Refuse(a), Admission::Refuse(b)) => {
            a.at() == b.at()
                && a.violations() == b.violations()
                && a.total() == b.total()
                && a.counts().eq(b.counts())
                && a.ingress() == b.ingress()
        }
        _ => false,
    }
}

// 3. The detail a call keeps, a refusal's refused text or an inspection's occurrences,
// characters and scalar table, never changes its result and never causes a capacity error.
#[test]
fn detail_kept_never_changes_the_result_or_causes_a_capacity_error() -> TestResult {
    let profile_a = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(16),
            },
        )
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let counts_only = InspectionRequest::new(Edition::U18).map_err(|e| format!("{e:?}"))?;
    let detailed = counts_only.detail(
        DetailRequest::NONE
            .occurrences(usize::MAX, usize::MAX)
            .characters(usize::MAX)
            .skip_plain_whitespace(false)
            .scalars(usize::MAX),
    );

    // Under each storage cap, a call with detail finishes exactly when the call without it does,
    // and both match the result under generous caps.
    let inputs = [
        "e\u{0301} ok",
        "a\r\u{200B}b",
        "\x03\u{202E}x",
        "a \u{0301}",
        "12345678901234567",
        "p\u{0430}ypal",
    ];
    let generous = Options::for_max_input(256).with_output_bytes(256);
    let storage_error = |storage| OperationError::Capacity {
        resource: Resource::Storage,
        limit: storage,
    };
    for &input in &inputs {
        let base = profile_a
            .admit(input, &generous)
            .map_err(|err| err.to_string())?;
        let base_counts =
            match inspect(input, &counts_only, &generous).map_err(|err| err.to_string())? {
                InspectionOutcome::Complete(inspection) => inspection,
                other @ InspectionOutcome::InvalidEncoding(..) => {
                    return Err(format!("{input:?}: {other:?}"));
                }
            };

        for storage in [0u64, 64, 256, 1024, 4096, 65_536] {
            let options = generous.with_storage_bytes(storage);
            let plain = profile_a.admit(input, &options);
            let asked = profile_a.admit(input, &options.with_diagnostic(true));
            match (plain, asked) {
                (Ok(plain), Ok(asked)) => {
                    assert_eq!(plain, base, "{input:?} at storage={storage}");
                    assert!(
                        same_apart_from_diagnostic(&asked, &base),
                        "the diagnostic changed the admission at storage={storage} for {input:?}"
                    );
                    // A preliminary repair that fails leaves no refused text to keep.
                    if let Admission::Refuse(refused) = &asked {
                        assert_eq!(
                            refused.diagnostic().is_some(),
                            matches!(refused.at(), CheckPoint::Candidate | CheckPoint::Output),
                            "{input:?}"
                        );
                    }
                }
                (Err(plain), Err(asked)) => {
                    assert!(storage < 65_536, "{input:?}: {plain}");
                    assert_eq!(plain, storage_error(storage), "{input:?}");
                    assert_eq!(asked, storage_error(storage), "{input:?}");
                }
                (plain, asked) => {
                    return Err(format!(
                        "{input:?} at storage={storage}: without the diagnostic {plain:?}, with it {asked:?}"
                    ));
                }
            }

            let plain = inspect(input, &counts_only, &options);
            let kept = inspect(input, &detailed, &options);
            match (plain, kept) {
                (Ok(InspectionOutcome::Complete(plain)), Ok(InspectionOutcome::Complete(kept))) => {
                    assert_eq!(plain, base_counts, "{input:?} at storage={storage}");
                    assert_eq!(kept.counts(), plain.counts(), "{input:?}");
                    assert_eq!(kept.features(), plain.features(), "{input:?}");
                    assert_eq!(kept.scripts(), plain.scripts(), "{input:?}");
                    assert_eq!(kept.ingress(), plain.ingress(), "{input:?}");
                    assert!(
                        kept.scalars().is_some_and(|table| !table.is_truncated()),
                        "{input:?}"
                    );
                }
                (Err(plain), Err(kept)) => {
                    assert!(storage < 65_536, "{input:?}: {plain}");
                    assert_eq!(plain, storage_error(storage), "{input:?}");
                    assert_eq!(kept, storage_error(storage), "{input:?}");
                }
                (plain, kept) => {
                    return Err(format!(
                        "{input:?} at storage={storage}: counts only {plain:?}, with detail {kept:?}"
                    ));
                }
            }
        }
    }

    Ok(())
}

// 4 & 5. Any storage cap that lets admission finish gives the same admission, across ingress
// forms; a smaller cap gives the storage capacity error.
#[test]
fn decision_monotonicity_and_output_stability_across_budgets() -> TestResult {
    let valid_profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR, Action::Repair)
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .action(RuleId::NON_NFC, Action::Repair)
        .action(RuleId::CONTROLS, Action::Reject)
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(16),
            },
        )
        .build()
        .map_err(|e| format!("{e:?}"))?;

    let conflict_profile = preset_policy_for_mask(PresetId::PROSE, 1)?;
    let limit_max_profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR, Action::Repair)
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(2),
            },
        )
        .limit(
            Unit::Utf16Units,
            LimitBounds {
                min: None,
                max: Some(1),
            },
        )
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let limit_min_profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: Some(2),
                max: None,
            },
        )
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(2),
                max: None,
            },
        )
        .build()
        .map_err(|e| format!("{e:?}"))?;

    let cases: [(&str, &str, &Policy); 6] = [
        ("valid_unchanged", "hello", &valid_profile),
        ("repaired", "a\r\u{200B}e\u{0301}b", &valid_profile),
        ("rule_refused", "a\r\u{0344}", &valid_profile),
        ("conflict_refused", "a \u{0301}", &conflict_profile),
        ("max_limit_refused", "ab\rc", &limit_max_profile),
        ("min_limit_refused", "a", &limit_min_profile),
    ];

    for (case_name, text, profile) in cases {
        let units: Vec<u16> = text.encode_utf16().collect();
        let le = encode_utf16_le(text, false);
        let be = encode_utf16_be(text, false);
        let forms = [
            ("str", Input::str(text)),
            ("utf8", Input::utf8_bytes(text.as_bytes())),
            ("utf16le", Input::utf16_le_bytes(&le)),
            ("utf16be", Input::utf16_be_bytes(&be)),
            ("utf16units", Input::utf16_units(&units)),
        ];

        for (form_name, input) in forms {
            // Sweep the storage cap: every cap below the first decision refuses with no result.
            let mut storage_steps: Vec<u64> = (0..=16).map(|i| i * 16).collect();
            storage_steps.extend([320, 512, 1024, 4096, 65_536]);

            let mut decided: Option<Admission<'_>> = None;

            for &ws_bytes in &storage_steps {
                let options = Options::for_max_input(512)
                    .with_output_bytes(512)
                    .with_storage_bytes(ws_bytes);

                let admission = match profile.admit(input, &options) {
                    Err(err) => {
                        assert_eq!(
                            err,
                            OperationError::Capacity {
                                resource: Resource::Storage,
                                limit: ws_bytes,
                            },
                            "{case_name}/{form_name}"
                        );
                        assert!(
                            decided.is_none(),
                            "{case_name}/{form_name}: regressed to {err} at ws={ws_bytes}"
                        );
                        continue;
                    }
                    Ok(admission) => admission,
                };

                if let Some(prev) = &decided {
                    assert_eq!(prev, &admission, "{case_name}/{form_name} at ws={ws_bytes}");
                } else {
                    decided = Some(admission);
                }
            }
            assert!(
                decided.is_some(),
                "{case_name}/{form_name}: storage sweep never reached a decision"
            );
        }
    }

    Ok(())
}

/// The repair passes in `core-1.md` "Repair priority" order.
const REPAIR_ORDER: [RuleId; 15] = [
    RuleId::CR,
    RuleId::CONTROLS_EXCEPT_LF,
    RuleId::SOFT_HYPHENS,
    RuleId::DIRECTION_MARKS,
    RuleId::PASTE_DEBRIS,
    RuleId::WORD_JOINERS,
    RuleId::SPACE_VARIANTS,
    RuleId::IDEOGRAPHIC_SPACE,
    RuleId::HYPHEN_VARIANTS,
    RuleId::LINE_END_WHITESPACE,
    RuleId::OUTER_WHITESPACE,
    RuleId::REPEATED_SPACES,
    RuleId::LATIN_LIGATURES,
    RuleId::APOSTROPHE_VARIANTS,
    RuleId::NON_NFC,
];

// Helper for verifying pass-by-pass splice reconstructability and edits-only-inside-repairs.
fn verify_ledger_splice_invariants(
    decoded_x: &str,
    accepted_y: &str,
    ledger: &RepairLedger,
    policy: &Policy,
) -> TestResult {
    let replayed = ledger
        .replay(decoded_x, policy)
        .map_err(|err| format!("ledger.replay failed on {decoded_x:?}: {err:?}"))?;
    assert_eq!(replayed, accepted_y);

    let raw_records: Vec<RawReplayRecord> = ledger.iter().map(Into::into).collect();
    let raw_replayed = replay_raw(&raw_records, decoded_x, policy)
        .map_err(|err| format!("replay_raw failed on {decoded_x:?}: {err:?}"))?;
    assert_eq!(raw_replayed, accepted_y);

    // Track for every byte in `current` whether it originated untouched at `Some(orig_byte_idx)`
    // or was produced by a repair replacement (`None`).
    let mut current = decoded_x.to_owned();
    let mut origin_map: Vec<Option<usize>> = (0..decoded_x.len()).map(Some).collect();
    let mut consumed_orig_bytes = vec![false; decoded_x.len()];

    let mut idx = 0usize;
    let mut last_prio = None;
    while let Some(first_rec) = ledger.get(idx) {
        let rule = first_rec.rule();
        let prio = REPAIR_ORDER
            .iter()
            .position(|&repair| repair == rule)
            .ok_or_else(|| format!("non-repairable rule {rule} in ledger"))?;
        assert!(
            last_prio.is_none_or(|last| prio > last),
            "repair groups out of priority order"
        );
        last_prio = Some(prio);

        let mut next_text = String::new();
        let mut next_origin: Vec<Option<usize>> = Vec::new();
        let mut cursor = 0usize;
        let mut first_in_group = true;

        while let Some(rec) = ledger.get(idx) {
            if rec.rule() != rule {
                break;
            }
            let range = rec.before();
            assert!(!range.is_empty(), "empty before range for {rule}");
            assert!(
                range.end <= current.len(),
                "before range {range:?} out of bounds {}",
                current.len()
            );
            assert!(current.is_char_boundary(range.start));
            assert!(current.is_char_boundary(range.end));
            if first_in_group {
                assert!(range.start >= cursor);
                first_in_group = false;
            } else {
                assert!(
                    range.start > cursor,
                    "uncoalesced or overlapping records in {rule}: {cursor} vs {range:?}"
                );
            }

            let untouched_slice = current
                .get(cursor..range.start)
                .ok_or_else(|| "slice out of bounds".to_owned())?;
            next_text.push_str(untouched_slice);
            let untouched_origins = origin_map
                .get(cursor..range.start)
                .ok_or_else(|| "origin slice out of bounds".to_owned())?;
            next_origin.extend_from_slice(untouched_origins);

            let replaced_origins = origin_map
                .get(range.start..range.end)
                .ok_or_else(|| "replaced origin slice out of bounds".to_owned())?;
            for orig_opt in replaced_origins {
                if let Some(orig_pos) = *orig_opt
                    && let Some(slot) = consumed_orig_bytes.get_mut(orig_pos)
                {
                    *slot = true;
                }
            }

            next_text.push_str(rec.replacement());
            next_origin.resize(next_origin.len() + rec.replacement().len(), None);
            cursor = range.end;
            idx += 1;
        }

        let tail_slice = current
            .get(cursor..)
            .ok_or_else(|| "tail slice out of bounds".to_owned())?;
        next_text.push_str(tail_slice);
        let tail_origins = origin_map
            .get(cursor..)
            .ok_or_else(|| "tail origin slice out of bounds".to_owned())?;
        next_origin.extend_from_slice(tail_origins);

        current = next_text;
        origin_map = next_origin;
    }

    assert_eq!(current, accepted_y);
    assert_eq!(origin_map.len(), accepted_y.len());

    // Every surviving untouched byte matches decoded_x verbatim and stays strictly ascending.
    let mut prev_orig: Option<usize> = None;
    let mut survived_orig = vec![false; decoded_x.len()];
    for (out_pos, orig_opt) in origin_map.iter().enumerate() {
        if let Some(orig_pos) = *orig_opt {
            assert_eq!(
                accepted_y.as_bytes().get(out_pos),
                decoded_x.as_bytes().get(orig_pos),
                "untouched byte mismatch at out={out_pos}, orig={orig_pos}"
            );
            if let Some(prev) = prev_orig {
                assert!(orig_pos > prev, "surviving origin order reversed");
            }
            prev_orig = Some(orig_pos);
            if let Some(slot) = survived_orig.get_mut(orig_pos) {
                *slot = true;
            }
        }
    }

    // Every original byte either survived verbatim OR was inside a repaired span.
    for orig_pos in 0..decoded_x.len() {
        let survived = survived_orig.get(orig_pos).copied().unwrap_or(false);
        let consumed = consumed_orig_bytes.get(orig_pos).copied().unwrap_or(false);
        assert!(
            survived ^ consumed,
            "original byte {orig_pos} must be exclusively survived or repaired (survived={survived}, consumed={consumed})"
        );
    }

    // Every surviving range of a repair points to valid UTF-8 boundaries in accepted_y.
    for rec in ledger {
        if let Some(range) = rec.surviving() {
            assert!(
                accepted_y.get(range.clone()).is_some(),
                "surviving range {range:?} invalid on {accepted_y:?}"
            );
        }
    }

    Ok(())
}

// 6. Reconstructability and edits only inside repairs.
#[test]
fn reconstructability_and_edits_only_inside_repairs() -> TestResult {
    let prose = preset_policy_for_mask(PresetId::PROSE, 1)?;
    let label = preset_policy_for_mask(PresetId::LABEL, 1)?;
    let label_strip = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
        .bom(BomMode::StripEncodedSignature)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let custom_nfc = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::SPACE_VARIANTS, Action::Repair)
        .action(RuleId::NON_NFC, Action::Repair)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    let inputs = [
        "plain ascii",
        "a\u{200B}\r \n",
        "\t\u{00A0}a\u{2010}e\u{0301} \r\n",
        "a\u{00A0}\u{200B}\u{2009}\r",
        "\r\u{200B} \ta\u{00A0}",
        "a\u{00A0}\r \u{202F}\r\n",
        "\u{00A0}\u{0315}\u{0300}",
        "q\u{0315}\u{0300}\u{0345}",
        "e\u{0301}e\u{0301}",
        "hy\u{00AD}phen\u{00A0}e\u{0301} \r\n\t ",
        "\r\r\r\r",
        "a\rb\rc\u{200B}d",
    ];

    for profile in [&prose, &label, &label_strip, &custom_nfc] {
        for &decoded_x in &inputs {
            let units: Vec<u16> = decoded_x.encode_utf16().collect();
            let le = encode_utf16_le(decoded_x, false);
            let be = encode_utf16_be(decoded_x, false);

            let forms = [
                Input::str(decoded_x),
                Input::utf8_bytes(decoded_x.as_bytes()),
                Input::utf16_le_bytes(&le),
                Input::utf16_be_bytes(&be),
                Input::utf16_units(&units),
            ];

            for input in forms {
                if let Some(acc) = accepted(profile, input)? {
                    verify_ledger_splice_invariants(
                        decoded_x,
                        acc.as_str(),
                        acc.repairs(),
                        profile,
                    )?;
                }
            }
        }
    }

    Ok(())
}

fn native_scalar_boundaries(
    decoded: &str,
    encoding: SourceEncoding,
    consumed_sig: Option<Range<usize>>,
) -> BTreeSet<usize> {
    let base = consumed_sig.map_or(0, |s| s.end);
    let mut bounds = BTreeSet::new();
    let mut pos = base;
    bounds.insert(pos);
    for ch in decoded.chars() {
        let step = match encoding {
            SourceEncoding::Utf8 => ch.len_utf8(),
            SourceEncoding::Utf16Native => ch.len_utf16(),
            SourceEncoding::Utf16Le | SourceEncoding::Utf16Be => ch.len_utf16() * 2,
            _ => 0,
        };
        pos = pos.saturating_add(step);
        bounds.insert(pos);
    }
    bounds
}

/// Check a repair's source or a violation's location in the original input: one or more
/// nonempty ranges after the consumed signature, on the native scalar boundaries.
fn assert_native_char_attribution(
    place: &Place,
    bounds: &BTreeSet<usize>,
    consumed_sig: Option<Range<usize>>,
    context: &str,
) -> TestResult {
    let min_start = consumed_sig.map_or(0, |s| s.end);
    let spans = match place {
        Place::Exact(span) | Place::Covering(span) => std::slice::from_ref(span),
        Place::Disjoint(spans) => spans.as_slice(),
        Place::WholeField => return Err(format!("{context}: unexpected location {place:?}")),
    };
    for span in spans {
        assert!(span.start < span.end, "{context}: empty span {span:?}");
        assert!(
            span.start >= min_start,
            "{context}: span {span:?} overlaps consumed signature"
        );
        assert!(
            bounds.contains(&span.start) && bounds.contains(&span.end),
            "{context}: span {span:?} does not respect decoded scalar boundaries {bounds:?}"
        );
    }
    Ok(())
}

// 7. Mandatory attribution contracts.
#[test]
fn mandatory_attribution_contracts() -> TestResult {
    let prose = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
        .bom(BomMode::StripEncodedSignature)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    // Check repairs and Rule / Repertoire / RepairConflict refusals across all 5 ingress forms (+ BOM).
    let texts = [
        "a\u{200B}\r \n",
        "e\u{0301} 😀",
        "\x03a\u{202E}",
        "p\u{0430}ypal",
        "a \u{0301}",
        "\u{212A}",
    ];

    for &text in &texts {
        let u8_bom = encode_utf8_bom(text);
        let le_plain = encode_utf16_le(text, false);
        let le_bom = encode_utf16_le(text, true);
        let be_plain = encode_utf16_be(text, false);
        let be_bom = encode_utf16_be(text, true);
        let units: Vec<u16> = text.encode_utf16().collect();

        let cases: [IngressForm<'_>; 8] = [
            ("str", Input::str(text), SourceEncoding::Utf8, None),
            (
                "utf8",
                Input::utf8_bytes(text.as_bytes()),
                SourceEncoding::Utf8,
                None,
            ),
            (
                "utf8_bom",
                Input::utf8_bytes(&u8_bom),
                SourceEncoding::Utf8,
                Some(0..3),
            ),
            (
                "utf16le",
                Input::utf16_le_bytes(&le_plain),
                SourceEncoding::Utf16Le,
                None,
            ),
            (
                "utf16le_bom",
                Input::utf16_le_bytes(&le_bom),
                SourceEncoding::Utf16Le,
                Some(0..2),
            ),
            (
                "utf16be",
                Input::utf16_be_bytes(&be_plain),
                SourceEncoding::Utf16Be,
                None,
            ),
            (
                "utf16be_bom",
                Input::utf16_be_bytes(&be_bom),
                SourceEncoding::Utf16Be,
                Some(0..2),
            ),
            (
                "utf16units",
                Input::utf16_units(&units),
                SourceEncoding::Utf16Native,
                None,
            ),
        ];

        for (label, input, enc, expected_sig) in cases {
            let admission = admit(&prose, input)?;
            let expected_sig_span = expected_sig;
            let bounds = native_scalar_boundaries(text, enc, expected_sig_span.clone());

            match &admission {
                Admission::Pass(acc) => {
                    assert_eq!(
                        acc.ingress().consumed_signature(),
                        expected_sig_span,
                        "{label}/{text:?}"
                    );
                    assert_eq!(acc.ingress().encoding(), enc, "{label}/{text:?}");
                    for rec in acc.repairs() {
                        assert_native_char_attribution(
                            &Place::source(rec.source()),
                            &bounds,
                            expected_sig_span.clone(),
                            &format!("{label}/{text:?}/{}", rec.rule()),
                        )?;
                    }
                }
                Admission::Refuse(refused) => {
                    assert_eq!(
                        refused.ingress().consumed_signature(),
                        expected_sig_span,
                        "{label}/{text:?}"
                    );
                    assert_eq!(refused.ingress().encoding(), enc, "{label}/{text:?}");
                    for violation in refused.violations() {
                        assert!(
                            matches!(
                                violation.reason(),
                                Reason::Rule { .. }
                                    | Reason::OutsideRepertoire { .. }
                                    | Reason::RepairConflict { .. }
                            ),
                            "{label}/{text:?}: {violation:?}"
                        );
                        assert_native_char_attribution(
                            &Place::location(violation.location()),
                            &bounds,
                            expected_sig_span.clone(),
                            &format!("{label}/{text:?}/refusal"),
                        )?;
                    }
                }
            }
        }
    }

    // InvalidEncoding: exact native malformed byte/unit spans (including odd trailing UTF-16 byte [n-1, n)).
    let odd_le_no_bom = [0x61u8, 0x00, 0x62]; // len=3 -> [2, 3)
    let odd_le_bom = [0xFFu8, 0xFE, 0x61, 0x00, 0x62]; // len=5 -> sig [0, 2), err [4, 5)
    let odd_be_bom = [0xFEu8, 0xFF, 0x00, 0x61, 0x62]; // len=5 -> sig [0, 2), err [4, 5)
    let high_surr_plus_one_be = [0xFEu8, 0xFF, 0xD8, 0x00, 0xDC]; // sig [0, 2), err [2, 4)
    let bad_units = [0x0061u16, 0xD800, 0x0062]; // err [1, 2)

    let malformed_cases: [MalformedIngressCase<'_>; 6] = [
        (
            "utf8_invalid",
            Input::utf8_bytes(b"\x03\xFF\xFE"),
            EncodingErrorKind::InvalidUtf8,
            1..2,
            None,
        ),
        (
            "utf16le_odd_no_bom",
            Input::utf16_le_bytes(&odd_le_no_bom),
            EncodingErrorKind::OddUtf16ByteLength,
            2..3,
            None,
        ),
        (
            "utf16le_odd_bom",
            Input::utf16_le_bytes(&odd_le_bom),
            EncodingErrorKind::OddUtf16ByteLength,
            4..5,
            Some(0..2),
        ),
        (
            "utf16be_odd_bom",
            Input::utf16_be_bytes(&odd_be_bom),
            EncodingErrorKind::OddUtf16ByteLength,
            4..5,
            Some(0..2),
        ),
        (
            "utf16be_high_surrogate_plus_one",
            Input::utf16_be_bytes(&high_surr_plus_one_be),
            EncodingErrorKind::UnpairedHighSurrogate,
            2..4,
            Some(0..2),
        ),
        (
            "utf16_native_unpaired_high",
            Input::utf16_units(&bad_units),
            EncodingErrorKind::UnpairedHighSurrogate,
            1..2,
            None,
        ),
    ];

    for (name, input, expected_kind, expected_span, expected_sig_span) in malformed_cases {
        match admit(&prose, input)? {
            Admission::Refuse(refused) => {
                assert_eq!(refused.at(), CheckPoint::Ingress, "{name}");
                assert_eq!(refused.total(), 1, "{name}");
                let [violation] = refused.violations() else {
                    return Err(format!("{name}: {:?}", refused.violations()));
                };
                assert_eq!(
                    violation.reason(),
                    &Reason::InvalidEncoding(expected_kind),
                    "{name}"
                );
                assert_eq!(
                    violation.location(),
                    Location::Exact(expected_span),
                    "{name}"
                );
                assert_eq!(
                    refused.ingress().consumed_signature(),
                    expected_sig_span,
                    "{name}"
                );
            }
            other @ Admission::Pass(_) => {
                return Err(format!("{name}: expected InvalidEncoding, got {other:?}"));
            }
        }
    }

    // A length limit is the only violation of its refusal here, and covers the whole field.
    let limit_profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: Some(2),
                max: None,
            },
        )
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(3),
            },
        )
        .build()
        .map_err(|e| format!("{e:?}"))?;

    for (input, expected) in [
        (
            "abcd",
            Reason::Limit {
                unit: Unit::Bytes,
                direction: Direction::Max,
                bound: 3,
                actual: 4,
            },
        ),
        (
            "a",
            Reason::Limit {
                unit: Unit::Scalars,
                direction: Direction::Min,
                bound: 2,
                actual: 1,
            },
        ),
    ] {
        match admit(&limit_profile, input)? {
            Admission::Refuse(refused) => {
                assert_eq!(refused.at(), CheckPoint::Output, "{input:?}");
                assert_eq!(refused.total(), 1, "{input:?}");
                let [violation] = refused.violations() else {
                    return Err(format!("{input:?}: {:?}", refused.violations()));
                };
                assert_eq!(violation.reason(), &expected, "{input:?}");
                assert_eq!(violation.location(), Location::WholeField, "{input:?}");
            }
            other @ Admission::Pass(_) => {
                return Err(format!(
                    "expected limit refusal for {input:?}, got {other:?}"
                ));
            }
        }
    }

    Ok(())
}

// 8. No laundering through NFC alone.
#[test]
fn no_laundering_through_nfc_alone() -> TestResult {
    let rule_cases: [(RuleId, &[&str]); 9] = [
        (
            RuleId::CONTROLS,
            &["\x00", "e\u{0301}\x07", "a\u{0301}\x1B"],
        ),
        (
            RuleId::CONTROLS_EXCEPT_TAB_LF,
            &["\x0B", "e\u{0301}\x0C", "a\u{0301}\u{0085}"],
        ),
        (
            RuleId::DIRECTION_OVERRIDES,
            &["\u{202E}", "e\u{0301}\u{202E}"],
        ),
        (
            RuleId::INVISIBLES,
            &[
                "\u{200D}",
                "\u{0915}\u{094D}\u{0334}\u{200D}",
                "\u{0915}\u{0301}\u{094D}\u{200D}",
            ],
        ),
        (RuleId::UNASSIGNED, &["\u{0378}", "e\u{0301}\u{0378}"]),
        (RuleId::PRIVATE_USE, &["\u{E000}", "e\u{0301}\u{E000}"]),
        (
            RuleId::STYLED_ALPHANUMERICS,
            &["\u{1D400}", "e\u{0301}\u{1D400}"],
        ),
        (RuleId::TAG_PAYLOADS, &["\u{E0061}", "e\u{0301}\u{E0061}"]),
        (RuleId::EMOJI, &["😀", "e\u{0301}😀"]),
    ];

    for (rule, inputs) in rule_cases {
        let profile = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::NON_NFC, Action::Repair)
            .action(rule, Action::Reject)
            .build()
            .map_err(|e| format!("build rule {rule}: {e:?}"))?;

        // Every violation is the rule's own match, before NFC or after it.
        for &input in inputs {
            match admit(&profile, input)? {
                Admission::Refuse(refused) => {
                    assert_eq!(
                        refused.count(Subject::Rule(rule)),
                        refused.total(),
                        "input {input:?} under {rule}: {:?}",
                        witnesses(&refused)
                    );
                }
                other @ Admission::Pass(_) => {
                    return Err(format!("rule {rule} laundered {input:?} into {other:?}"));
                }
            }
        }
    }

    // Repertoire non-laundering: spellings whose NFC form WOULD be allowed must still refuse
    // on the pre-NFC candidate check.
    let rep_cases: [(PackId, &[&str]); 3] = [
        (
            PackId::LATIN_TEXT,
            &[
                "\u{212A}",  // Kelvin sign -> NFC 'K'
                "\u{1FEF}",  // Greek varia -> NFC '`'
                "\u{037E}",  // Greek question mark -> NFC ';'
                "x\u{0301}", // Disallowed base+mark before NFC
                "\u{2126}",  // Ohm sign -> NFC Omega
            ],
        ),
        (
            PackId::GREEK_TEXT,
            &[
                "e\u{0301}", // Composed 'é' and 'e' are both outside Greek-only pack
                "\u{037E}",  // Greek question mark -> NFC ';'
                "\u{212A}",  // Kelvin sign -> NFC 'K'
            ],
        ),
        (
            PackId::CYRILLIC_TEXT,
            &[
                "e\u{0301}",
                "\u{212A}",
                "\u{0431}\u{0301}", // Cyrillic be + acute: no letter and no reviewed stress spelling
            ],
        ),
    ];

    for (pack, inputs) in rep_cases {
        let profile = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(pack.into()))
            .action(RuleId::NON_NFC, Action::Repair)
            .build()
            .map_err(|e| format!("{e:?}"))?;

        for &input in inputs {
            match admit(&profile, input)? {
                Admission::Refuse(refused) => {
                    assert_eq!(refused.at(), CheckPoint::Candidate, "{pack} {input:?}");
                    assert_eq!(
                        refused.count(Subject::Repertoire),
                        refused.total(),
                        "{pack} {input:?}: {:?}",
                        witnesses(&refused)
                    );
                }
                other @ Admission::Pass(_) => {
                    return Err(format!(
                        "repertoire {pack} laundered {input:?} into {other:?}"
                    ));
                }
            }
        }
    }

    Ok(())
}

// 9. Settings of different rules, units, the repertoire and BOM handling commute, from a new
// builder or one derived from a policy.
#[test]
fn builder_and_derived_order_independence() -> TestResult {
    let packs_a = PackSet::new([
        PackId::LATIN_TEXT,
        PackId::EAST_ASIAN_TEXT,
        PackId::GREEK_TEXT,
    ])
    .map_err(|e| format!("{e:?}"))?;
    let packs_b = PackSet::new([
        PackId::GREEK_TEXT,
        PackId::LATIN_TEXT,
        PackId::EAST_ASIAN_TEXT,
    ])
    .map_err(|e| format!("{e:?}"))?;

    let c1 = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(packs_a))
        .bom(BomMode::StripEncodedSignature)
        .action(RuleId::CONTROLS, Action::Reject)
        .action(RuleId::DIRECTION_OVERRIDES, Action::Reject)
        .action(RuleId::UNASSIGNED, Action::Reject)
        .action(RuleId::CR, Action::Repair)
        .action(RuleId::NON_NFC, Action::Repair)
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: Some(1),
                max: Some(512),
            },
        )
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(256),
            },
        )
        .build()
        .map_err(|e| format!("{e:?}"))?;

    let c2 = PolicyBuilder::new(Edition::U18)
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(256),
            },
        )
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .action(RuleId::UNASSIGNED, Action::Reject)
        .action(RuleId::CONTROLS, Action::Reject)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: Some(1),
                max: Some(512),
            },
        )
        .action(RuleId::NON_NFC, Action::Repair)
        .bom(BomMode::StripEncodedSignature)
        .action(RuleId::DIRECTION_OVERRIDES, Action::Reject)
        .action(RuleId::CR, Action::Repair)
        .repertoire(Repertoire::packs(packs_b))
        .build()
        .map_err(|e| format!("{e:?}"))?;

    assert_eq!(c1, c2);
    assert_eq!(c1.as_str(), c2.as_str());

    // Preset builder permutations.
    let f1 = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(packs_a))
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(100),
            },
        )
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .bom(BomMode::StripEncodedSignature)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    // A preset sets the BOM handling as well as the rule map, so a BOM setting comes after it.
    let f2 = PolicyBuilder::new(Edition::U18)
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(100),
            },
        )
        .repertoire(Repertoire::packs(
            PackSet::new([
                PackId::EAST_ASIAN_TEXT,
                PackId::GREEK_TEXT,
                PackId::LATIN_TEXT,
            ])
            .map_err(|e| format!("{e:?}"))?,
        ))
        .preset(PresetId::PROSE)
        .bom(BomMode::StripEncodedSignature)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    assert_eq!(f1, f2);
    assert_eq!(f1.preset(), Some(PresetId::PROSE));

    // Derived builder edits in different orders. Calls for one rule keep their order, since each
    // replaces the last: a net-zero edit keeps the preset label, a real edit drops it.
    let d1 = f1
        .clone()
        .into_builder()
        .action(RuleId::CR, Action::Permit)
        .action(RuleId::CR, Action::Repair)
        .repertoire(Repertoire::packs(PackSet::single(PackId::GREEK_TEXT)))
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(80),
            },
        )
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let d2 = f1
        .clone()
        .into_builder()
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(80),
            },
        )
        .repertoire(Repertoire::packs(PackSet::single(PackId::GREEK_TEXT)))
        .action(RuleId::CR, Action::Permit)
        .action(RuleId::CR, Action::Repair)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    assert_eq!(d1, d2);
    assert_eq!(d1.preset(), Some(PresetId::PROSE));

    let m1 = f1
        .clone()
        .into_builder()
        .action(RuleId::CR, Action::Permit)
        .action(RuleId::CR, Action::Reject)
        .action(RuleId::EMOJI, Action::Reject)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: Some(2),
                max: None,
            },
        )
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let m2 = f1
        .into_builder()
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: Some(2),
                max: None,
            },
        )
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::EMOJI, Action::Reject)
        .action(RuleId::CR, Action::Permit)
        .action(RuleId::CR, Action::Reject)
        .build()
        .map_err(|e| format!("{e:?}"))?;

    assert_eq!(m1, m2);
    assert_eq!(m1.action(RuleId::CR), Action::Reject);
    assert_eq!(m1.preset(), None);

    Ok(())
}

// Independent reference equivalence normalizer per text-policy/spec/core-1.md.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RefBreak {
    Line,
    Other(char),
}

enum RefSegment {
    Body(String),
    Break(RefBreak),
}

fn is_edition_ws(ch: char) -> bool {
    Edition::U18
        .unicode()
        .scalar_classes(ch)
        .contains(ScalarClasses::WHITE_SPACE)
}

fn is_hard_break_scalar(ch: char) -> bool {
    matches!(ch, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// The scalars a field's declared equivalence identifies with the empty spelling outright.
/// `label` removes soft hyphens before the paste repair runs; `prose` keeps them.
/// What an earlier pass of the field deletes before the paste repair reads the text:
/// `label`'s soft hyphens.
fn deleted_before_paste(preset: PresetId, ch: char) -> bool {
    preset == PresetId::LABEL && ch == '\u{00AD}'
}

/// Whether the scalars outside a U+200B run make a word break: a Southeast Asian letter or mark
/// and a Southeast Asian letter, or two Han, hiragana or katakana letters, at least one kana.
fn is_word_break(before: char, after: char) -> Result<bool, String> {
    let scripts = |names: &[&str]| {
        Edition::U18
            .unicode()
            .script_set_from_names(names)
            .ok_or_else(|| format!("missing scripts {names:?}"))
    };
    let japanese = scripts(&["Hani", "Hira", "Kana"])?;
    let kana = scripts(&["Hira", "Kana"])?;
    let unicode = Edition::U18.unicode();
    let before_scripts = unicode
        .letter_scripts(before)
        .or_else(|| unicode.mark_scripts(before));
    let after_scripts = unicode.letter_scripts(after);
    let japanese_break = before_scripts.zip(after_scripts).is_some_and(|(b, a)| {
        b.intersects(japanese)
            && a.intersects(japanese)
            && (b.intersects(kana) || a.intersects(kana))
    });
    Ok(japanese_break || (is_se_asian(before, true)? && is_se_asian(after, false)?))
}

fn is_jamo(ch: char) -> bool {
    ('\u{3131}'..='\u{318E}').contains(&ch)
}

fn is_se_asian(ch: char, marks: bool) -> Result<bool, String> {
    let se_asian = Edition::U18
        .unicode()
        .script_set_from_names(&["Thai", "Khmr", "Laoo", "Mymr"])
        .ok_or_else(|| "missing SE Asian scripts in Edition::U18".to_owned())?;
    let unicode = Edition::U18.unicode();
    Ok(unicode
        .letter_scripts(ch)
        .is_some_and(|s| s.intersects(se_asian))
        || (marks
            && unicode
                .mark_scripts(ch)
                .is_some_and(|s| s.intersects(se_asian))))
}

/// Whether the U+2060 at `body[i]` joins two visible characters: neither immediate neighbour is
/// `White_Space` or default ignorable and the next is not a combining mark; or it is one side of
/// the complete bracket visible, U+2060, U+2009, U+2060, visible. A body edge is no visible
/// character.
fn is_word_joining(body: &[char], i: usize) -> bool {
    let visible = |ch: char| {
        !is_edition_ws(ch)
            && !Edition::U18
                .classes(ch)
                .contains(text_policy::Class::DefaultIgnorable)
    };
    let opens = |ch: Option<&char>| ch.is_some_and(|&ch| visible(ch));
    let closes = |ch: Option<&char>| {
        ch.is_some_and(|&ch| {
            visible(ch) && Edition::U18.unicode().major_category(ch) != MajorCategory::Mark
        })
    };
    let at = |k: isize| i.checked_add_signed(k).and_then(|j| body.get(j));
    let (before, after) = (at(-1), at(1));
    if after == Some(&'\u{2009}') {
        return opens(before) && at(2) == Some(&'\u{2060}') && closes(at(3));
    }
    if before == Some(&'\u{2009}') {
        return closes(after) && at(-2) == Some(&'\u{2060}') && opens(at(-3));
    }
    !(before.is_some_and(|&c| is_jamo(c)) && after.is_some_and(|&c| is_jamo(c)))
        && opens(before)
        && closes(after)
}

/// Whether a U+200C with these neighbours in a body is declared empty: looking past combining
/// marks, U+2060, U+200B and U+200C, the nearest scalar on either side is `White_Space` or
/// punctuation, or the body ends there.
fn is_declared_empty_zwnj(before: &[char], after: &[char]) -> bool {
    let skipped = |ch: char| {
        matches!(ch, '\u{2060}' | '\u{200B}' | '\u{200C}')
            || Edition::U18.unicode().major_category(ch) == MajorCategory::Mark
    };
    let separates = |nearest: Option<&char>| {
        nearest.is_none_or(|&ch| {
            is_edition_ws(ch)
                || Edition::U18.unicode().major_category(ch) == MajorCategory::Punctuation
        })
    };
    separates(before.iter().rev().find(|&&ch| !skipped(ch)))
        || separates(after.iter().find(|&&ch| !skipped(ch)))
}

/// A body with the field's declared spellings substituted, as `core-1.md` defines them: a
/// U+FEFF that starts the text is empty, and the tests below read the body without it; then
/// delete what the field's earlier passes delete (for `label`, U+00AD); U+2060 is empty unless the field is `prose` and it joins two
/// visible characters or brackets a thin space between them; a maximal run of U+200B and U+2060 between a Southeast Asian
/// letter or mark and a Southeast Asian letter keeps one U+200B and any other U+200B is empty;
/// and U+200C is empty beside a space, punctuation or a body edge, unless a combining mark
/// directly follows it. Only `label` folds the space and hyphen variants.
#[allow(clippy::indexing_slicing)] // Every index is below the body's length.
fn substitute_declared_spellings(
    preset: PresetId,
    raw: &str,
    text_start: bool,
) -> Result<String, String> {
    let folds = preset == PresetId::LABEL;
    let raw = match raw.strip_prefix('\u{FEFF}') {
        Some(rest) if text_start => rest,
        _ => raw,
    };
    let body: Vec<char> = raw
        .chars()
        .filter(|&ch| !deleted_before_paste(preset, ch))
        .collect();
    let in_run = |ch: char| matches!(ch, '\u{200B}' | '\u{2060}');
    let mut out = String::with_capacity(raw.len());
    for (i, &ch) in body.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|j| body.get(j)).copied();
        let after = body.get(i + 1).copied();
        match ch {
            '\u{2060}' => {
                let jamo = before.is_some_and(is_jamo) && after.is_some_and(is_jamo);
                if jamo || (preset == PresetId::PROSE && is_word_joining(&body, i)) {
                    out.push(ch);
                }
            }
            '\u{200B}' => {
                let start = body[..i].iter().rposition(|&c| !in_run(c));
                let first = !body[start.map_or(0, |j| j + 1)..i].contains(&'\u{200B}');
                let outside_before = start.map(|j| body[j]);
                let outside_after = body[i + 1..].iter().copied().find(|&c| !in_run(c));
                let word_break = match (outside_before, outside_after) {
                    (Some(b), Some(a)) => is_word_break(b, a)? || (is_jamo(b) && is_jamo(a)),
                    _ => false,
                };
                if word_break && first {
                    out.push(ch);
                }
            }
            '\u{200C}' => {
                let before_mark = after.is_some_and(|a| {
                    Edition::U18.unicode().major_category(a) == MajorCategory::Mark
                });
                if before_mark || !is_declared_empty_zwnj(&body[..i], &body[i + 1..]) {
                    out.push(ch);
                }
            }
            // U+00A0 is decided below, after the deletions, since one before a combining mark is
            // that mark's base and stays.
            '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' if folds => out.push(' '),
            '\u{2010}' | '\u{2011}' if folds => out.push('-'),
            // A direction mark or soft hyphen whose nearest scalar before it, past U+200B and
            // U+2060, is the same scalar is the empty spelling.
            '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{00AD}'
                if body[..i].iter().rev().find(|&&c| !in_run(c)) == Some(&ch) => {}
            other => out.push(other),
        }
    }
    if folds {
        let kept: Vec<char> = out.chars().collect();
        out = kept
            .iter()
            .enumerate()
            .map(|(i, &ch)| {
                let base = kept
                    .get(i + 1)
                    .is_some_and(|&next| Edition::U18.unicode().is_mark(next));
                if ch == '\u{00A0}' && !base { ' ' } else { ch }
            })
            .collect();
    }
    Ok(out)
}

fn reference_equivalence_normalize(preset: PresetId, input: &str) -> Result<String, String> {
    // `source` repairs nothing, so its accepted text is its input and its equivalence is
    // byte identity.
    if preset == PresetId::SOURCE {
        return Ok(input.to_owned());
    }
    // Step 1: Parse sequence of alternating bodies and break tokens, CRLF as one token.
    let mut segments: Vec<RefSegment> = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut body_start = 0usize;

    while i < input.len() {
        let Some(rest) = input.get(i..) else {
            return Err("invalid index in reference parser".to_owned());
        };
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if ch == '\r' && bytes.get(i + 1) == Some(&b'\n') {
            let body = input
                .get(body_start..i)
                .ok_or_else(|| "body slice failed".to_owned())?;
            segments.push(RefSegment::Body(substitute_declared_spellings(
                preset,
                body,
                body_start == 0,
            )?));
            segments.push(RefSegment::Break(RefBreak::Line));
            i += 2;
            body_start = i;
        } else if is_hard_break_scalar(ch) {
            let body = input
                .get(body_start..i)
                .ok_or_else(|| "body slice failed".to_owned())?;
            segments.push(RefSegment::Body(substitute_declared_spellings(
                preset,
                body,
                body_start == 0,
            )?));
            let brk = if ch == '\r' || ch == '\n' {
                RefBreak::Line
            } else {
                RefBreak::Other(ch)
            };
            segments.push(RefSegment::Break(brk));
            i += ch.len_utf8();
            body_start = i;
        } else {
            i += ch.len_utf8();
        }
    }
    let tail = input
        .get(body_start..)
        .ok_or_else(|| "tail slice failed".to_owned())?;
    segments.push(RefSegment::Body(substitute_declared_spellings(
        preset,
        tail,
        body_start == 0,
    )?));

    // Step 2: Apply profile renderer equation.
    let is_line_end_space = |ch: char| {
        ch == '\t'
            || (Edition::U18.unicode().major_category(ch)
                == bounded_unicode::MajorCategory::Separator
                && !matches!(ch, '\u{1680}' | '\u{2028}' | '\u{2029}'))
    };
    match preset {
        PresetId::PROSE => {
            for seg in &mut segments {
                if let RefSegment::Body(body) = seg {
                    let trimmed_end = body.trim_end_matches(is_line_end_space).len();
                    body.truncate(trimmed_end);
                }
            }
        }
        PresetId::LABEL => {
            // Every U+00A0 left is a combining mark's base, which is neither edge whitespace nor
            // part of a run.
            let is_line_end_space = |ch: char| ch != '\u{00A0}' && is_line_end_space(ch);
            // Strip maximal initial run of edge whitespace (CR/LF break tokens, TAB, and Zs except U+1680).
            while let Some(first) = segments.first_mut() {
                match first {
                    RefSegment::Body(body) => {
                        let trimmed = body.trim_start_matches(is_line_end_space);
                        let trimmed_len = trimmed.len();
                        if trimmed_len != body.len() {
                            let new_body = trimmed.to_owned();
                            *body = new_body;
                        }
                        if body.is_empty() && segments.len() > 1 {
                            segments.remove(0);
                        } else {
                            break;
                        }
                    }
                    RefSegment::Break(RefBreak::Line) => {
                        segments.remove(0);
                    }
                    RefSegment::Break(RefBreak::Other(_)) => break,
                }
            }
            // Strip maximal final run of edge whitespace.
            while let Some(last) = segments.last_mut() {
                match last {
                    RefSegment::Body(body) => {
                        let trimmed_end = body.trim_end_matches(is_line_end_space).len();
                        body.truncate(trimmed_end);
                        if body.is_empty() && segments.len() > 1 {
                            segments.pop();
                        } else {
                            break;
                        }
                    }
                    RefSegment::Break(RefBreak::Line) => {
                        segments.pop();
                    }
                    RefSegment::Break(RefBreak::Other(_)) => break,
                }
            }
            // A tab is one space, and an interior run of two or more horizontal whitespace
            // scalars is one space, or one U+3000 when the run is U+3000 alone.
            let horizontal = |ch: char| {
                ch != '\u{00A0}'
                    && Edition::U18
                        .classes(ch)
                        .contains(text_policy::Class::WhiteSpace)
                    && !is_hard_break_scalar(ch)
            };
            for seg in &mut segments {
                if let RefSegment::Body(body) = seg {
                    let mut out = String::new();
                    let mut run = String::new();
                    for ch in body.chars().chain(std::iter::once('x')) {
                        if horizontal(ch) {
                            run.push(ch);
                            continue;
                        }
                        let count = run.chars().count();
                        let plain = run.chars().all(|c| c == '\t' || is_line_end_space(c));
                        if count >= 2 && plain && run.chars().all(|c| c == '\u{3000}') {
                            out.push('\u{3000}');
                        } else if (count >= 2 && plain) || run == "\t" {
                            out.push(' ');
                        } else {
                            out.push_str(&run);
                        }
                        run.clear();
                        out.push(ch);
                    }
                    out.pop();
                    *body = out;
                }
            }
        }
        _ => return Err(format!("{preset} has no renderer equation")),
    }

    // Step 3: NFC-normalize each body and join with canonical break representations.
    let mut out = String::new();
    for seg in segments {
        match seg {
            RefSegment::Body(body) => {
                for ch in body.nfc() {
                    out.push(ch);
                }
            }
            RefSegment::Break(RefBreak::Line) => out.push('\n'),
            RefSegment::Break(RefBreak::Other(ch)) => out.push(ch),
        }
    }
    Ok(out)
}

fn check_completeness_and_soundness<'a>(
    preset: PresetId,
    profile: &Policy,
    inputs: impl IntoIterator<Item = &'a str>,
    label: &str,
) -> Result<(usize, usize), String> {
    let mut equiv_to_output: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut output_to_equiv: BTreeMap<Vec<u8>, String> = BTreeMap::new();
    let mut accepted_count = 0usize;
    let mut total_count = 0usize;

    for input in inputs {
        total_count += 1;
        let Some(acc) = accepted(profile, input)? else {
            continue;
        };
        accepted_count += 1;

        let actual_str = acc.as_str();
        let actual_bytes = actual_str.as_bytes().to_vec();
        let expected_equiv = reference_equivalence_normalize(preset, input)?;

        assert_eq!(
            actual_str, expected_equiv,
            "{label}/{preset}: engine output diverged from spec equivalence normalizer on {input:?}"
        );

        if let Some(prev_out) = equiv_to_output.get(&expected_equiv) {
            assert_eq!(
                prev_out, &actual_bytes,
                "{label}/{preset}: completeness violation for equiv={expected_equiv:?} on {input:?}"
            );
        } else {
            equiv_to_output.insert(expected_equiv.clone(), actual_bytes.clone());
        }

        if let Some(prev_equiv) = output_to_equiv.get(&actual_bytes) {
            assert_eq!(
                prev_equiv, &expected_equiv,
                "{label}/{preset}: soundness violation for output={actual_str:?} on {input:?}"
            );
        } else {
            output_to_equiv.insert(actual_bytes, expected_equiv);
        }
    }

    Ok((total_count, accepted_count))
}

// 10a. Canonical completeness & soundness over exhaustive length 0..=3 boundary alphabet.
#[test]
fn canonical_completeness_and_soundness_exhaustive_small_scope() -> TestResult {
    let alphabet: [char; 16] = [
        'a', '1', ' ', '\t', '\r', '\n', '\u{00A0}', '\u{200B}', '\u{2010}', 'e', '\u{0301}', 'é',
        '\u{0315}', '\u{0300}', '-', '\u{00AD}',
    ];

    let mut all_strings = Vec::with_capacity(1 + 16 + 256 + 4096);
    all_strings.push(String::new());
    for &c0 in &alphabet {
        let mut s1 = String::new();
        s1.push(c0);
        all_strings.push(s1.clone());
        for &c1 in &alphabet {
            let mut s2 = s1.clone();
            s2.push(c1);
            all_strings.push(s2.clone());
            for &c2 in &alphabet {
                let mut s3 = s2.clone();
                s3.push(c2);
                all_strings.push(s3);
            }
        }
    }

    for &preset in PresetId::ALL {
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
            .build()
            .map_err(|e| format!("{e:?}"))?;
        let (total, accepted) = check_completeness_and_soundness(
            preset,
            &profile,
            all_strings.iter().map(String::as_str),
            "exhaustive_0_to_3",
        )?;
        assert_eq!(total, 4369);
        // Enough accepted texts for the property to bite; source refuses the lone CR and the
        // soft hyphen of the alphabet, so it accepts the fewest.
        assert!(
            accepted > 800,
            "{preset}: expected >800 accepted, got {accepted}"
        );
    }

    for &preset in PresetId::ALL {
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .map_err(|e| format!("{e:?}"))?;
        let (total, accepted) = check_completeness_and_soundness(
            preset,
            &profile,
            all_strings.iter().map(String::as_str),
            "exhaustive_0_to_3_unrestricted",
        )?;
        assert_eq!(total, 4369);
        assert!(
            accepted > 800,
            "{preset} unrestricted: expected >800 accepted, got {accepted}"
        );
    }

    // Exhaustive length 0..=3 idempotence check including non-mark GCB Extend/SpacingMark scalars.
    let ext_alphabet: [char; 10] = [
        'a',
        ' ',
        '\u{3000}',
        '\n',
        '\u{0E33}',
        '\u{0EB3}',
        '\u{FF9E}',
        '\u{1F3FB}',
        'ก',
        '👍',
    ];
    let mut ext_strings = Vec::with_capacity(1 + 10 + 100 + 1000);
    ext_strings.push(String::new());
    for &c0 in &ext_alphabet {
        let mut s1 = String::new();
        s1.push(c0);
        ext_strings.push(s1.clone());
        for &c1 in &ext_alphabet {
            let mut s2 = s1.clone();
            s2.push(c1);
            ext_strings.push(s2.clone());
            for &c2 in &ext_alphabet {
                let mut s3 = s2.clone();
                s3.push(c2);
                ext_strings.push(s3);
            }
        }
    }
    for &preset in PresetId::ALL {
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .map_err(|e| format!("{e:?}"))?;
        for input in &ext_strings {
            if let Some(acc) = accepted(&profile, input.as_str())? {
                let re_acc = accepted(&profile, acc.as_str())?
                    .ok_or_else(|| format!("{preset} extender idempotence failed on {input:?}"))?;
                assert_eq!(re_acc.as_str(), acc.as_str());
                assert!(re_acc.repairs().is_empty());
            }
        }
    }

    Ok(())
}

// 10b. Canonical completeness & soundness over structure-aware fragments.
#[test]
fn canonical_completeness_and_soundness_structure_aware_fragments() -> TestResult {
    let base_fragments: [&str; 74] = [
        // Line break structures (CRLF vs CR+ZWSP+LF vs CR+space+LF)
        "a\r\nb",
        "a\r\u{200B}\nb",
        "a\r \nb",
        "a\n\nb",
        "a\r\u{200B}\r\nb",
        // Mark runs and NFC/NFD equivalents
        "caf\u{00E9}",
        "cafe\u{0301}",
        "e\u{0302}\u{0301}",
        "ê\u{0301}",
        "ế",
        "Å",
        "A\u{030A}",
        // Paste debris + space/hyphen variants
        "a\u{200B}b",
        "a\u{00AD}b",
        "a\u{2060}b",
        "a\u{FEFF}b",
        "ab",
        "a\u{2010}b",
        "a\u{2011}b",
        "a-b",
        "\t a\u{00A0}b\r\n",
        "\u{2009}a\u{202F}b ",
        "a b",
        "a  b",
        // Emoji / ZWJ / flags / keycaps / joiner contexts
        "😀",
        "👩\u{200D}🔬",
        "🏴\u{E0075}\u{E0073}\u{E007F}",
        "#\u{FE0F}\u{20E3}",
        "a\u{200C}b",
        "a\u{200D}b",
        // U+200C beside whitespace, punctuation or a body edge, and between two Arabic letters
        "a\u{200C} b",
        "\u{200C}a",
        "a\u{200C}",
        "a,\u{200C}b",
        "a\u{0301}\u{200C} b",
        "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}",
        // U+200C directly before a mark, word joiners, Japanese and jamo contexts, runs
        "\u{05D0}\u{05B2}\u{200C}\u{05BD} b",
        "a\u{200C}\u{0301} b",
        "base\u{2060}+delta",
        "base+delta",
        "a\u{2060} b",
        "a\u{2060}\u{2060}b",
        "\u{3131}\u{2060}\u{314F}",
        "\u{3131}\u{200B}\u{200B}\u{314F}",
        "\u{3131}\u{314F}",
        "\u{8A9E}\u{200B}\u{306E}",
        "\u{8A9E}\u{200B}\u{200B}\u{306E}",
        "\u{8A9E}\u{306E}",
        "\u{65E5}\u{200B}\u{672C}",
        "\u{1780}\u{200B}\u{200B}\u{1781}",
        // Orthographies across Latin, Greek, Cyrillic, CJK, Hangul
        "Hyvää päivää",
        "Hyva\u{0308}a\u{0308} pa\u{0308}iva\u{0308}a\u{0308}",
        "Καλημέρα\u{200B}σας",
        "Καλημε\u{0301}ρασας",
        "Всё\u{00A0}хорошо",
        "Все\u{0308} хорошо",
        "Українська\u{2010}мова",
        "Украі\u{0308}нська-мова",
        "今日は\u{2011}東京",
        "今日は-東京",
        "안녕하세요\u{200B}감사합니다",
        "안녕하세요감사합니다",
        // Southeast Asian ZWSP preservation vs non-SE-Asian neighbor deletion
        "สวัสดี\u{200B}ครับ",
        "สวัสดีครับ",
        "สวัสดี\u{200B}!",
        "สวัสดี!",
        "!\u{200B}ครับ",
        "!ครับ",
        "សួស្តី\u{200B}កម្ពុជា",
        "សួស្តីកម្ពុជា",
        "ສະບາຍ\u{200B}ດີ",
        "ສະບາຍດີ",
        "မင်္ဂလာ\u{200B}ပါ",
        "မင်္ဂလာပါ",
    ];

    let mut generated = Vec::new();
    for &frag in &base_fragments {
        generated.push(frag.to_owned());
        for prefix in ["", " ", "\t", "\u{00A0}", "\u{200B}", "\r\n"] {
            for suffix in ["", " ", "\t", "\u{00A0}", "\u{200B}", "\r\n", "\r \n"] {
                generated.push(format!("{prefix}{frag}{suffix}"));
            }
        }
    }

    for &preset in PresetId::ALL {
        let latin_profile = preset_policy_for_mask(preset, 1)?;
        let multi_profile = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::packs(
                PackSet::new(PACKS).map_err(|e| format!("{e:?}"))?,
            ))
            .build()
            .map_err(|e| format!("{e:?}"))?;

        let (_, acc_latin) = check_completeness_and_soundness(
            preset,
            &latin_profile,
            generated.iter().map(String::as_str),
            "structure_latin",
        )?;
        let (_, acc_multi) = check_completeness_and_soundness(
            preset,
            &multi_profile,
            generated.iter().map(String::as_str),
            "structure_multi",
        )?;
        assert!(acc_latin > 100);
        assert!(acc_multi > acc_latin);
    }

    for &preset in PresetId::ALL {
        let unrestricted = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .map_err(|e| format!("{e:?}"))?;
        let (_, acc_unrestricted) = check_completeness_and_soundness(
            preset,
            &unrestricted,
            generated.iter().map(String::as_str),
            "structure_unrestricted",
        )?;
        assert!(acc_unrestricted > 100);
        // The rest checks the paste repair, which source does not make.
        if !preset
            .expansion()
            .contains(&(RuleId::PASTE_DEBRIS, Action::Repair))
        {
            continue;
        }

        // Soundness: SE-Asian letter/mark + U+200B + SE-Asian letter stays distinct from ZWSP-free text.
        for (with_zwsp, without_zwsp) in [
            ("สวัสดี\u{200B}ครับ", "สวัสดีครับ"),
            ("សួស្តី\u{200B}កម្ពុជា", "សួស្តីកម្ពុជា"),
            ("ສະບາຍ\u{200B}ດີ", "ສະບາຍດີ"),
            ("မင်္ဂလာ\u{200B}ပါ", "မင်္ဂလာပါ"),
        ] {
            let out_with = accepted(&unrestricted, with_zwsp)?
                .ok_or_else(|| format!("{preset} rejected {with_zwsp:?}"))?
                .into_cow()
                .into_owned();
            let out_without = accepted(&unrestricted, without_zwsp)?
                .ok_or_else(|| format!("{preset} rejected {without_zwsp:?}"))?
                .into_cow()
                .into_owned();
            assert_eq!(out_with, with_zwsp);
            assert_eq!(out_without, without_zwsp);
            assert_ne!(out_with, out_without);
        }

        // Completeness: U+200B with non-SE-Asian neighbor is deleted and matches the ZWSP-free form.
        for (with_zwsp, without_zwsp) in [("สวัสดี\u{200B}!", "สวัสดี!"), ("!\u{200B}ครับ", "!ครับ")]
        {
            let out_with = accepted(&unrestricted, with_zwsp)?
                .ok_or_else(|| format!("{preset} rejected {with_zwsp:?}"))?
                .into_cow()
                .into_owned();
            let out_without = accepted(&unrestricted, without_zwsp)?
                .ok_or_else(|| format!("{preset} rejected {without_zwsp:?}"))?
                .into_cow()
                .into_owned();
            assert_eq!(out_with, out_without);
        }
    }

    Ok(())
}

// 11. Every policy reads back from its pinned string, and a short form expands to the policy the
// builder makes.
#[test]
fn pinned_strings_round_trip_and_short_forms_expand() -> TestResult {
    let limited = |builder: PolicyBuilder, graphemes_min| {
        builder
            .limit(
                Unit::Bytes,
                LimitBounds {
                    min: Some(0),
                    max: Some(256),
                },
            )
            .limit(
                Unit::Graphemes,
                LimitBounds {
                    min: graphemes_min,
                    max: Some(80),
                },
            )
    };

    // 1. Every preset across all 15 pack combinations and the unrestricted repertoire, with
    // limits and both BOM modes.
    let mut policies = Vec::new();
    for &preset in PresetId::ALL {
        for bom in [BomMode::Text, BomMode::StripEncodedSignature] {
            for mask in 1..PACK_COMBINATIONS {
                let builder = PolicyBuilder::new(Edition::U18)
                    .preset(preset)
                    .repertoire(Repertoire::packs(pack_set_for_mask(mask)?))
                    .bom(bom);
                policies.push(
                    limited(builder, None)
                        .build()
                        .map_err(|e| format!("{e:?}"))?,
                );
            }
            let builder = PolicyBuilder::new(Edition::U18)
                .preset(preset)
                .repertoire(Repertoire::unrestricted())
                .bom(bom);
            policies.push(
                limited(builder, Some(1))
                    .build()
                    .map_err(|e| format!("{e:?}"))?,
            );
        }
    }

    // 2. Derived and custom policies.
    if let Some(base) = policies.first().cloned() {
        policies.push(
            base.clone()
                .into_builder()
                .action(RuleId::CR, Action::Permit)
                .build()
                .map_err(|e| format!("{e:?}"))?,
        );
        policies.push(
            base.into_builder()
                .repertoire(Repertoire::unrestricted())
                .build()
                .map_err(|e| format!("{e:?}"))?,
        );
    }
    policies.push(
        PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::DIRECTION_OVERRIDES, Action::Reject)
            .action(RuleId::NON_NFC, Action::Repair)
            .limit(
                Unit::Scalars,
                LimitBounds {
                    min: Some(1),
                    max: None,
                },
            )
            .limit(
                Unit::Utf16Units,
                LimitBounds {
                    min: None,
                    max: Some(128),
                },
            )
            .build()
            .map_err(|e| format!("{e:?}"))?,
    );

    for policy in &policies {
        let reparsed = Policy::parse(policy.as_str())
            .map_err(|e| format!("parse {} failed: {e}", policy.as_str()))?;
        assert_eq!(&reparsed, policy);
        assert_eq!(reparsed.as_str(), policy.as_str());
        assert_eq!(reparsed.preset(), policy.preset());
        let typed = Policy::parse_or_expand(policy.as_str(), Edition::U18)
            .map_err(|e| format!("parse_or_expand {} failed: {e}", policy.as_str()))?;
        assert_eq!(&typed, policy);
    }

    // 3. Short forms expand to the builder's policies.
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::GREEK_TEXT, PackId::LATIN_TEXT]).map_err(|e| format!("{e:?}"))?,
        ))
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(80),
            },
        )
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let custom = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CONTROLS, Action::Reject)
        .action(RuleId::DIRECTION_OVERRIDES, Action::Reject)
        .action(RuleId::NON_NFC, Action::Repair)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    for (short, expected) in [
        ("label:greek-text+latin-text:graphemes=..80", &label),
        (
            "any:direction-overrides=reject,controls=reject,non-nfc=repair",
            &custom,
        ),
    ] {
        let expanded = Policy::parse_or_expand(short, Edition::U18)
            .map_err(|e| format!("expand {short} failed: {e}"))?;
        assert_eq!(&expanded, expected, "{short}");
        assert!(Policy::parse(short).is_err(), "{short}");
    }

    Ok(())
}

// 12. Ingress fidelity across encodings and BOM.
#[test]
fn ingress_fidelity_across_encodings_and_bom() -> TestResult {
    for bom_mode in [BomMode::Text, BomMode::StripEncodedSignature] {
        let label_profile = PolicyBuilder::new(Edition::U18)
            .preset(PresetId::LABEL)
            .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
            .bom(bom_mode)
            .build()
            .map_err(|e| format!("{e:?}"))?;
        let custom_profile = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .bom(bom_mode)
            .action(RuleId::CR, Action::Repair)
            .action(RuleId::SPACE_VARIANTS, Action::Repair)
            .action(RuleId::NON_NFC, Action::Repair)
            .action(RuleId::DIRECTION_OVERRIDES, Action::Reject)
            .limit(
                Unit::Graphemes,
                LimitBounds {
                    min: None,
                    max: Some(12),
                },
            )
            .build()
            .map_err(|e| format!("{e:?}"))?;

        let test_cases: [(&Policy, &str); 6] = [
            (&label_profile, "\t\u{00A0}a\u{2010}e\u{0301} \r\n"),
            (&label_profile, "p\u{0430}ypal"),
            (&label_profile, "a \u{0301}"),
            (&custom_profile, "e\u{0301}\u{00A0}😀\r"),
            (&custom_profile, "x\u{202E}y"),
            (&custom_profile, "0123456789abc"),
        ];

        for (profile, text) in test_cases {
            let units: Vec<u16> = text.encode_utf16().collect();
            let u8_bom = encode_utf8_bom(text);
            let le_plain = encode_utf16_le(text, false);
            let le_bom = encode_utf16_le(text, true);
            let be_plain = encode_utf16_be(text, false);
            let be_bom = encode_utf16_be(text, true);

            let mut inputs: Vec<IngressForm<'_>> = vec![
                ("str", Input::str(text), SourceEncoding::Utf8, None),
                (
                    "utf8",
                    Input::utf8_bytes(text.as_bytes()),
                    SourceEncoding::Utf8,
                    None,
                ),
                (
                    "utf16units",
                    Input::utf16_units(&units),
                    SourceEncoding::Utf16Native,
                    None,
                ),
                (
                    "utf16le",
                    Input::utf16_le_bytes(&le_plain),
                    SourceEncoding::Utf16Le,
                    None,
                ),
                (
                    "utf16be",
                    Input::utf16_be_bytes(&be_plain),
                    SourceEncoding::Utf16Be,
                    None,
                ),
            ];
            if bom_mode == BomMode::StripEncodedSignature {
                inputs.push((
                    "utf8_bom",
                    Input::utf8_bytes(&u8_bom),
                    SourceEncoding::Utf8,
                    Some(0..3),
                ));
                inputs.push((
                    "utf16le_bom",
                    Input::utf16_le_bytes(&le_bom),
                    SourceEncoding::Utf16Le,
                    Some(0..2),
                ));
                inputs.push((
                    "utf16be_bom",
                    Input::utf16_be_bytes(&be_bom),
                    SourceEncoding::Utf16Be,
                    Some(0..2),
                ));
            }

            let baseline = snapshot(&admit(profile, Input::str(text))?);

            for (name, input, enc, expected_sig) in inputs {
                let admission = admit(profile, input)?;
                assert_eq!(snapshot(&admission), baseline, "{bom_mode}/{name}/{text:?}");

                let expected_sig_span = expected_sig;
                let bounds = native_scalar_boundaries(text, enc, expected_sig_span.clone());

                match &admission {
                    Admission::Pass(acc) => {
                        assert_eq!(acc.ingress().consumed_signature(), expected_sig_span);
                        assert_eq!(acc.ingress().encoding(), enc);
                        for rec in acc.repairs() {
                            assert_native_char_attribution(
                                &Place::source(rec.source()),
                                &bounds,
                                expected_sig_span.clone(),
                                &format!("{bom_mode}/{name}/{text:?}"),
                            )?;
                        }
                    }
                    Admission::Refuse(refused) => {
                        assert_eq!(refused.ingress().consumed_signature(), expected_sig_span);
                        assert_eq!(refused.ingress().encoding(), enc);
                        for violation in refused.violations() {
                            if matches!(violation.reason(), Reason::Limit { .. }) {
                                assert_eq!(violation.location(), Location::WholeField);
                                continue;
                            }
                            assert_native_char_attribution(
                                &Place::location(violation.location()),
                                &bounds,
                                expected_sig_span.clone(),
                                &format!("{bom_mode}/{name}/{text:?}"),
                            )?;
                        }
                    }
                }
            }
        }
    }

    // Verify leading BOM bytes under BomMode::Text are NOT stripped (treated as U+FEFF text).
    let text_label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let le_with_bom_bytes = encode_utf16_le("abc", true);
    let text_bom = admit(&text_label, Input::utf16_le_bytes(&le_with_bom_bytes))?;
    let Admission::Pass(acc) = text_bom else {
        return Err(format!(
            "expected Pass for Text mode U+FEFF + abc, got {text_bom:?}"
        ));
    };
    assert_eq!(acc.ingress().consumed_signature(), None);
    assert_eq!(acc.as_str(), "abc");
    assert_eq!(acc.repairs().len(), 1);
    assert_eq!(
        acc.repairs().get(0).map(|r| r.rule()),
        Some(RuleId::PASTE_DEBRIS)
    );
    assert_eq!(
        acc.repairs().get(0).map(|r| r.source()),
        Some(Attribution::Exact(0..2))
    );

    Ok(())
}

// 13. Edition stability and manifest identity across bounded-unicode and text-policy.
#[test]
fn edition_stability_and_manifest_identity() -> TestResult {
    // The installed edition resolves by ID, and its versions name the pinned inputs.
    assert_eq!(Edition::installed(), &[Edition::U18]);
    assert_eq!(Edition::newest(), Some(Edition::U18));
    assert_eq!(Edition::from_id(Edition::U18.id()), Some(Edition::U18));
    assert_eq!(Edition::U18.unicode_version(), "18.0.0");
    assert_eq!(Edition::U18.emoji_version(), "18.0");
    assert_eq!(Edition::U18.cldr_version(), "49");

    // Manifest JSON round-trip and domain-separated digest match spec vector.
    let manifest_json = Edition::U18.manifest_json();
    let parsed_manifest = JcsValue::parse_with_limits(
        manifest_json.as_bytes(),
        ParseLimits::new(1024 * 1024, 32, 4096, 4096),
    )
    .map_err(|e| format!("manifest JCS parse failed: {e:?}"))?;
    assert_eq!(parsed_manifest.to_canonical_string(), manifest_json);
    let mut manifest_hasher = Sha256::new();
    manifest_hasher.update(b"text-policy-edition-manifest-v1\0");
    manifest_hasher.update(manifest_json.as_bytes());
    assert_eq!(
        hex_digest(&manifest_hasher.finalize()),
        Edition::U18.digest()
    );

    let vectors = JcsValue::parse_with_limits(
        include_bytes!("../spec/vectors/vectors.json"),
        ParseLimits::new(1024 * 1024, 32, 4096, 4096),
    )
    .map_err(|e| format!("vectors.json parse failed: {e:?}"))?;
    let edition_vec = vectors
        .as_object()
        .and_then(|o| o.get("edition"))
        .and_then(JcsValue::as_object)
        .ok_or_else(|| "missing edition vector".to_owned())?;
    let vec_canonical = edition_vec
        .get("canonical")
        .and_then(JcsValue::as_str)
        .ok_or_else(|| "missing edition canonical".to_owned())?;
    let vec_sha = edition_vec
        .get("sha256")
        .and_then(JcsValue::as_str)
        .ok_or_else(|| "missing edition sha256".to_owned())?;
    assert_eq!(manifest_json, vec_canonical);
    assert_eq!(Edition::U18.digest(), vec_sha);

    // A policy pinned to the edition admits under it, and an inspection reports the edition it
    // was asked for.
    let pinned_policy = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .map_err(|e| format!("{e:?}"))?;
    assert_eq!(pinned_policy.edition(), Edition::U18);
    let hello =
        accepted(&pinned_policy, "hello")?.ok_or_else(|| "prose refused \"hello\"".to_owned())?;
    assert_eq!(
        hello.counts().unicode_version,
        Edition::U18.unicode_version()
    );
    match inspect(
        "hello",
        &InspectionRequest::new(Edition::U18).map_err(|err| err.to_string())?,
        &GENEROUS,
    )
    .map_err(|err| err.to_string())?
    {
        InspectionOutcome::Complete(inspection) => {
            assert_eq!(inspection.edition(), Edition::U18);
        }
        other @ InspectionOutcome::InvalidEncoding(..) => {
            return Err(format!("inspecting \"hello\": {other:?}"));
        }
    }

    // Pack snapshots / memberships match pinned fixtures through admission by the repertoire.
    let pack_fixtures: [(PackId, &str); 4] = [
        (PackId::LATIN_TEXT, include_str!("fixtures/latin-text.txt")),
        (PackId::GREEK_TEXT, include_str!("fixtures/greek-text.txt")),
        (
            PackId::CYRILLIC_TEXT,
            include_str!("fixtures/cyrillic-text.txt"),
        ),
        (
            PackId::EAST_ASIAN_TEXT,
            include_str!("fixtures/east-asian-text.txt"),
        ),
    ];

    for (pack, fixture_text) in pack_fixtures {
        let pack_profile = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(pack.into()))
            .build()
            .map_err(|e| format!("{e:?}"))?;

        let mut in_marked_section = false;
        let mut included_ranges = Vec::new();
        let mut buf = String::new();

        for line in fixture_text.lines() {
            if line == "# Marked spellings" {
                in_marked_section = true;
                continue;
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if in_marked_section {
                buf.clear();
                for token in line.split_ascii_whitespace() {
                    let hex = token
                        .strip_prefix("U+")
                        .ok_or_else(|| format!("bad marked token {token}"))?;
                    let cp =
                        u32::from_str_radix(hex, 16).map_err(|e| format!("bad hex {hex}: {e}"))?;
                    let ch = char::from_u32(cp).ok_or_else(|| format!("bad scalar {cp:#x}"))?;
                    buf.push(ch);
                }
                let admission = admit(&pack_profile, buf.as_str())?;
                assert!(
                    matches!(admission, Admission::Pass(_)),
                    "{pack}: marked spelling {line} rejected: {admission:?}"
                );
            } else {
                let (first_s, last_s) = line.split_once("..").unwrap_or((line, line));
                let parse_cp = |s: &str| -> Result<u32, String> {
                    let hex = s
                        .strip_prefix("U+")
                        .ok_or_else(|| format!("bad scalar token {s}"))?;
                    u32::from_str_radix(hex, 16).map_err(|e| format!("bad hex {hex}: {e}"))
                };
                let first = parse_cp(first_s)?;
                let last = parse_cp(last_s)?;
                included_ranges.push((first, last));

                // Check endpoints, midpoint, and small ranges completely.
                let mut sample_cps = Vec::new();
                if last - first <= 64 {
                    sample_cps.extend(first..=last);
                } else {
                    sample_cps.push(first);
                    sample_cps.push(first + 1);
                    sample_cps.push(first + (last - first) / 2);
                    sample_cps.push(last - 1);
                    sample_cps.push(last);
                }
                for cp in sample_cps {
                    let ch = char::from_u32(cp).ok_or_else(|| format!("bad scalar {cp:#x}"))?;
                    buf.clear();
                    buf.push(ch);
                    let admission = admit(&pack_profile, buf.as_str())?;
                    assert!(
                        matches!(admission, Admission::Pass(_)),
                        "{pack}: snapshot scalar U+{cp:04X} rejected: {admission:?}"
                    );
                }
            }
        }

        // Verify boundary scalars immediately outside snapshot ranges are refused by Repertoire.
        // Because `pack_profile` sets no rules, no class is delegated.
        let contains_cp = |cp: u32| -> bool {
            let idx = included_ranges.partition_point(|&(start, _)| start <= cp);
            idx.checked_sub(1)
                .and_then(|i| included_ranges.get(i))
                .is_some_and(|&(start, end)| cp >= start && cp <= end)
        };
        for &(first, last) in &included_ranges {
            for candidate in [first.saturating_sub(1), last.saturating_add(1)] {
                if !contains_cp(candidate)
                    && let Some(ch) = char::from_u32(candidate)
                {
                    buf.clear();
                    buf.push(ch);
                    match admit(&pack_profile, buf.as_str())? {
                        Admission::Refuse(refused) => {
                            assert_eq!(
                                witnesses(&refused),
                                [format!("repertoire E[0,{})", ch.len_utf8())],
                                "{pack}: neighbor U+{candidate:04X}"
                            );
                        }
                        other @ Admission::Pass(_) => {
                            return Err(format!(
                                "{pack}: neighbor U+{candidate:04X} outside snapshot was not refused: {other:?}"
                            ));
                        }
                    }
                }
            }
        }
    }

    // Without a governing rule, U+3000 is refused by repertoire; with ideographic-space it is
    // delegated to that rule. Algorithmic Hangul composition stays
    // in east-asian-text.
    let cjk_profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(PackId::EAST_ASIAN_TEXT.into()))
        .build()
        .map_err(|e| format!("{e:?}"))?;
    match admit(&cjk_profile, "!\u{3000}!")? {
        Admission::Refuse(refused) => {
            assert_eq!(witnesses(&refused), ["repertoire E[1,4)"]);
        }
        other @ Admission::Pass(_) => {
            return Err(format!(
                "east-asian-text accepted U+3000 between ASCII without a separator rule: {other:?}"
            ));
        }
    }
    let cjk_with_sep = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(PackId::EAST_ASIAN_TEXT.into()))
        .action(RuleId::IDEOGRAPHIC_SPACE, Action::Reject)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    assert!(accepted(&cjk_with_sep, "漢\u{3000}!")?.is_some());
    match admit(&cjk_with_sep, "!\u{3000}!")? {
        Admission::Refuse(refused) => {
            assert_eq!(witnesses(&refused), ["ideographic-space@1 E[1,4)"]);
        }
        other @ Admission::Pass(_) => {
            return Err(format!(
                "ideographic-space accepted U+3000 between ASCII: {other:?}"
            ));
        }
    }
    assert!(accepted(&cjk_profile, "\u{1100}\u{1161}")?.is_some());

    Ok(())
}

// 14. Repertoire relaxation and mode consistency for field profiles (prose, label).
#[test]
fn repertoire_relaxation_and_mode_consistency_for_fields() -> TestResult {
    let mut inputs: Vec<&'static str> = pack_union_corpus();
    inputs.extend([
        "Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t",
        "שָׁלוֹם",
        "مُحَمَّدٌ",
        "བོད་སྐད།",
        "ཀ\u{0F71}\u{0F72}\u{0F7A}\u{0F7C}\u{0F80}\u{0F74}",
        "t\u{0361}ʃəˈnɪtɪk n\u{0329}",
        "ἀρχή",
        "محمد",
        "שלום",
        "ကာ",
        "a\u{200B}b",
        "a\u{2010}e\u{0301}",
        "   ",
        "a\tb",
        "a \t\n",
        "a\u{3000}b",
        "a\u{2028}b",
        "!\u{0301}",
        "#\u{FE0F}\u{20E3}\u{0301}",
        " \u{102C}",
        "\u{24B6}dmin",
    ]);

    let pack_sets: Vec<PackSet> = (1..PACK_COMBINATIONS)
        .map(pack_set_for_mask)
        .collect::<Result<_, _>>()?;

    for &preset in PresetId::ALL {
        let unrestricted = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .map_err(|e| format!("{e:?}"))?;

        let mut unrestricted_snaps = Vec::with_capacity(inputs.len());
        for &input in &inputs {
            unrestricted_snaps.push(snapshot(&admit(&unrestricted, input)?));
        }

        for packs in &pack_sets {
            let pack_profile = PolicyBuilder::new(Edition::U18)
                .preset(preset)
                .repertoire(Repertoire::packs(*packs))
                .build()
                .map_err(|e| format!("{e:?}"))?;

            for (idx, &input) in inputs.iter().enumerate() {
                let AdmissionSnapshot::Pass {
                    output: pack_out, ..
                } = snapshot(&admit(&pack_profile, input)?)
                else {
                    continue;
                };

                let Some(unr_snap) = unrestricted_snaps.get(idx) else {
                    return Err("missing unrestricted snapshot".to_owned());
                };
                match unr_snap {
                    AdmissionSnapshot::Pass {
                        output: unr_out, ..
                    } => {
                        assert_eq!(
                            unr_out, &pack_out,
                            "{preset} mode consistency mismatch for {input:?} with {packs:?}"
                        );
                    }
                    other @ AdmissionSnapshot::Refuse { .. } => {
                        return Err(format!(
                            "{preset} repertoire relaxation violated for {input:?} with {packs:?}: packs passed, unrestricted gave {other:?}"
                        ));
                    }
                }
            }
        }
    }

    Ok(())
}

// 15. Exhaustive length 0..=5 interaction test for paste-debris × unconditionally-deleted debris.
#[test]
fn paste_debris_contextual_zwsp_exhaustive_debris_interaction() -> TestResult {
    let alphabet: [char; 7] = ['ก', 'ข', '\u{00AD}', '\u{200B}', '\u{FEFF}', 'a', ' '];
    let mut all_strings = Vec::with_capacity(19_608);
    all_strings.push(String::new());
    let mut frontier = vec![String::new()];
    for _len in 1..=5 {
        let mut next_frontier = Vec::with_capacity(frontier.len() * alphabet.len());
        for prefix in &frontier {
            for &ch in &alphabet {
                let mut s = String::with_capacity(prefix.len() + ch.len_utf8());
                s.push_str(prefix);
                s.push(ch);
                all_strings.push(s.clone());
                next_frontier.push(s);
            }
        }
        frontier = next_frontier;
    }
    assert_eq!(all_strings.len(), 19_608);

    let se_asian = Edition::U18
        .unicode()
        .script_set_from_names(&["Thai", "Khmr", "Laoo", "Mymr"])
        .ok_or_else(|| "missing SE Asian scripts".to_owned())?;
    // Strip what the selected passes delete unconditionally, then keep each U+200B that stands
    // directly between Southeast Asian letters. A soft hyphen stays, and counts as a neighbour,
    // unless soft-hyphens removed it first.
    let strip_first = |input: &str, soft_hyphens: bool| -> String {
        // A U+FEFF is deleted only where it starts the text.
        let input = input.strip_prefix('\u{FEFF}').unwrap_or(input);
        let stripped: String = input
            .chars()
            .filter(|&ch| {
                let deleted = ch == '\u{2060}' || (soft_hyphens && ch == '\u{00AD}');
                !deleted
            })
            .collect();
        let mut out = String::with_capacity(stripped.len());
        let mut prev: Option<char> = None;
        // The latest scalar other than U+200B: a direction mark or soft hyphen that repeats it
        // goes.
        let mut last_other: Option<char> = None;
        let mut chars = stripped.char_indices();
        while let Some((_, ch)) = chars.next() {
            if ch != '\u{200B}' {
                let repeat = matches!(ch, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{00AD}')
                    && last_other == Some(ch);
                last_other = Some(ch);
                if repeat {
                    prev = Some(ch);
                    continue;
                }
            }
            // A run of U+200B is one break: only its first is judged and kept.
            if ch == '\u{200B}' && prev == Some('\u{200B}') {
                continue;
            }
            if ch == '\u{200B}' {
                let prev_ok = prev.is_some_and(|p| {
                    Edition::U18
                        .unicode()
                        .letter_scripts(p)
                        .is_some_and(|s| s.intersects(se_asian))
                        || Edition::U18
                            .unicode()
                            .mark_scripts(p)
                            .is_some_and(|s| s.intersects(se_asian))
                });
                let next_ok = chars
                    .as_str()
                    .chars()
                    .find(|&n| n != '\u{200B}')
                    .is_some_and(|n| {
                        Edition::U18
                            .unicode()
                            .letter_scripts(n)
                            .is_some_and(|s| s.intersects(se_asian))
                    });
                if prev_ok && next_ok {
                    out.push(ch);
                }
            } else {
                out.push(ch);
            }
            prev = Some(ch);
        }
        out
    };

    // The paste repair alone, as prose selects it, and after the soft-hyphen repair, as
    // label selects them.
    let paste_only = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let shy_then_paste = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::SOFT_HYPHENS, Action::Repair)
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let passes = [
        (&paste_only, false, PresetId::PROSE),
        (&shy_then_paste, true, PresetId::LABEL),
    ];

    for input in &all_strings {
        for (policy, soft_hyphens, field) in passes {
            let admission = admit(policy, input.as_str())?;
            let Admission::Pass(acc) = &admission else {
                return Err(format!("{policy} failed on {input:?}: {admission:?}"));
            };
            let actual = acc.as_str();
            let reference = strip_first(input, soft_hyphens);
            let declared = substitute_declared_spellings(field, input, true)?;
            assert_eq!(
                actual, reference,
                "{field}: simultaneous vs strip-first disagreement on {input:?}"
            );
            assert_eq!(
                actual, declared,
                "{field}: simultaneous vs declared equivalence disagreement on {input:?}"
            );

            // A second U+FEFF at the start is text, which invisibles refuses in every preset;
            // this pass alone keeps it, and admitting the output again reads it as the first.
            if actual.starts_with('\u{FEFF}') {
                continue;
            }
            let re_acc = accepted(policy, actual)?
                .ok_or_else(|| format!("idempotence failed on {input:?} -> {actual:?}"))?;
            assert_eq!(re_acc.as_str(), actual);
            assert!(
                re_acc.repairs().is_empty(),
                "non-empty ledger on idempotence re-entry for {input:?} -> {actual:?}"
            );
        }
    }

    // Explicit U+2060 interaction checks alongside U+00AD and U+FEFF: the soft hyphen kept, then
    // removed first.
    for (input, kept, removed) in [
        ("ก\u{00AD}\u{200B}ข", "ก\u{00AD}ข", "ก\u{200B}ข"),
        ("ก\u{200B}\u{00AD}ข", "ก\u{00AD}ข", "ก\u{200B}ข"),
        ("\u{FEFF}ก\u{2060}\u{200B}ข", "ก\u{200B}ข", "ก\u{200B}ข"),
        // A U+FEFF inside the text stays and ends the run, so neither U+200B is at a word break.
        ("ก\u{200B}\u{FEFF}\u{200B}ข", "ก\u{FEFF}ข", "ก\u{FEFF}ข"),
        // A run of U+200B at a word break keeps one, with deleted characters inside it too.
        ("ก\u{200B}\u{200B}ข", "ก\u{200B}ข", "ก\u{200B}ข"),
        ("ก\u{200B}\u{2060}\u{200B}ข", "ก\u{200B}ข", "ก\u{200B}ข"),
        // A soft hyphen ends a run only while it stays.
        ("ก\u{200B}\u{00AD}\u{200B}ข", "ก\u{00AD}ข", "ก\u{200B}ข"),
    ] {
        for (policy, soft_hyphens, expected) in
            [(&paste_only, false, kept), (&shy_then_paste, true, removed)]
        {
            let out = accepted(policy, input)?
                .ok_or_else(|| format!("unexpected refusal on {input:?}"))?
                .into_cow()
                .into_owned();
            assert_eq!(out, expected, "{input:?}");
            assert_eq!(strip_first(input, soft_hyphens), expected, "{input:?}");
        }
    }

    // The presets that repair paste debris; source refuses it instead.
    for &preset in PresetId::ALL.iter().filter(|preset| {
        preset
            .expansion()
            .contains(&(RuleId::PASTE_DEBRIS, Action::Repair))
    }) {
        let profile = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .map_err(|e| format!("{e:?}"))?;
        let (total, accepted_count) = check_completeness_and_soundness(
            preset,
            &profile,
            all_strings.iter().map(String::as_str),
            "debris_interaction_7scalar",
        )?;
        assert_eq!(total, 19_608);
        assert!(accepted_count > 10_000);
        for input in &all_strings {
            if let Some(acc) = accepted(&profile, input.as_str())? {
                let re_acc = accepted(&profile, acc.as_str())?
                    .ok_or_else(|| format!("{preset} idempotence failed on {input:?}"))?;
                assert_eq!(re_acc.as_str(), acc.as_str());
                assert!(re_acc.repairs().is_empty());
            }
        }
    }

    Ok(())
}

/// Every string of up to `max_len` scalars of `alphabet`, the empty string first.
fn strings_over(alphabet: &[char], max_len: usize) -> Vec<String> {
    let mut all = vec![String::new()];
    let mut last = vec![String::new()];
    for _ in 0..max_len {
        let mut next = Vec::with_capacity(last.len() * alphabet.len());
        for prefix in &last {
            for &c in alphabet {
                let mut s = prefix.clone();
                s.push(c);
                next.push(s);
            }
        }
        all.extend(next.iter().cloned());
        last = next;
    }
    all
}

/// Whether `input` has a tab or a soft hyphen directly before a zero-width non-joiner. Replacing
/// the tab or deleting the soft hyphen merges the non-joiner into the cluster before it, which
/// the structural check refuses for every repair; the policy without that repair accepts the text
/// only because `paste-debris` deletes the stray non-joiner in a later pass.
fn control_before_non_joiner(input: &str) -> bool {
    input.contains("\t\u{200C}") || input.contains("\u{00AD}\u{200C}")
}

/// Whether `refused` holds anything other than `rule`'s own refusal of what it does not repair
/// (`controls-except-lf` repairs a tab and refuses the other controls).
fn refused_beyond_own_rule(refused: &Refused, rule: RuleId) -> bool {
    refused.violations().iter().any(|violation| {
        !(violation.at() == CheckPoint::Candidate
            && matches!(violation.reason(), Reason::Rule { id, .. } if *id == rule))
    })
}

/// A repair must not turn text the policy otherwise accepts into text it refuses. For each preset
/// and each rule it repairs, whatever the preset with that rule permitted accepts, the preset
/// accepts too: a repair that rewrote or deleted the base a following mark attaches to, or made a
/// run, an edge or a word that another selected rule refuses, would fail here. For each other
/// repairable rule added to a preset, the repaired text must pass the preset's rules; there a
/// structural refusal is the repair declining an edit that would move a grapheme boundary, as
/// trimming a space that carries a mark does in `source`, which refuses no detached mark. The
/// alphabet holds the bases, marks, spaces and invisibles the repairs touch.
#[test]
fn a_repair_never_turns_accepted_text_into_refused_text() -> TestResult {
    let alphabet = [
        'a', '\u{0431}', '\u{6771}', ' ', '\t', '\n', '\r', '\u{00A0}', '\u{2009}', '\u{3000}',
        '\u{0301}', '\u{0C3E}', '\u{2010}', '\u{FB01}', '\u{00B4}', '\u{00AD}', '\u{200B}',
        '\u{2060}', '\u{200C}', '\u{2028}',
    ];
    let inputs = strings_over(&alphabet, 3);
    let repairable: Vec<RuleId> = RuleId::ALL
        .iter()
        .copied()
        .filter(|rule| rule.repair_impact().is_some())
        .collect();
    assert_eq!(repairable.len(), 15);
    let build = |preset: PresetId, rule: RuleId, action: Action| {
        PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .action(rule, action)
            .build()
            .map_err(|e| format!("{preset} {rule}={action:?}: {e:?}"))
    };
    let mut failures = Vec::new();
    let mut checked = 0usize;
    for &preset in PresetId::ALL {
        for &rule in &repairable {
            let own = preset.expansion().contains(&(rule, Action::Repair));
            let without = build(preset, rule, Action::Permit)?;
            let with = build(preset, rule, Action::Repair)?;
            let mut shown = 0;
            for input in &inputs {
                if accepted(&without, input.as_str())?.is_none() {
                    continue;
                }
                checked += 1;
                let Admission::Refuse(refused) = admit(&with, input.as_str())? else {
                    continue;
                };
                let failed = match refused.at() {
                    CheckPoint::Repair(_) => own && !control_before_non_joiner(input),
                    _ => refused_beyond_own_rule(&refused, rule),
                };
                if failed && shown < 3 {
                    shown += 1;
                    failures.push(format!(
                        "{preset} repairing {rule}: {input:?}: {:?}",
                        refused.violations()
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "a repair refused text the policy accepts without it:\n{}",
        failures.join("\n")
    );
    // Enough accepted inputs for the property to bite.
    assert!(checked > 100_000, "only {checked} accepted inputs checked");
    Ok(())
}
