//! Multilingual orthographic coverage under unrestricted `prose@1` and `label@1`,
//! plus explicit `latin-text@1` vs `Repertoire::unrestricted()` boundary checks.
#![forbid(unsafe_code)]
#![allow(clippy::panic, clippy::unwrap_used)]

use text_policy::{
    Admission, CheckPoint, Edition, Location, MatchKind, Options, PackId, PolicyBuilder, PresetId,
    Reason, Repertoire,
};

const OPTIONS: Options = Options::for_max_input(4096);

struct OrthographyCase {
    name: &'static str,
    input: &'static str,
    expected_prose: &'static str,
    expected_label: &'static str,
}

macro_rules! same {
    ($name:literal, $text:literal) => {
        OrthographyCase {
            name: $name,
            input: $text,
            expected_prose: $text,
            expected_label: $text,
        }
    };
}

const CASES: &[OrthographyCase] = &[
    same!("yoruba_multi_scalar", "Ọjọ́ ìsinmi ẹ̀kọ́ m\u{0304} n\u{0304}"),
    same!("navajo_nasal_tone", "Diné bizaad ą́ ę́ į́ ǫ́"),
    same!("guarani_nasal_tilde", "Ñeʼẽ g\u{0303}uaig\u{0303}ui"),
    same!(
        "lithuanian_accented_i_ogonek",
        "i\u{0307}\u{0301} į\u{0303}"
    ),
    same!("hawaiian_okina_kahako", "Hawaiʻi ʻōlelo"),
    same!("uzbek_and_samoan", "Oʻzbek faʼa Sāmoa"),
    same!("vietnamese_stacked_diacritics", "Tiếng Việt phở ẵm"),
    same!("polish_orthography", "Zażółć gęślą jaźń"),
    same!("czech_orthography", "Příliš žluťoučký kůň"),
    same!("finnish_orthography", "Ääkköset yössä šakki"),
    same!("turkish_dotted_dotless_i", "İstanbul ılık ığdır"),
    same!("welsh_circumflex", "Tŷ ŵy Cymraeg"),
    same!("igbo_underdots", "Igbo ị ọ ụ ṅ"),
    same!("greek_monotonic_dialytika", "Ελληνικά αθήνα ΐ ΰ"),
    same!(
        "cyrillic_bulgarian_macedonian_ukrainian_serbian",
        "Български ѝ македонски ѐ українська ї є ґ српски ђ љ њ"
    ),
    same!("arabic_script", "العربية سلام عليكم"),
    same!("persian_zwnj", "می\u{200C}خواهم"),
    same!("hebrew_niqqud", "עִבְרִית שָׁלוֹם"),
    same!(
        "devanagari_zwj_zwnj_conjuncts",
        "हिन्दी क्\u{200D}ष क्\u{200C}ष"
    ),
    same!("tamil_script", "தமிழ் வணக்கம்"),
    same!("bengali_script", "বাংলা নমস্কার"),
    // Ra-phala: RA, ZWJ, VIRAMA, YA keeps the RA from becoming a reph (The Unicode Standard,
    // section 12.2, "Interaction of Repha and Ya-phalaa").
    same!(
        "bengali_ra_phala_zwj",
        "\u{09B0}\u{200D}\u{09CD}\u{09AF}\u{09BE}\u{09AC}"
    ),
    // A Persian suffix after a number, kept apart by ZWNJ as after a word.
    same!(
        "persian_number_suffix_zwnj",
        "\u{06F1}\u{06F2}\u{200C}\u{0645}\u{0627}\u{0647}"
    ),
    // ZWJ after a letter that joins on both sides shows its joined form, as in an abbreviation.
    same!(
        "persian_joining_form_zwj",
        "\u{06A9}\u{200D} \u{0645}\u{200D}."
    ),
    // Greek letters that look like no Latin letter, in technical text.
    same!(
        "greek_in_technical_text",
        "5\u{03BC}s \u{0394}t 3\u{03A9}m 2\u{03C0}r \u{03BB}max"
    ),
    same!(
        "thai_lao_khmer_myanmar_zwsp_and_vs",
        "ภาษา\u{200B}ไทย กำ ກຳ ខ្មែរ \u{1000}\u{1031}\u{FE00}"
    ),
    OrthographyCase {
        name: "japanese_kanji_leading_ideographic_spaces_ivd_sv_halfwidth",
        input: "\u{3000}\u{3000}𠮷田 日本語 \u{3402}\u{E0100} 、\u{FE00} ｶﾞ",
        expected_prose: "\u{3000}\u{3000}𠮷田 日本語 \u{3402}\u{E0100} 、\u{FE00} ｶﾞ",
        expected_label: "𠮷田 日本語 \u{3402}\u{E0100} 、\u{FE00} ｶﾞ",
    },
    same!("korean_hangul", "한국어 가나다"),
    same!(
        "mongolian_free_variation_selector",
        "ᠮᠣᠩᠭᠣᠯ \u{1820}\u{180B}"
    ),
    same!("georgian_script", "ქართული ენა"),
    same!("armenian_script", "Հայերեն լեզու"),
    same!("ethiopic_script", "አማርኛ ሰላም"),
    same!("cherokee_script", "ᏣᎳᎩ ᎦᏬᏂᎯᏍᏗ"),
    same!("canadian_aboriginal_syllabics", "ᐃᓄᒃᑎᑐᑦ ᓈᒻᒪᒃᑐᖅ"),
    same!("ogham_feather_marks_and_space", "᚛ᚐ ᚁ᚜"),
    same!(
        "emoji_18_sequences",
        "👩\u{200D}👩\u{200D}👧\u{200D}👦 1\u{FE0F}\u{20E3} 🏴\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F} \u{203C}\u{FE0F} 👍🏻"
    ),
];

#[test]
fn unrestricted_prose_and_label_admit_and_reenter_idempotently() {
    for field_id in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(field_id)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();

        for case in CASES {
            let expected = if field_id == PresetId::PROSE_V1 {
                case.expected_prose
            } else {
                case.expected_label
            };
            let acc1 = match profile.admit(case.input, &OPTIONS).unwrap() {
                Admission::Pass(acc) => acc,
                other @ Admission::Refuse(_) => panic!(
                    "expected Pass for case `{}` under field `{}`, got {other:?}",
                    case.name, field_id
                ),
            };
            assert_eq!(
                acc1.as_str(),
                expected,
                "unexpected output for case `{}` under field `{}`",
                case.name,
                field_id
            );

            let acc2 = match profile.admit(acc1.as_str(), &OPTIONS).unwrap() {
                Admission::Pass(acc) => acc,
                other @ Admission::Refuse(_) => panic!(
                    "expected idempotent Pass on reentry for case `{}` under field `{}`, got {other:?}",
                    case.name, field_id
                ),
            };
            assert_eq!(
                acc2.as_str(),
                acc1.as_str(),
                "idempotent output mismatch for case `{}` under field `{}`",
                case.name,
                field_id
            );
            assert!(
                acc2.repairs().is_empty(),
                "expected empty ledger on reentry for case `{}` under field `{}`, got {:?}",
                case.name,
                field_id,
                acc2.repairs()
            );
        }
    }
}

#[test]
fn latin_v1_pack_refuses_multi_scalar_orthographies_admitted_by_unrestricted() {
    for field_id in [PresetId::PROSE_V1, PresetId::LABEL_V1] {
        let restricted = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(field_id)
            .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
            .build()
            .unwrap();
        let unrestricted = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(field_id)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();

        for (label, sample) in [
            ("yoruba_e_dot_acute", "ẹ́"),
            ("guarani_g_tilde", "g\u{0303}"),
        ] {
            // The letter and its marks are one spelling the pack lacks.
            match restricted.admit(sample, &OPTIONS).unwrap() {
                Admission::Refuse(refused) => {
                    assert_eq!(refused.at(), CheckPoint::Candidate);
                    let whole = 0..sample.len();
                    let violations: Vec<(&Reason, Location<'_>)> = refused
                        .violations()
                        .iter()
                        .map(|violation| (violation.reason(), violation.location()))
                        .collect();
                    assert_eq!(
                        violations,
                        [(
                            &Reason::OutsideRepertoire {
                                kind: MatchKind::UnsupportedSpelling
                            },
                            Location::Exact(whole)
                        )],
                        "`{label}` under `{field_id}`"
                    );
                }
                other @ Admission::Pass(_) => panic!(
                    "expected Refusal under latin-text@1 for `{label}` (`{field_id}`), got {other:?}"
                ),
            }

            match unrestricted.admit(sample, &OPTIONS).unwrap() {
                Admission::Pass(acc) => assert_eq!(acc.as_str(), sample),
                other @ Admission::Refuse(_) => panic!(
                    "expected Pass under unrestricted for `{label}` (`{field_id}`), got {other:?}"
                ),
            }
        }
    }
}
