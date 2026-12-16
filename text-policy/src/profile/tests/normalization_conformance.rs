#![allow(clippy::unwrap_used)]
use bounded_unicode::Edition;

use crate::accounting::WorkMeter;
use crate::{Budget, Exhaustion, PolicyBuilder, Profile, Repertoire, ReportOptions, RuleId};
#[cfg(feature = "emoji-data")]
use crate::{DecidingTarget, Outcome};

#[cfg(feature = "emoji-data")]
#[path = "../../../../bounded-unicode/src/normalization/composition.rs"]
mod composition;
#[cfg(feature = "emoji-data")]
#[path = "../../../../bounded-unicode/src/normalization/decomposition.rs"]
#[allow(dead_code)]
mod decomposition;

fn nfc(input: &str, work: &mut WorkMeter) -> Result<String, Exhaustion> {
    Ok(Edition::U18_0_2026
        .nfc_scalars(input, work)?
        .into_iter()
        .collect())
}

#[cfg(feature = "emoji-data")]
#[test]
fn nfc_table_inputs_preserve_reject_only_matches_in_isolation() {
    let budget = Budget::new()
        .with_input_bytes(u64::MAX)
        .with_work(u64::MAX)
        .with_output_bytes(u64::MAX);
    let opts = ReportOptions::new().counts(false).findings(0);
    let reject_profiles: Vec<(RuleId, Profile)> = RuleId::ALL
        .iter()
        .copied()
        .filter(|id| !id.descriptor().is_repairable())
        .map(|id| {
            let profile = Profile::from_resolved_policy(
                PolicyBuilder::new()
                    .repertoire(Repertoire::unrestricted())
                    .reject(id)
                    .build()
                    .unwrap(),
            )
            .unwrap();
            (id, profile)
        })
        .collect();
    let matches = |text: &str| {
        let mut matched = Vec::new();
        for &(id, ref profile) in &reject_profiles {
            if let Outcome::Refuse(refused) =
                profile.evaluate_with_options(text, budget, &opts).outcome()
            {
                assert_eq!(
                    refused.deciding_refusal().target(),
                    &DecidingTarget::Rule(id)
                );
                matched.push(id);
            }
        }
        matched
    };
    let compare = |before: &str, after: &str| {
        if before != after {
            assert_eq!(matches(before), matches(after), "{before:?} -> {after:?}");
        }
    };

    let scalar = |cp| char::from_u32(cp).unwrap();
    let mut singletons = 0;
    for ch in char::MIN..=char::MAX {
        Edition::U18_0_2026
            .normalization_changes(
                ch.encode_utf8(&mut [0; 4]),
                true,
                &mut WorkMeter::new(u64::MAX),
                |change, _| {
                    compare(
                        change.source(),
                        &change
                            .normalized_scalars()
                            .iter()
                            .copied()
                            .collect::<String>(),
                    );
                    Ok(())
                },
            )
            .unwrap();
        singletons += 1;
    }
    assert_eq!(singletons, 1_112_064);

    // Include raw decomposition spellings, including excluded pairs that
    // NFC never composes to the scalar listed in the decomposition table.
    for &(cp, _, _) in decomposition::CANONICAL_DECOMPOSITION {
        let input: String = Edition::U18_0_2026
            .decomposition_values(scalar(cp))
            .unwrap()
            .unwrap()
            .iter()
            .map(|&cp| scalar(cp))
            .collect();
        compare(&input, &nfc(&input, &mut WorkMeter::new(u64::MAX)).unwrap());
    }

    let hangul = (0x1100..=0x1112)
        .flat_map(|l| (0x1161..=0x1175).map(move |v| (l, v)))
        .chain(
            (0xAC00..=0xD7A3)
                .step_by(28)
                .flat_map(|lv| (0x11A8..=0x11C2).map(move |t| (lv, t))),
        );
    let mut pairs = 0;
    for (a, b) in composition::COMPOSITION
        .iter()
        .map(|&(a, b, _)| (a, b))
        .chain(hangul)
    {
        let input: String = [scalar(a), scalar(b)].into_iter().collect();
        let normalized = nfc(&input, &mut WorkMeter::new(u64::MAX)).unwrap();
        compare(&input, &normalized);
        pairs += 1;
    }
    assert_eq!(pairs, 961 + 11_172);
}

#[test]
fn whole_and_segmented_nfc_follow_all_five_corpus_columns() {
    let budget = Budget::new()
        .with_input_bytes(u64::MAX)
        .with_work(u64::MAX)
        .with_output_bytes(u64::MAX);
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(&[RuleId::NON_NFC_V1])
            .build()
            .unwrap(),
    )
    .unwrap();
    let mut rows = 0;
    for line in
        include_str!("../../../../bounded-unicode/tools/ucd-18.0.0/NormalizationTest.txt").lines()
    {
        let row = line.split('#').next().unwrap_or_default().trim();
        if row.is_empty() || row.starts_with('@') {
            continue;
        }
        let mut columns = row.split(';').map(|col| {
            col.split_whitespace()
                .map(|cp| {
                    u32::from_str_radix(cp, 16)
                        .ok()
                        .and_then(char::from_u32)
                        .unwrap()
                })
                .collect::<String>()
        });
        let cols: [String; 5] = std::array::from_fn(|_| columns.next().unwrap());
        let [c1, c2, c3, c4, c5] = &cols;
        for (input, expected) in [(c1, c2), (c2, c2), (c3, c2), (c4, c4), (c5, c4)] {
            assert_eq!(
                &nfc(input, &mut WorkMeter::new(u64::MAX)).unwrap(),
                expected,
                "{row}"
            );
            assert_eq!(
                profile
                    .evaluate_with_options(input.as_str(), budget, &ReportOptions::default())
                    .accepted()
                    .unwrap()
                    .as_str(),
                expected,
                "{row}"
            );
        }
        rows += 1;
    }
    assert_eq!(rows, 20_171);
}
