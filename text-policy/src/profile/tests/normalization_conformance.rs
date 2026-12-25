#![allow(clippy::panic, clippy::unwrap_used)]
use crate::Edition;

use crate::accounting::Unmetered;
use crate::{Action, Admission, Exhaustion, Options, PolicyBuilder, Repertoire, RuleId};
#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
use crate::{Policy, Subject};

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[path = "../../../../bounded-unicode/src/normalization/composition.rs"]
mod composition;
#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[path = "../../../../bounded-unicode/src/normalization/decomposition.rs"]
#[allow(dead_code)]
mod decomposition;

fn nfc(input: &str) -> Result<String, Exhaustion> {
    Ok(Edition::U18_0_2026
        .unicode()
        .nfc_scalars(input, &mut Unmetered)?
        .into_iter()
        .collect())
}

#[cfg(all(feature = "emoji-data", feature = "ivd-data"))]
#[test]
fn nfc_table_inputs_preserve_reject_only_matches_in_isolation() {
    let budget = Options::for_max_input(u64::MAX).with_output_bytes(u64::MAX);
    let reject_profiles: Vec<(RuleId, Policy)> = RuleId::ALL
        .iter()
        .copied()
        .filter(|id| !id.descriptor().is_repairable())
        .map(|id| {
            let profile = PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .action(id, Action::Reject)
                .build()
                .unwrap();
            (id, profile)
        })
        .collect();
    let matches = |text: &str| {
        let mut matched = Vec::new();
        for &(id, ref profile) in &reject_profiles {
            if let Admission::Refuse(refused) = profile.admit(text, &budget).unwrap() {
                assert_eq!(refused.count(Subject::Rule(id)), refused.total());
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
            .unicode()
            .normalization_changes(
                ch.encode_utf8(&mut [0; 4]),
                true,
                &mut Unmetered,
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
    for &cp in decomposition::CANONICAL_DECOMPOSITION_KEYS {
        let input: String = Edition::U18_0_2026
            .unicode()
            .decomposition_values(scalar(cp))
            .unwrap()
            .unwrap()
            .iter()
            .map(|&cp| scalar(cp))
            .collect();
        compare(&input, &nfc(&input).unwrap());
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
        .map(|&entry| {
            let a = u32::try_from(entry >> 42).unwrap();
            let b = u32::try_from((entry >> 21) & 0x1F_FFFF).unwrap();
            (a, b)
        })
        .chain(hangul)
    {
        let input: String = [scalar(a), scalar(b)].into_iter().collect();
        let normalized = nfc(&input).unwrap();
        compare(&input, &normalized);
        pairs += 1;
    }
    assert_eq!(pairs, 961 + 11_172);
}

#[test]
fn whole_and_segmented_nfc_follow_all_five_corpus_columns() {
    let budget = Options::for_max_input(u64::MAX).with_output_bytes(u64::MAX);
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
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
            assert_eq!(&nfc(input).unwrap(), expected, "{row}");
            let Admission::Pass(accepted) = profile.admit(input.as_str(), &budget).unwrap() else {
                panic!("{row}: refused");
            };
            assert_eq!(accepted.as_str(), expected, "{row}");
        }
        rows += 1;
    }
    assert_eq!(rows, 20_171);
}
