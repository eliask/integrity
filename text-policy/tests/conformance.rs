#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::single_range_in_vec_init
)]

use std::collections::{BTreeMap, BTreeSet};

use text_policy::{
    Budget, Class, Classes, Completeness, Counts, DecompositionTag, Error, Finding, Kind, Profile,
    ProfileResult, Refusal, RepairConflictCause, Resource, Rule, SourceText, UNICODE_VERSION, Unit,
    Utf8, Verdict, escape, inspect, measure,
};
use unicode_normalization::UnicodeNormalization;

const FULL: Budget = Budget {
    input_bytes: 10_000_000,
    work: 100_000_000,
    findings: 100_000,
    output_bytes: 10_000_000,
};

macro_rules! data {
    ($name:literal) => {
        include_str!(concat!("../../bounded-unicode/tools/ucd-18.0.0/", $name))
    };
}

fn rows(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(|line| line.split('#').next().unwrap().trim())
        .filter(|line| !line.is_empty())
}

fn scalar(hex: &str) -> char {
    char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap()
}

fn spelling(hex: &str) -> String {
    hex.split_ascii_whitespace().map(scalar).collect()
}

fn tag(text: &str) -> String {
    text.bytes()
        .map(|b| char::from_u32(0xE0000 + u32::from(b)).unwrap())
        .collect()
}

fn checked(input: &[u8], rule: Rule, budget: Budget) -> ProfileResult<'_> {
    Profile::builder()
        .reject(rule)
        .build()
        .unwrap()
        .apply(input, budget)
        .unwrap()
}

fn refusals(text: &str, rule: Rule) -> impl Iterator<Item = Finding> {
    let result = checked(text.as_bytes(), rule, FULL);
    assert!(matches!(result.verdict, Verdict::Pass | Verdict::Refuse(_)));
    result
        .scan
        .findings
        .into_iter()
        .filter(|finding| finding.rule.is_some())
}

fn edited(input: &str, edit: Rule, budget: Budget) -> ProfileResult<'_> {
    Profile::builder()
        .repair(edit)
        .build()
        .unwrap()
        .apply(input, budget)
        .unwrap()
}

fn hidden(text: &str) -> Verdict {
    checked(text.as_bytes(), Rule::TagPayloads, FULL).verdict
}

fn emoji(text: &str) -> Vec<std::ops::Range<usize>> {
    checked(text.as_bytes(), Rule::Emoji, FULL)
        .scan
        .findings
        .into_iter()
        .filter(|f| f.rule.is_some())
        .map(|f| f.source)
        .collect()
}

#[test]
fn writing_systems_and_layout_survive_inspection_and_hidden_content() {
    for s in [
        "",
        "سه\u{200C}شنبه",
        "\u{202B}%A %d %B %Y\u{202C}",
        "ഞായര്\u{200D}",
        "ថ្ងៃ\u{200B}អាទិត្យ",
        "ภาษา\u{200B}ไทย",
        "नमस्ते",
        "שלום",
        "سلام",
        "සිංහල",
        "Հայերեն",
        "አማርኛ",
        "漢字かな한글",
        "f\u{200C}i",
        " \u{200D}ب \u{200F} \u{200F} \u{061C} ",
        "\u{FEFF} a\u{FEFF}b\t\r\n\x0C \u{00AD}\u{034F}\u{2060}\u{2062}",
        "\u{2066}\u{2069} \u{2066}\u{2067}a\u{2069}b\n\u{2069} \u{202E}",
        "\u{115F}\u{1160}\u{13430}\u{1343C}",
        "\u{FFFD}",
        &format!("é{}", "\u{301}\u{308}".repeat(8192)),
    ] {
        let report = inspect(s.as_bytes(), FULL).unwrap();
        assert_eq!(report.input, s.as_bytes());
        assert_eq!(report.scan.utf8, Utf8::Valid, "{s:?}");
        assert_eq!(hidden(s), Verdict::Pass, "{s:?}");
    }
    let report = inspect("é\u{202E}x".as_bytes(), FULL).unwrap();
    let finding = report
        .scan
        .findings
        .iter()
        .find(|f| f.source == (2..5))
        .unwrap();
    let Kind::Scalar { classes, .. } = finding.kind else {
        panic!("expected scalar")
    };
    assert_eq!(finding.kind.name(), "RIGHT-TO-LEFT OVERRIDE");
    for class in [Class::Format, Class::BidiControl, Class::DefaultIgnorable] {
        assert!(classes.contains(class));
    }
}

#[test]
fn every_unicode_scalar_has_the_independently_parsed_classes() {
    const UNASSIGNED: u16 = 1 << 3;
    let classes = [
        Class::Control,
        Class::Format,
        Class::PrivateUse,
        Class::Unassigned,
        Class::Noncharacter,
        Class::WhiteSpace,
        Class::BidiControl,
        Class::JoinControl,
        Class::VariationSelector,
        Class::DefaultIgnorable,
        Class::TagPayload,
        Class::LanguageTag,
        Class::CancelTag,
    ];
    let mut expected = vec![UNASSIGNED; 0x110000];
    let mut alphanumeric = vec![false; 0x110000];
    let mut decompositions = Vec::new();
    let mut canonical_components = BTreeSet::new();
    let mut first = None;
    for row in rows(data!("UnicodeData.txt")) {
        let fields: Vec<_> = row.split(';').collect();
        let cp = usize::from_str_radix(fields[0], 16).unwrap();
        if fields[1].ends_with(", First>") {
            first = Some(cp);
            continue;
        }
        let bit = classes
            .iter()
            .position(|class| class.name() == fields[2])
            .map_or(0, |i| 1 << i);
        let range = first.take().unwrap_or(cp)..=cp;
        expected[range.clone()].fill(bit);
        alphanumeric[range].fill(fields[2].starts_with('L') || fields[2] == "Nd");
        if fields[5].starts_with('<') {
            decompositions.push((cp, fields[3], fields[5]));
        } else {
            canonical_components.extend(spelling(fields[5]).chars().map(|c| c as usize));
        }
    }
    for source in [data!("PropList.txt"), data!("DerivedCoreProperties.txt")] {
        for row in rows(source) {
            let (field, property) = row.split_once(';').unwrap();
            let Some(bit) = classes.iter().position(|c| c.name() == property.trim()) else {
                continue;
            };
            let field = field.trim();
            let (from, to) = field.split_once("..").unwrap_or((field, field));
            let (from, to) = (
                usize::from_str_radix(from, 16).unwrap(),
                usize::from_str_radix(to, 16).unwrap(),
            );
            for value in &mut expected[from..=to] {
                if classes[bit] == Class::Noncharacter {
                    *value &= !UNASSIGNED;
                }
                *value |= 1 << bit;
            }
        }
    }
    for slot in &mut expected[0xE0020..=0xE007E] {
        *slot |= 1 << 10;
    }
    expected[0xE0001] |= 1 << 11;
    expected[0xE007F] |= 1 << 12;

    let mut styles = BTreeMap::new();
    for (cp, combining_class, mapping) in decompositions {
        let (tag, hex) = mapping.split_once(' ').unwrap();
        let style = match tag {
            "<font>" => DecompositionTag::Font,
            "<super>" => DecompositionTag::Super,
            "<sub>" => DecompositionTag::Sub,
            "<circle>" => DecompositionTag::Circle,
            "<square>" => DecompositionTag::Square,
            _ => continue,
        };
        if !matches!(cp, 0xAA | 0xBA | 0x2122 | 0x2139)
            && spelling(hex).chars().any(|c| alphanumeric[c as usize])
        {
            // NFC must preserve styled scalars and their source ranges for early checks.
            assert_eq!(combining_class, "0", "U+{cp:04X}");
            assert!(!canonical_components.contains(&cp), "U+{cp:04X}");
            styles.insert(cp, style);
        }
    }

    let mut tested = 0;
    for start in (0..0x110000).step_by(4096) {
        let text: String = (start..start + 4096).filter_map(char::from_u32).collect();
        let report = inspect(text.as_bytes(), FULL).unwrap();
        let mut findings = report
            .scan
            .findings
            .iter()
            .filter_map(|f| match f.kind {
                Kind::Scalar { scalar, classes } => Some((f.source.clone(), scalar, classes)),
                _ => None,
            })
            .peekable();
        for (start, c) in text.char_indices() {
            tested += 1;
            let wanted = expected[c as usize];
            if wanted == 0 {
                assert!(findings.peek().is_none_or(|&(_, cp, _)| cp != c), "{c:?}");
            } else {
                let (range, reported, actual) = findings.next().unwrap();
                assert_eq!((range, reported), (start..start + c.len_utf8(), c));
                for (i, &class) in classes.iter().enumerate() {
                    assert_eq!(
                        actual.contains(class),
                        wanted & (1 << i) != 0,
                        "{c:?} {class:?}"
                    );
                }
            }
        }
        assert!(findings.next().is_none());

        // Space separates adjacent code points so none can supply an exception.
        let isolated: String = text.chars().flat_map(|c| [c, ' ']).collect();
        for rule in [
            Rule::BidiControls,
            Rule::Invisibles,
            Rule::Controls,
            Rule::ControlsExceptTabLf,
            Rule::StyledAlphanumerics,
            Rule::PrivateUse,
            Rule::Unassigned,
        ] {
            let mut actual = refusals(&isolated, rule);
            for (at, c) in isolated.char_indices().step_by(2) {
                let mask = expected[c as usize];
                let has = |class| {
                    let i = classes.iter().position(|&value| value == class).unwrap();
                    mask & (1 << i) != 0
                };
                let refuses = match rule {
                    Rule::BidiControls => has(Class::BidiControl),
                    Rule::Invisibles => has(Class::Format) || has(Class::DefaultIgnorable),
                    Rule::Controls => has(Class::Control),
                    Rule::ControlsExceptTabLf => has(Class::Control) && !matches!(c, '\t' | '\n'),
                    Rule::PrivateUse => has(Class::PrivateUse),
                    Rule::Unassigned => has(Class::Unassigned) || has(Class::Noncharacter),
                    Rule::StyledAlphanumerics => styles.contains_key(&(c as usize)),
                    _ => panic!("unexpected rule {}", rule.id()),
                };
                if refuses {
                    let kind = if rule == Rule::StyledAlphanumerics {
                        Kind::StyledCompatibility {
                            scalar: c,
                            tag: styles[&(c as usize)],
                        }
                    } else if rule == Rule::Invisibles && has(Class::TagPayload) {
                        Kind::TagPayload
                    } else {
                        Kind::Scalar {
                            scalar: c,
                            classes: Classes::of(c),
                        }
                    };
                    assert_eq!(
                        actual.next(),
                        Some(Finding {
                            text: SourceText::Input,
                            source: at..at + c.len_utf8(),
                            kind,
                            rule: Some(rule)
                        }),
                        "{} {c:?}",
                        rule.id(),
                    );
                }
            }
            assert!(actual.next().is_none(), "{} {start:X}", rule.id());
        }
    }
    assert_eq!(tested, 1_112_064);
}

#[test]
fn contextj_scalar_predicates_match_unicode_data() {
    let mut joining = vec!["U"; 0x110000];
    for row in rows(data!("DerivedJoiningType.txt")) {
        let (range, value) = row.split_once(';').unwrap();
        let range = range.trim();
        let (low, high) = range.split_once("..").unwrap_or((range, range));
        let hex = |field| usize::from_str_radix(field, 16).unwrap();
        joining[hex(low)..=hex(high)].fill(value.trim());
    }
    let viramas: BTreeSet<_> = rows(data!("UnicodeData.txt"))
        .filter_map(|row| {
            let fields: Vec<_> = row.split(';').collect();
            (fields[3] == "9").then(|| scalar(fields[0]))
        })
        .collect();

    for start in (0..0x110000).step_by(1024) {
        let mut text = String::new();
        let mut positions = Vec::new();
        for c in (start..start + 1024).filter_map(char::from_u32) {
            let ty = joining[c as usize];
            let virama = viramas.contains(&c);
            let left = matches!(ty, "L" | "D");
            let right = matches!(ty, "R" | "D");
            // Probe each side alone and with a joining letter beyond the scalar.
            for (prefix, middle, suffix, allowed) in [
                (None, '\u{200D}', None, virama),
                (None, '\u{200C}', Some('ب'), virama || left),
                (
                    Some('ب'),
                    '\u{200C}',
                    Some('ب'),
                    virama || left || ty == "T",
                ),
            ] {
                text.extend(prefix);
                text.push(c);
                positions.push((text.len(), c, allowed));
                text.push(middle);
                text.extend(suffix);
                text.push(' ');
            }
            for (suffix, allowed) in [(None, right), (Some('ب'), right || ty == "T")] {
                text.push('ب');
                positions.push((text.len(), c, allowed));
                text.push('\u{200C}');
                text.push(c);
                text.extend(suffix);
                text.push(' ');
            }
        }
        let refused: BTreeSet<_> = refusals(&text, Rule::Invisibles)
            .map(|finding| finding.source.start)
            .collect();
        for (at, c, allowed) in positions {
            assert_eq!(
                !refused.contains(&at),
                allowed,
                "{c:?} in {:?}",
                &text[at..at + 3]
            );
        }
    }
}

fn flag_ids() -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    for doc in [data!("subdivision.xml"), data!("region.xml")] {
        for status in ["regular", "deprecated", "macroregion"] {
            let Some((_, block)) = doc.split_once(&format!("idStatus='{status}'>")) else {
                continue;
            };
            let (block, _) = block.split_once("</id>").unwrap();
            let (_, codes) = block.split_once("-->").unwrap();
            for code in codes.split_ascii_whitespace() {
                let mut insert = |id: String| {
                    if id.chars().any(|c| c.is_ascii_lowercase())
                        || id.bytes().all(|b| b.is_ascii_digit())
                    {
                        result.insert(id);
                    }
                };
                if let Some((start, end)) = code.split_once('~') {
                    let (rest, first) = start.split_at(start.len() - 1);
                    for b in first.as_bytes()[0]..=end.as_bytes()[0] {
                        insert(format!("{rest}{}", char::from(b)));
                    }
                } else {
                    insert(code.to_owned());
                }
            }
        }
    }
    result
}

#[test]
fn complete_flag_and_legacy_tag_contexts() {
    let codes = flag_ids();
    assert_eq!(codes.len(), 5684);
    for id in codes {
        let flag = format!("🏴{}\u{E007F}", tag(&id));
        assert_eq!(hidden(&flag), Verdict::Pass, "{id}");
        assert_eq!(emoji(&flag), [0..flag.len()], "{id}");
        assert!(refusals(&flag, Rule::Invisibles).next().is_none(), "{id}");
        let extended = format!("{flag}\u{0301}");
        let payload = refusals(&extended, Rule::Invisibles).next().unwrap();
        assert_eq!(
            (payload.source, payload.kind),
            (4..flag.len() - 4, Kind::TagPayload),
            "{id}"
        );
    }
    for s in [
        format!("\u{E0001}{}日本語", tag("ja-JP")),
        "\u{E0001}\u{E006A}\u{E0061}".into(),
        format!("\u{E0001}{}x", tag("a-12-bCd")),
        "\u{E007F}".into(),
        "\u{E0001}".into(),
        "\u{E002}".into(),
        "\u{E0002}".into(),
    ] {
        assert_eq!(hidden(&s), Verdict::Pass);
    }
    for (before, payload, after) in [
        ("ok", "secret", ""),
        ("🏴", "gbeng", ""),
        ("X", "gbeng", "\u{E007F}"),
        ("🏴", "gbeng", "\u{E007E}"),
        ("🏴", "gbzzz", "\u{E007F}"),
        ("🏴", "USCA", "\u{E007F}"),
        ("\u{E0001}", "ja--JP", ""),
        ("\u{E0001}", "123", ""),
        ("\u{E0001}", "abcdefghi", ""),
        ("\u{E0001}", "ja-abcdefghi", ""),
        (&format!("🏴{}\u{E007F}", tag("gbeng")), "x", ""),
    ] {
        let encoded = tag(payload);
        let input = format!("{before}{encoded}{after}");
        let decision = checked(input.as_bytes(), Rule::TagPayloads, FULL);
        let extra = usize::from(after == "\u{E007E}") * after.len();
        let finding = Finding {
            text: SourceText::Input,
            source: before.len()..before.len() + encoded.len() + extra,
            kind: Kind::TagPayload,
            rule: Some(Rule::TagPayloads),
        };
        assert_eq!(
            decision.verdict,
            Verdict::Refuse(Refusal::Rule {
                rule: Rule::TagPayloads,
                text: finding.text,
                kind: finding.kind,
            }),
            "{input:?}"
        );
        let causes: Vec<_> = decision
            .scan
            .findings
            .iter()
            .filter(|f| f.rule.is_some())
            .collect();
        assert_eq!(causes, [&finding]);
        assert_eq!(decision.refusal_source, Some(finding.source));
    }
}

#[test]
fn every_registered_variation_pair_and_unlisted_selectors_pass_hidden_content() {
    for corpus in [
        data!("StandardizedVariants.txt"),
        data!("emoji-variation-sequences.txt"),
        data!("IVD_Sequences.txt"),
    ] {
        for row in rows(corpus) {
            let input = spelling(row.split_once(';').unwrap().0);
            assert_eq!(hidden(&input), Verdict::Pass, "{row}");
        }
    }
    for input in [
        "A\u{FE0F}\u{FE0E}",
        "\u{1820}\u{180B}",
        "\u{3402}\u{E0100}",
        "A\u{180F}",
    ] {
        assert_eq!(hidden(input), Verdict::Pass);
    }
}

#[test]
fn emoji_18_rows_and_presentation_pairs() {
    let mut total = 0;
    let mut plain_singletons = 0;
    for row in rows(data!("emoji-test.txt")) {
        let (hex, status) = row.split_once(';').unwrap();
        let s = spelling(hex);
        assert_eq!(hidden(&s), Verdict::Pass, "{row}");
        assert!(refusals(&s, Rule::Invisibles).next().is_none(), "{row}");
        let joiners_and_selectors: Vec<_> = s
            .char_indices()
            .filter(|&(_, c)| matches!(c, '\u{200D}' | '\u{FE0E}' | '\u{FE0F}'))
            .map(|(at, c)| at..at + c.len_utf8())
            .collect();
        if !joiners_and_selectors.is_empty() {
            let extended = format!("{s}\u{0301}");
            let refused: Vec<_> = refusals(&extended, Rule::Invisibles)
                .map(|finding| finding.source)
                .collect();
            assert_eq!(refused, joiners_and_selectors, "{row}");
        }
        let matches = emoji(&s);
        if status.trim() == "unqualified" && s.chars().count() == 1 {
            assert_eq!(matches, [], "{row}");
            plain_singletons += 1;
        } else {
            assert_eq!(matches, [0..s.len()], "{row}");
        }
        total += 1;
    }
    assert_eq!((total, plain_singletons), (5244, 207));
    for row in rows(data!("emoji-variation-sequences.txt")) {
        let (hex, style) = row.split_once(';').unwrap();
        let s = spelling(hex);
        assert!(refusals(&s, Rule::Invisibles).next().is_none(), "{row}");
        let extended = format!("{s}\u{0301}");
        let refused: Vec<_> = refusals(&extended, Rule::Invisibles)
            .map(|finding| finding.source)
            .collect();
        assert_eq!(refused, [s.len() - 3..s.len()], "{row}");
        if style.trim_start().starts_with("text style") {
            assert_eq!(emoji(&s), [], "{row}");
        } else {
            assert_eq!(emoji(&s), [0..s.len()], "{row}");
        }
    }
    for plain in ["0", "0123456789#*©", "🇫"] {
        assert_eq!(emoji(plain), []);
    }
    for whole in ["#\u{20E3}", "#\u{FE0F}\u{20E3}", "👩\u{200D}🐈"] {
        assert_eq!(emoji(whole), [0..whole.len()]);
    }
    assert_eq!(emoji("🇫🇮🇸"), [0..8]);
    assert_eq!(emoji("👩\u{200D}⚕\u{FE0E}"), [0..4]);
}

#[test]
fn emoji_removal_preserves_other_bytes_and_reports_conflicts() {
    let input = "\u{FEFF} é\r\n👩\u{200D}🔬A\u{301} سلام\t";
    let removal = edited(input, Rule::Emoji, FULL).output.unwrap();
    assert_eq!(removal, "\u{FEFF} é\r\nA\u{301} سلام\t");
    assert!(emoji(&removal).is_empty());
    assert_eq!(edited(&removal, Rule::Emoji, FULL).output.unwrap(), removal);
    for (input, cause, sources) in [
        (
            "👩\u{200D}⚕\u{FE0E}",
            RepairConflictCause::SplitsGrapheme,
            vec![0..13],
        ),
        ("😀\u{301}", RepairConflictCause::SplitsGrapheme, vec![0..6]),
        (
            "🇫😀🇮",
            RepairConflictCause::ChangesGraphemeSegmentation,
            vec![0..4, 8..12],
        ),
        (
            "🇦😀🇦",
            RepairConflictCause::ChangesGraphemeSegmentation,
            vec![0..4, 8..12],
        ),
        (
            "\r😀\n",
            RepairConflictCause::ChangesGraphemeSegmentation,
            vec![0..1, 5..6],
        ),
        (
            "\u{1100}😀\u{1161}",
            RepairConflictCause::ChangesGraphemeSegmentation,
            vec![0..3, 7..10],
        ),
    ] {
        let result = edited(input, Rule::Emoji, FULL);
        assert_eq!(
            result.verdict,
            Verdict::Refuse(Refusal::RepairConflict {
                rule: Rule::Emoji,
                cause,
                text: SourceText::Input,
            }),
            "{input:?}"
        );
        assert_eq!(result.repair_conflict_sources, sources);
    }
}

#[test]
fn nfc_lines_and_count_units() {
    let input = "\u{1100}\u{1161} e\u{301} \u{16D63}\u{16D68} \u{0344}";
    let normalized = edited(input, Rule::NonNfc, FULL).output.unwrap();
    assert_eq!(normalized, "가 é \u{16D6A} \u{0308}\u{0301}");
    assert_eq!(normalized, input.nfc().collect::<String>());
    assert_eq!(
        edited(&normalized, Rule::NonNfc, FULL).output.unwrap(),
        normalized
    );
    let decision = checked(input.as_bytes(), Rule::NonNfc, FULL);
    let refused: Vec<_> = decision
        .scan
        .findings
        .iter()
        .filter(|f| f.rule.is_some())
        .map(|f| &input[f.source.clone()])
        .collect();
    assert_eq!(
        refused,
        [
            "\u{1100}\u{1161}",
            "e\u{301}",
            "\u{16D63}\u{16D68}",
            " \u{0344}"
        ]
    );
    assert_eq!(
        checked(normalized.as_bytes(), Rule::NonNfc, FULL).verdict,
        Verdict::Pass
    );
    assert_eq!(
        checked("\u{0301}".as_bytes(), Rule::NonNfc, FULL).verdict,
        Verdict::Pass
    );

    let input = "\r\n\ra\n\x0B\x0C\u{0085}\u{2028}\u{2029}";
    for (rule, expected) in [
        (Rule::Cr, vec![0..2, 2..3]),
        (
            Rule::LineBreaks,
            vec![0..2, 2..3, 4..5, 5..6, 6..7, 7..9, 9..12, 12..15],
        ),
    ] {
        let decision = checked(input.as_bytes(), rule, FULL);
        assert!(
            matches!(decision.verdict, Verdict::Refuse(Refusal::Rule { rule: matched, .. }) if matched == rule)
        );
        let breaks: Vec<_> = decision
            .scan
            .findings
            .into_iter()
            .filter(|f| f.rule.is_some())
            .map(|f| f.source)
            .collect();
        assert_eq!(breaks, expected);
    }
    let lf = edited(input, Rule::Cr, FULL).output.unwrap();
    assert_eq!(lf, "\n\na\n\x0B\x0C\u{0085}\u{2028}\u{2029}");
    assert_eq!(edited(&lf, Rule::Cr, FULL).output.unwrap(), lf);
    assert_eq!(
        checked(lf.as_bytes(), Rule::Cr, FULL).verdict,
        Verdict::Pass
    );
    let text = "👩\u{200D}🔬";
    let counts = measure(text, FULL).unwrap();
    assert_eq!(
        (
            counts.bytes,
            counts.scalars,
            counts.utf16_units,
            counts.graphemes
        ),
        (11, 3, 5, 1)
    );
    assert_eq!(counts.unicode_version, UNICODE_VERSION);
    let report = inspect(text.as_bytes(), FULL).unwrap();
    assert_eq!(report.unicode_version, UNICODE_VERSION);
    assert_eq!(report.scan.counts, Some(counts));
    assert_eq!(
        inspect(b"\xff", FULL).unwrap().unicode_version,
        UNICODE_VERSION
    );
    assert_eq!(measure("", FULL).unwrap(), Counts::default());
}

#[test]
fn normalization_budgets_cover_alternating_classes_and_decomposition() {
    for (input, normalized) in [
        (
            "\u{0315}\u{0300}".repeat(1024),
            "\u{0300}".repeat(1024) + &"\u{0315}".repeat(1024),
        ),
        ("\u{0344}".repeat(1024), "\u{0308}\u{0301}".repeat(1024)),
    ] {
        let short = Budget {
            work: 3 * input.len(),
            ..FULL
        };
        assert_eq!(
            edited(&input, Rule::NonNfc, short).verdict,
            Verdict::Incomplete(Resource::Work)
        );
        let full = edited(&input, Rule::NonNfc, FULL);
        assert_eq!(full.verdict, Verdict::Pass);
        assert_eq!(full.output.as_deref(), Some(normalized.as_str()));
    }
}

#[test]
fn a_single_cluster_can_exhaust_a_byte_or_work_budget() {
    let input = "\u{1100}".repeat(4096);
    let counts = measure(&input, FULL).unwrap();
    assert_eq!(
        (counts.bytes, counts.scalars, counts.graphemes),
        (12288, 4096, 1)
    );
    let short = Budget {
        work: counts.scalars - 1,
        ..FULL
    };
    assert!(matches!(
        measure(&input, short),
        Err(Error::Exhausted(Resource::Work))
    ));

    let limit = Profile::builder().limit(Unit::Graphemes, 1);
    let graphemes = limit.clone().build().unwrap();
    assert_eq!(
        graphemes.apply(input.as_str(), FULL).unwrap().verdict,
        Verdict::Pass
    );
    let bytes = limit.limit(Unit::Bytes, input.len() - 1).build().unwrap();
    assert_eq!(
        bytes.apply(input.as_str(), FULL).unwrap().verdict,
        Verdict::Refuse(Refusal::Limits)
    );
}

#[test]
fn surrogate_encodings_are_invalid_utf8() {
    for bytes in [b"\xED\xA0\x80", b"\xED\xBF\xBF"] {
        let report = inspect(bytes, FULL).unwrap();
        assert_eq!(report.scan.utf8, Utf8::Invalid);
        assert_eq!(report.input, bytes);
        let check = checked(bytes, Rule::Controls, FULL);
        assert_eq!(check.verdict, Verdict::InvalidUtf8);
        assert!(check.output.is_none());
    }
}

fn unescape(ascii: &str) -> Vec<u8> {
    let mut rest = ascii.as_bytes();
    let mut bytes = Vec::new();
    while let Some((&first, tail)) = rest.split_first() {
        rest = tail;
        if first != b'\\' {
            bytes.push(first);
        } else if let Some(tail) = rest.strip_prefix(b"\\") {
            bytes.push(b'\\');
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix(b"x") {
            let (hex, tail) = tail.split_at(2);
            bytes.push(u8::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).unwrap());
            rest = tail;
        } else {
            let tail = rest.strip_prefix(b"u{").unwrap();
            let end = tail.iter().position(|&b| b == b'}').unwrap();
            let c = scalar(std::str::from_utf8(&tail[..end]).unwrap());
            bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            rest = &tail[end + 1..];
        }
    }
    bytes
}

#[test]
fn lossless_recovery_and_budgets_at_every_input_boundary() {
    let mut random = 0xA123_B456_u32;
    for size in 0..256 {
        let bytes: Vec<_> = (0..size)
            .map(|_| {
                random ^= random << 13;
                random ^= random >> 17;
                random ^= random << 5;
                random.to_le_bytes()[0]
            })
            .collect();
        let report = inspect(&bytes, FULL).unwrap();
        assert_eq!(report.input, bytes);
        assert_eq!(
            report.scan.utf8 == Utf8::Valid,
            std::str::from_utf8(&bytes).is_ok()
        );
        let ascii = escape(report.input).to_string();
        assert!(ascii.bytes().all(|b| (0x20..=0x7E).contains(&b)));
        assert_eq!(unescape(&ascii), bytes);
    }
    let fixtures = [
        "é\u{202E}x".to_owned(),
        "👩\u{200D}⚕\u{FE0E}".into(),
        "🇫😀🇮".into(),
        "a\r\nb".into(),
        format!("🏴{}\u{E007F}", tag("usca")),
        format!("\u{E0001}{}日本", tag("ja-JP")),
        format!("word{}", tag("secret")),
        "\u{16D63}\u{16D68}".into(),
    ];
    for text in fixtures {
        for cut in 0..text.len() {
            let budget = Budget {
                input_bytes: cut,
                ..FULL
            };
            let report = inspect(text.as_bytes(), budget).unwrap();
            assert_eq!(report.input, text.as_bytes());
            assert_eq!(
                report.scan.completeness,
                Completeness::Incomplete(Resource::InputBytes)
            );
            assert_eq!(report.scan.utf8, Utf8::Undecided);
            assert!(report.scan.counts.is_none());
            assert!(text.is_char_boundary(report.scan.scanned.end));
            for rule in [
                Rule::TagPayloads,
                Rule::Emoji,
                Rule::NonNfc,
                Rule::Cr,
                Rule::LineBreaks,
            ] {
                assert_eq!(
                    checked(text.as_bytes(), rule, budget).verdict,
                    Verdict::Incomplete(Resource::InputBytes)
                );
            }
            if !text.is_char_boundary(cut) {
                let eof = inspect(&text.as_bytes()[..cut], FULL).unwrap();
                assert_eq!(eof.scan.utf8, Utf8::Invalid);
            }
        }
    }
    let overlong = b"\xC0\xAF";
    let report = inspect(overlong, FULL).unwrap();
    assert_eq!(report.input, overlong);
    assert_eq!(report.scan.utf8, Utf8::Invalid);
    assert_eq!(
        checked(overlong, Rule::Controls, FULL).verdict,
        Verdict::InvalidUtf8
    );

    let raw = b"e\xF0\x9F\x92\xe2\x80\xae\xFF";
    let report = inspect(raw, FULL).unwrap();
    assert_eq!(unescape(&escape(report.input).to_string()), raw);
    assert!(
        report
            .scan
            .findings
            .iter()
            .any(|f| f.source == (4..7) && f.kind.name() == "RIGHT-TO-LEFT OVERRIDE")
    );
    let separated = format!("🇫{}🇮", char::REPLACEMENT_CHARACTER);
    let mut split = "🇫".as_bytes().to_vec();
    split.push(0xFF);
    split.extend_from_slice("🇮".as_bytes());
    assert!(emoji(&separated).is_empty());
    assert!(
        !checked(&split, Rule::Emoji, FULL)
            .scan
            .findings
            .iter()
            .any(|f| f.kind == Kind::Emoji)
    );

    let encoded = tag("secret");
    let zero = Budget {
        findings: 0,
        ..FULL
    };
    let observed = checked(encoded.as_bytes(), Rule::TagPayloads, FULL);
    let dropped = checked(encoded.as_bytes(), Rule::TagPayloads, zero);
    assert_eq!(dropped.verdict, observed.verdict);
    assert_eq!(dropped.scan.omitted_findings, observed.scan.findings.len());
    assert!(dropped.scan.findings.is_empty());

    let short = Budget { work: 2, ..FULL };
    let cut = inspect(raw, short).unwrap();
    assert_eq!(cut.scan.utf8, Utf8::Undecided);
    assert_eq!(cut.scan.scanned, 0..1);
    let early = inspect(raw, Budget { work: 5, ..FULL }).unwrap();
    assert_eq!(early.scan.utf8, Utf8::Invalid);
    assert_eq!(
        early.scan.completeness,
        Completeness::Incomplete(Resource::Work)
    );
    assert!(matches!(
        edited(
            "é",
            Rule::NonNfc,
            Budget {
                output_bytes: 0,
                ..FULL
            }
        )
        .verdict,
        Verdict::Incomplete(Resource::OutputBytes)
    ));
    assert!(matches!(
        edited(
            "\u{0344}",
            Rule::NonNfc,
            Budget {
                output_bytes: 3,
                ..FULL
            }
        )
        .verdict,
        Verdict::Incomplete(Resource::OutputBytes)
    ));
    assert!(matches!(
        edited("😀text", Rule::Emoji, short).verdict,
        Verdict::Incomplete(Resource::Work)
    ));
}

#[test]
fn arbitrary_text_without_tag_payload_passes_hidden_content() {
    let mut random = 0xBAFE_9876_u32;
    for size in 0..256 {
        let text: String = (0..size)
            .filter_map(|_| {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                char::from_u32(random % 0x110000)
                    .filter(|c| !('\u{E0020}'..='\u{E007E}').contains(c))
            })
            .collect();
        assert_eq!(hidden(&text), Verdict::Pass);
        assert_eq!(
            inspect(text.as_bytes(), FULL).unwrap().input,
            text.as_bytes()
        );
    }
}
