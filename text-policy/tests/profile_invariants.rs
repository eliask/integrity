#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;

use text_policy::{Budget, PackId, PackSet, Profile, ProfileResult, SourceText, Verdict};
use unicode_normalization::UnicodeNormalization;

// Match the inspector's default findings cap. Budget exhaustion is covered in
// conformance.rs and work_budgets.rs.
const BUDGET: Budget = Budget::new()
    .with_input_bytes(4096)
    .with_work(1_048_576)
    .with_findings(100)
    .with_output_bytes(4096);
const IDS: [&str; 2] = ["prose@1", "label@1"];
const PACKS: [PackId; 4] = [
    PackId::LATIN_V1,
    PackId::GREEK_LIMITED_V1,
    PackId::CYRILLIC_LIMITED_V1,
    PackId::CJK_LIMITED_V1,
];
const PACK_COMBINATIONS: usize = 1 << PACKS.len();

fn inputs() -> BTreeSet<String> {
    // Field-profile cases from field_profiles.rs, including its NFC and NFD
    // orthography samples and the inputs it builds from separators and scalars.
    let orthographies = [
        "Καλημέρα σας, πώς είστε;",
        "Всё хорошо, ещё увидимся.",
        "Українська мова єднає, ґанок біля хати.",
        "Добро јутро, људи! Ђорђе чита књигу.",
        "Казах ѝ новината. КАЗАХ Ѝ НОВИНАТА.",
        "Сѐ е добро. СЀ Е ДОБРО.",
        "　「おはよう」、みんなで学校へ行こう。",
        "二〇二六年に会いましょう。",
        "今天我们一起学习中文。",
        "我们二〇二六年见。",
        "今天我們一起學習中文。",
        "𠮟る",
        "鿏和鿔都是化学元素。",
        "㶲分析",
        "𨧀和䥑都是化學元素。",
        "안녕하세요! 같이 한글을 읽어요.",
        "ㄱ자 모양",
        "ㄷ 불규칙 활용",
        "ㅋㅋㅋ",
        "　「」",
        "が　text",
        "Tシャツ iPhone用 K팝",
        "Hyvää päivää, ystävä!",
        "På lördag äter vi blåbär.",
        "Sie sagte: „Schöne Grüße!“",
        "Elle a dit « À bientôt ! »",
        "¿Dónde está el café? ¡Aquí!",
        "Zażółć gęślą jaźń.",
        "Příliš žluťoučký kůň úpěl ďábelské ódy.",
        "București, țara și tradițiile.",
        "Işık, ılık bir gün.",
        "Góðan dag, hvernig hefurðu það?",
        "Tiếng Việt thật đẹp.",
        "Ĳmuiden ligt aan zee.",
        "Mae'r dŵr yn oer.",
    ];
    let cases = [
        "ab",
        "éé",
        "abc",
        "hy\u{00AD}phen\u{00A0}e\u{0301}",
        "\u{FEFF}\u{1FEF}",
        "\u{FEFF}\u{037E}",
        "`",
        ";",
        "時々",
        "人々",
        "佐々木",
        "〆切",
        "山﨑",
        "々\u{3000}!",
        "!\u{3000}々",
        "Latin　text",
        "á　text",
        "　!",
        "　ᄀ!",
        "ἀ",
        "ά",
        "ϐ",
        "α\u{0341}",
        "ｱ",
        "ゟ",
        "ㅥ",
        "〡",
        "〸",
        "Ａ",
        "𠀀",
        "𠮷",
        "ㄅ",
        "ᄀ",
        "ᅡ",
        "각ᆨ",
        "㋐",
        "A pаypal",
        "x\u{FEFF}éа",
        "Tシャツ",
        "iPhone用",
        "K팝",
        "A漢ㄅ",
        "A漢한",
        "aʼ",
        "ʼа",
        "a1а",
        "a-α",
        "aʻ",
        "!\u{0301}a\u{0301}а\u{0301}1",
        "aʼа",
        "한カ",
        "aλ",
        "é",
        "e\u{0301}",
        "ế",
        "ê\u{0301}",
        "e\u{0302}\u{0301}",
        "é\u{0301}",
        "x\u{0301}\u{0300}",
        "\u{0301}\u{0300}x",
        "a\u{102B}\u{0301}",
        "\u{FEFF}x\u{0301}",
        "!\u{0301}",
        "a\n\u{0301}x",
        "α\u{0341}β",
        "x\u{0301}y",
        "ι\u{0301}\u{0308}β",
        "  Å  ä  \r\nÖ  ",
        " \tÅ ä\u{202F}\r\n",
        "   ",
        "Å\nö",
        "a\u{2028}b",
        "Å\u{202F} ö",
    ];
    let mut inputs: BTreeSet<_> = cases.into_iter().map(str::to_owned).collect();
    inputs.insert("a".repeat(301));
    for text in orthographies {
        inputs.insert(text.nfc().collect());
        inputs.insert(text.nfd().collect());
    }
    for separator in [
        "\r", "\r\n", "\u{0085}", "\u{2028}", "\u{2029}", "\x0B", "\x0C",
    ] {
        inputs.insert(format!("a{separator}\u{0301}\u{0300}x"));
    }
    for ch in ['а', 'Ａ', '𝐀', '\t', 'ʻ', '\r'] {
        inputs.insert(format!("a{ch}b"));
    }

    // Pair each fragment with every other fragment, both on its own and
    // inside a word. This exercises boundaries without a random seed or OS data.
    let fragments = [
        "",
        "a",
        "e",
        "é",
        "α",
        "а",
        "ΐ",
        "й",
        "が",
        "漢",
        "〇",
        "𠮷",
        "「",
        "한",
        "ᄀ",
        "ᅡ",
        "ᆨ",
        "가",
        "가",
        "محمد",
        "שלום",
        "क",
        "\u{0301}",
        "\u{0327}",
        "\u{0302}\u{0301}",
        "\u{3099}",
        "\u{102B}",
        " ",
        "  ",
        "\t",
        "\r",
        "\n",
        "\r\n",
        "\u{00A0}",
        "\u{202F}",
        "\u{3000}",
        "\u{2028}",
        "\0",
        "\x1B",
        "\u{202E}",
        "\u{00AD}",
        "\u{200B}",
        "\u{200C}",
        "\u{2060}",
        "\u{FEFF}",
        "\u{FE0F}",
        "😀",
        "👩\u{200D}🔬",
        "#\u{FE0F}\u{20E3}",
        "\u{E0073}",
        "\u{2011}",
        "\u{212A}",
        "\u{E000}",
        "\u{0378}",
    ];
    for left in fragments {
        for right in fragments {
            inputs.insert(format!("{left}{right}"));
            inputs.insert(format!("a{left}{right}b"));
        }
    }
    inputs
}

fn configurations(id: &str) -> Vec<Profile> {
    (1..PACK_COMBINATIONS)
        .map(|mask| {
            let packs = PackSet::new(
                PACKS
                    .into_iter()
                    .enumerate()
                    .filter(|(index, _)| mask & (1 << index) != 0)
                    .map(|(_, pack)| pack),
            )
            .unwrap();
            Profile::field(id, packs).unwrap()
        })
        .collect()
}

fn apply<'a>(profile: &Profile, input: &'a str, findings: usize) -> ProfileResult<'a> {
    let result = profile
        .apply(input, BUDGET.with_findings(findings))
        .unwrap();
    assert!(
        matches!(result.verdict, Verdict::Pass | Verdict::Refuse(_)) && result.findings_complete(),
        "{profile:?} on {input:?} with findings cap {findings}: {:?}",
        result.verdict,
    );
    result
}

#[test]
fn adding_a_pack_preserves_a_pass() {
    let inputs = inputs();
    let mut passing_additions = 0;
    for id in IDS {
        let profiles = configurations(id);
        for input in &inputs {
            let verdicts: Vec<_> = profiles
                .iter()
                .map(|profile| apply(profile, input, BUDGET.findings()).verdict)
                .collect();
            for (index, (profile, verdict)) in profiles.iter().zip(&verdicts).enumerate() {
                if *verdict != Verdict::Pass {
                    continue;
                }
                let mask = index + 1;
                for (bit, pack) in PACKS.into_iter().enumerate() {
                    if mask & (1 << bit) != 0 {
                        continue;
                    }
                    let expanded = mask | (1 << bit);
                    assert_eq!(
                        verdicts.get(expanded - 1),
                        Some(&Verdict::Pass),
                        "{id} {:?} on {input:?} after adding {}",
                        profile.packs().collect::<Vec<_>>(),
                        pack.as_str(),
                    );
                    passing_additions += 1;
                }
            }
        }
    }
    println!(
        "{} inputs, {} passing one-pack additions",
        inputs.len(),
        passing_additions
    );
}

#[test]
fn accepted_output_passes_unchanged_on_reapplication() {
    let inputs = inputs();
    let mut accepted = 0;
    for id in IDS {
        for profile in configurations(id) {
            for input in &inputs {
                let result = apply(&profile, input, BUDGET.findings());
                if result.verdict == Verdict::Pass {
                    let output = result.output.as_deref().unwrap();
                    let again = apply(&profile, output, BUDGET.findings());
                    assert_eq!(
                        again.verdict,
                        Verdict::Pass,
                        "{profile:?}: {input:?} -> {output:?}"
                    );
                    assert_eq!(
                        again.output.as_deref(),
                        Some(output),
                        "{profile:?}: {input:?}"
                    );
                    assert!(
                        again.repairs.is_empty(),
                        "{profile:?}: {input:?} -> {output:?} repaired again: {:?}",
                        again.repairs
                    );
                    accepted += 1;
                }
            }
        }
    }
    println!("{} inputs, {} reapplications", inputs.len(), accepted);
}

#[test]
fn retained_findings_cap_preserves_the_verdict() {
    let inputs = inputs();
    for id in IDS {
        for profile in configurations(id) {
            for input in &inputs {
                let full = apply(&profile, input, BUDGET.findings());
                for cap in [0, 1] {
                    let limited = apply(&profile, input, cap);
                    assert_eq!(
                        limited.verdict, full.verdict,
                        "{profile:?} on {input:?} with findings cap {cap}"
                    );
                }
            }
        }
    }
}

#[test]
fn repair_ranges_slice_the_original_input() {
    let inputs = inputs();
    let mut repairs = 0;
    for id in IDS {
        for profile in configurations(id) {
            for input in &inputs {
                let result = apply(&profile, input, BUDGET.findings());
                for repair in result.repairs {
                    assert_eq!(repair.text, SourceText::Input, "{profile:?}: {input:?}");
                    assert!(
                        input.get(repair.source.clone()).is_some(),
                        "{profile:?} reported {repair:?} on {input:?}"
                    );
                    repairs += 1;
                }
            }
        }
    }
    println!("{} inputs, {} repair ranges", inputs.len(), repairs);
}
