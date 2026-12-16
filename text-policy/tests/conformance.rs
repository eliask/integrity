#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::single_range_in_vec_init
)]

use std::collections::{BTreeMap, BTreeSet};

use bounded_unicode::MajorCategory;
use text_policy::Edition;
use text_policy::{
    Action, Attribution, BuildError, Class, DecidingTarget, DecompositionTag, EncodingErrorKind,
    Evaluation, FindingKind, Input, LimitBounds, MeasureOutcome, OperationError, Options, Outcome,
    PolicyBuilder, PolicyMatcher, PresetId, RefusalClass, RefusalReason, Repertoire, ReportOptions,
    Resource, RuleId, SectionState, Unit, escape, inspect_input, measure_input,
};
use unicode_normalization::UnicodeNormalization;

const FULL: Options = Options::for_max_input(10_000_000);

const ALL_FINDINGS: ReportOptions = ReportOptions::new().findings(100_000);
const ALL_OBSERVATIONS: ReportOptions = ReportOptions::new().observations(100_000);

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

fn exact_range(attr: &Attribution) -> std::ops::Range<usize> {
    match attr {
        Attribution::Exact(span) => span.as_usize_range().unwrap(),
        other => panic!("expected Attribution::Exact, got {other:?}"),
    }
}

fn checked(input: &[u8], rule: RuleId, options: Options) -> Result<Evaluation<'_>, OperationError> {
    PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(rule, Action::Reject)
        .build()
        .unwrap()
        .evaluate_with_options(Input::utf8_bytes(input), options, &ALL_FINDINGS)
}

fn refusals(text: &str, rule: RuleId) -> Vec<(std::ops::Range<usize>, FindingKind)> {
    let eval = checked(text.as_bytes(), rule, FULL).unwrap();
    assert!(matches!(
        eval.outcome(),
        Outcome::Pass(_) | Outcome::Refuse(_)
    ));
    eval.report()
        .findings()
        .iter()
        .map(|finding| {
            assert_eq!(finding.matcher(), PolicyMatcher::Rule(rule));
            (exact_range(finding.attribution()), finding.kind())
        })
        .collect()
}

fn edited(input: &str, edit: RuleId, options: Options) -> Result<Evaluation<'_>, OperationError> {
    PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(edit, Action::Repair)
        .build()
        .unwrap()
        .evaluate_with_options(Input::str(input), options, &ALL_FINDINGS)
}

fn hidden_passes(text: &str) -> bool {
    matches!(
        checked(text.as_bytes(), RuleId::TAG_PAYLOADS_V1, FULL)
            .unwrap()
            .outcome(),
        Outcome::Pass(_)
    )
}

fn emoji(text: &str) -> Vec<std::ops::Range<usize>> {
    checked(text.as_bytes(), RuleId::EMOJI_V1, FULL)
        .unwrap()
        .report()
        .findings()
        .iter()
        .map(|f| exact_range(f.attribution()))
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
        assert!(
            matches!(
                inspect_input(
                    Edition::U18_0_2026,
                    Input::utf8_bytes(s.as_bytes()),
                    FULL,
                    &ALL_OBSERVATIONS
                ),
                Ok(MeasureOutcome::Complete(_))
            ),
            "{s:?}"
        );
        assert!(hidden_passes(s), "{s:?}");
    }
    let Ok(MeasureOutcome::Complete(report)) = inspect_input(
        Edition::U18_0_2026,
        Input::str("é\u{202E}x"),
        FULL,
        &ALL_OBSERVATIONS,
    ) else {
        panic!("expected complete measurement");
    };
    let obs = report
        .observations()
        .iter()
        .find(|o| exact_range(o.attribution()) == (2..5))
        .unwrap();
    let FindingKind::Scalar { classes, .. } = obs.kind() else {
        panic!("expected scalar")
    };
    assert_eq!(
        obs.kind().label(Edition::U18_0_2026),
        "RIGHT-TO-LEFT OVERRIDE"
    );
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
        let Ok(MeasureOutcome::Complete(report)) = inspect_input(
            Edition::U18_0_2026,
            Input::str(&text),
            FULL,
            &ALL_OBSERVATIONS,
        ) else {
            panic!("expected complete measurement");
        };
        let mut observations = report
            .observations()
            .iter()
            .filter_map(|o| match o.kind() {
                FindingKind::Scalar { scalar, classes } => {
                    Some((exact_range(o.attribution()), scalar, classes))
                }
                _ => None,
            })
            .peekable();
        for (start, c) in text.char_indices() {
            tested += 1;
            let wanted = expected[c as usize];
            if wanted == 0 {
                assert!(
                    observations.peek().is_none_or(|&(_, cp, _)| cp != c),
                    "{c:?}"
                );
            } else {
                let (range, reported, actual) = observations.next().unwrap();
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
        assert!(observations.next().is_none());

        // Space separates adjacent code points so none can supply an exception.
        let isolated: String = text.chars().flat_map(|c| [c, ' ']).collect();
        for rule in [
            RuleId::BIDI_CONTROLS_V1,
            RuleId::INVISIBLES_V1,
            RuleId::CONTROLS_V1,
            RuleId::CONTROLS_EXCEPT_TAB_LF_V1,
            RuleId::STYLED_ALPHANUMERICS_V1,
            RuleId::PRIVATE_USE_V1,
            RuleId::UNASSIGNED_V1,
        ] {
            let mut actual = refusals(&isolated, rule).into_iter();
            for (at, c) in isolated.char_indices().step_by(2) {
                let mask = expected[c as usize];
                let has = |class| {
                    let i = classes.iter().position(|&value| value == class).unwrap();
                    mask & (1 << i) != 0
                };
                let refuses = match rule {
                    RuleId::BIDI_CONTROLS_V1 => has(Class::BidiControl),
                    RuleId::INVISIBLES_V1 => has(Class::Format) || has(Class::DefaultIgnorable),
                    RuleId::CONTROLS_V1 => has(Class::Control),
                    RuleId::CONTROLS_EXCEPT_TAB_LF_V1 => {
                        has(Class::Control) && !matches!(c, '\t' | '\n')
                    }
                    RuleId::PRIVATE_USE_V1 => has(Class::PrivateUse),
                    RuleId::UNASSIGNED_V1 => has(Class::Unassigned) || has(Class::Noncharacter),
                    RuleId::STYLED_ALPHANUMERICS_V1 => styles.contains_key(&(c as usize)),
                    _ => panic!("unexpected rule {rule}"),
                };
                if refuses {
                    let kind = if rule == RuleId::STYLED_ALPHANUMERICS_V1 {
                        FindingKind::StyledCompatibility {
                            scalar: c,
                            tag: styles[&(c as usize)],
                        }
                    } else if rule == RuleId::INVISIBLES_V1 && has(Class::TagPayload) {
                        FindingKind::TagPayload
                    } else {
                        FindingKind::Scalar {
                            scalar: c,
                            classes: Edition::U18_0_2026.classes(c),
                        }
                    };
                    assert_eq!(
                        actual.next(),
                        Some((at..at + c.len_utf8(), kind)),
                        "{rule} {c:?}"
                    );
                }
            }
            assert!(actual.next().is_none(), "{rule} {start:X}");
        }
    }
    assert_eq!(tested, 1_112_064);
}

/// Fills `values` over each `range; value` row of a UCD file.
fn fill_rows<'a>(values: &mut [&'a str], source: &'a str) {
    for row in rows(source) {
        let (range, value) = row.split_once(';').unwrap();
        let range = range.trim();
        let (low, high) = range.split_once("..").unwrap_or((range, range));
        let hex = |field| usize::from_str_radix(field, 16).unwrap();
        values[hex(low)..=hex(high)].fill(value.trim());
    }
}

#[test]
fn joiner_contexts_match_unicode_data() {
    let mut joining = vec!["U"; 0x110000];
    fill_rows(&mut joining, data!("DerivedJoiningType.txt"));
    let mut category = vec!["Cn"; 0x110000];
    let mut viramas = BTreeSet::new();
    let mut first = None;
    for row in rows(data!("UnicodeData.txt")) {
        let fields: Vec<_> = row.split(';').collect();
        let cp = usize::from_str_radix(fields[0], 16).unwrap();
        if fields[1].ends_with(", First>") {
            first = Some(cp);
            continue;
        }
        category[first.take().unwrap_or(cp)..=cp].fill(fields[2]);
        if fields[3] == "9" {
            viramas.insert(scalar(fields[0]));
        }
    }
    let short: BTreeMap<_, _> = rows(data!("PropertyValueAliases.txt"))
        .map(|row| row.split(';').map(str::trim).collect::<Vec<_>>())
        .filter(|fields| fields[0] == "sc")
        .map(|fields| (fields[2], fields[1]))
        .collect();
    let mut script = vec!["Zzzz"; 0x110000];
    fill_rows(&mut script, data!("Scripts.txt"));
    let script: Vec<_> = script
        .into_iter()
        .map(|name| short.get(name).copied().unwrap_or(name))
        .collect();
    let mut extensions = vec![""; 0x110000];
    fill_rows(&mut extensions, data!("ScriptExtensions.txt"));
    let mut white_space = vec![false; 0x110000];
    for row in rows(data!("PropList.txt")) {
        let (range, property) = row.split_once(';').unwrap();
        if property.trim() == "White_Space" {
            let range = range.trim();
            let (low, high) = range.split_once("..").unwrap_or((range, range));
            let hex = |field| usize::from_str_radix(field, 16).unwrap();
            white_space[hex(low)..=hex(high)].fill(true);
        }
    }

    // Cursive scripts: a letter of the script has Joining_Type Dual, Left or Right.
    let cursive: BTreeSet<_> = (0..0x110000)
        .filter(|&cp| category[cp].starts_with('L') && matches!(joining[cp], "D" | "L" | "R"))
        .map(|cp| script[cp])
        .collect();
    let scripts = |c: char| -> BTreeSet<&str> {
        match extensions[c as usize] {
            "" => BTreeSet::from([script[c as usize]]),
            codes => codes.split_whitespace().collect(),
        }
    };
    let letter = |c: char| category[c as usize].starts_with('L');
    let mark = |c: char| category[c as usize].starts_with('M');
    // Characters the debris test looks past, and those that open the text beside them.
    let passed = |c: char| {
        mark(c)
            || matches!(
                c,
                '\u{200B}' | '\u{200C}' | '\u{00AD}' | '\u{2060}' | '\u{FEFF}'
            )
    };
    let opens = |c: char| white_space[c as usize] || category[c as usize].starts_with('P');
    let cursive_pair = |a: char, b: char| {
        letter(a)
            && letter(b)
            && scripts(a)
                .intersection(&scripts(b))
                .any(|s| cursive.contains(s))
    };
    let beh = 'ب';

    for start in (0..0x110000).step_by(1024) {
        let mut text = String::new();
        // (offset of the joiner, scalar probed, passes invisibles@1, is paste-debris@1)
        let mut positions = Vec::new();
        for c in (start..start + 1024).filter_map(char::from_u32) {
            let virama = viramas.contains(&c);
            let alone = passed(c) || opens(c);
            let solid_open = opens(c) && !passed(c);
            // Each probe starts after a space or at the start of the text, and ends with a space.
            for (prefix, middle, suffix, debris, orthographic) in [
                (None, '\u{200D}', None, false, false),
                (None, '\u{200C}', Some(beh), alone, cursive_pair(c, beh)),
                (
                    Some(beh),
                    '\u{200C}',
                    Some(beh),
                    solid_open,
                    mark(c) || cursive_pair(c, beh),
                ),
                (None, '\u{200C}', Some(c), alone, cursive_pair(c, c)),
            ] {
                text.extend(prefix);
                text.push(c);
                positions.push((text.len(), c, !debris && (virama || orthographic), debris));
                text.push(middle);
                text.extend(suffix);
                text.push(' ');
            }
            for (suffix, debris, orthographic) in [
                (None, alone, !alone && cursive_pair(beh, c)),
                (Some(beh), solid_open, mark(c) || cursive_pair(beh, c)),
            ] {
                text.push(beh);
                positions.push((text.len(), c, !debris && orthographic, debris));
                text.push('\u{200C}');
                text.push(c);
                text.extend(suffix);
                text.push(' ');
            }
        }
        let refused: BTreeSet<_> = refusals(&text, RuleId::INVISIBLES_V1)
            .into_iter()
            .map(|(source, _)| source.start)
            .collect();
        let debris: BTreeSet<_> = refusals(&text, RuleId::PASTE_DEBRIS_V1)
            .into_iter()
            .map(|(source, _)| source.start)
            .collect();
        for (at, c, allowed, is_debris) in positions {
            let before = text[..at].char_indices().nth_back(1).map_or(0, |(i, _)| i);
            let after = text[at..]
                .char_indices()
                .nth(3)
                .map_or(text.len(), |(i, _)| at + i);
            let context = &text[before..after];
            assert_eq!(!refused.contains(&at), allowed, "{c:?} in {context:?}");
            assert_eq!(debris.contains(&at), is_debris, "{c:?} in {context:?}");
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
        assert!(hidden_passes(&flag), "{id}");
        assert_eq!(emoji(&flag), [0..flag.len()], "{id}");
        assert!(refusals(&flag, RuleId::INVISIBLES_V1).is_empty(), "{id}");
        let extended = format!("{flag}\u{0301}");
        let (payload_source, payload_kind) = refusals(&extended, RuleId::INVISIBLES_V1)
            .into_iter()
            .next()
            .unwrap();
        assert_eq!(
            (payload_source, payload_kind),
            (4..flag.len() - 4, FindingKind::TagPayload),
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
        assert!(hidden_passes(&s));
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
        let decision = checked(input.as_bytes(), RuleId::TAG_PAYLOADS_V1, FULL).unwrap();
        let extra = usize::from(after == "\u{E007E}") * after.len();
        let expected_range = before.len()..before.len() + encoded.len() + extra;
        let Outcome::Refuse(refused) = decision.outcome() else {
            panic!("expected refusal for {input:?}");
        };
        assert_eq!(
            refused.deciding_refusal().class(),
            RefusalClass::Rule,
            "{input:?}"
        );
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::TAG_PAYLOADS_V1),
            "{input:?}"
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::TAG_PAYLOADS_V1),
                kind: FindingKind::TagPayload,
            },
            "{input:?}"
        );
        assert_eq!(exact_range(refused.attribution()), expected_range);
        let causes: Vec<_> = decision
            .report()
            .findings()
            .iter()
            .map(|f| (f.matcher(), f.kind(), exact_range(f.attribution())))
            .collect();
        assert_eq!(
            causes,
            [(
                PolicyMatcher::Rule(RuleId::TAG_PAYLOADS_V1),
                FindingKind::TagPayload,
                expected_range
            )]
        );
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
            assert!(hidden_passes(&input), "{row}");
        }
    }
    for input in [
        "A\u{FE0F}\u{FE0E}",
        "\u{1820}\u{180B}",
        "\u{3402}\u{E0100}",
        "A\u{180F}",
    ] {
        assert!(hidden_passes(input));
    }
}

#[test]
fn registered_non_emoji_variation_sequences_pass_invisibles_and_detached_marks() {
    let mut sv_count = 0usize;
    let mut punct_count = 0usize;
    let prose_unrestricted = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();

    for row in rows(data!("StandardizedVariants.txt")) {
        let s = spelling(row.split_once(';').unwrap().0);
        assert!(
            refusals(&s, RuleId::INVISIBLES_V1).is_empty(),
            "invisibles refused SV row: {row}"
        );
        let first = s.chars().next().unwrap();
        if Edition::U18_0_2026.major_category(first) == MajorCategory::Punctuation {
            assert!(
                refusals(&s, RuleId::DETACHED_MARKS_V1).is_empty(),
                "detached-marks refused punctuation SV row: {row}"
            );
            assert_eq!(
                prose_unrestricted
                    .evaluate_with_options(s.as_str(), FULL, &ReportOptions::default())
                    .unwrap()
                    .accepted()
                    .unwrap()
                    .as_str(),
                s,
                "unrestricted prose@1 refused punctuation SV row: {row}"
            );
            punct_count += 1;
        }
        sv_count += 1;
    }
    assert_eq!(sv_count, 1437);
    assert_eq!(punct_count, 28);

    let mut ivd_count = 0usize;
    for row in rows(data!("IVD_Sequences.txt")) {
        let s = spelling(row.split_once(';').unwrap().0);
        assert!(
            refusals(&s, RuleId::INVISIBLES_V1).is_empty(),
            "invisibles refused IVD row: {row}"
        );
        ivd_count += 1;
    }
    assert_eq!(ivd_count, 39509);

    assert!(refusals("\u{1000}\u{1031}\u{FE00}", RuleId::INVISIBLES_V1).is_empty());
    assert!(refusals("\u{1000}\u{1031}\u{FE00}", RuleId::DETACHED_MARKS_V1).is_empty());

    assert_eq!(refusals("A\u{FE00}", RuleId::INVISIBLES_V1).len(), 1);
    assert_eq!(refusals("\u{FE00}", RuleId::INVISIBLES_V1).len(), 1);
    assert_eq!(
        refusals("\u{3402}\u{E0100}\u{E0100}", RuleId::INVISIBLES_V1)
            .into_iter()
            .map(|(r, _)| r)
            .collect::<Vec<_>>(),
        [7..11]
    );
    assert_eq!(
        refusals("\u{3402}\u{0301}\u{E0100}", RuleId::INVISIBLES_V1).len(),
        1
    );
    assert_eq!(
        refusals("\u{2018}\u{FE00}\u{0301}", RuleId::DETACHED_MARKS_V1)
            .into_iter()
            .map(|(r, _)| r)
            .collect::<Vec<_>>(),
        [6..8]
    );
    assert_eq!(
        refusals("\u{1031}\u{FE00}", RuleId::DETACHED_MARKS_V1).len(),
        1
    );
}

#[test]
fn emoji_18_rows_and_presentation_pairs() {
    let mut total = 0;
    let mut plain_singletons = 0;
    for row in rows(data!("emoji-test.txt")) {
        let (hex, status) = row.split_once(';').unwrap();
        let s = spelling(hex);
        assert!(hidden_passes(&s), "{row}");
        assert!(refusals(&s, RuleId::INVISIBLES_V1).is_empty(), "{row}");
        let joiners_and_selectors: Vec<_> = s
            .char_indices()
            .filter(|&(_, c)| matches!(c, '\u{200D}' | '\u{FE0E}' | '\u{FE0F}'))
            .map(|(at, c)| at..at + c.len_utf8())
            .collect();
        if !joiners_and_selectors.is_empty() {
            let extended = format!("{s}\u{0301}");
            let refused: Vec<_> = refusals(&extended, RuleId::INVISIBLES_V1)
                .into_iter()
                .map(|(source, _)| source)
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
        assert!(refusals(&s, RuleId::INVISIBLES_V1).is_empty(), "{row}");
        let extended = format!("{s}\u{0301}");
        let refused: Vec<_> = refusals(&extended, RuleId::INVISIBLES_V1)
            .into_iter()
            .map(|(source, _)| source)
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
fn emoji_repair_is_rejected_by_builder() {
    assert_eq!(
        PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::EMOJI_V1, Action::Repair)
            .build()
            .unwrap_err(),
        BuildError::NoRepair(RuleId::EMOJI_V1)
    );
}

#[test]
fn nfc_lines_and_count_units() {
    let input = "\u{1100}\u{1161} e\u{301} \u{16D63}\u{16D68} \u{0344}";
    let normalized = edited(input, RuleId::NON_NFC_V1, FULL)
        .unwrap()
        .accepted()
        .unwrap()
        .as_str()
        .to_owned();
    assert_eq!(normalized, "가 é \u{16D6A} \u{0308}\u{0301}");
    assert_eq!(normalized, input.nfc().collect::<String>());
    assert_eq!(
        edited(&normalized, RuleId::NON_NFC_V1, FULL)
            .unwrap()
            .accepted()
            .unwrap()
            .as_str(),
        normalized
    );
    let decision = checked(input.as_bytes(), RuleId::NON_NFC_V1, FULL).unwrap();
    let refused: Vec<_> = decision
        .report()
        .findings()
        .iter()
        .map(|f| &input[exact_range(f.attribution())])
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
    assert!(matches!(
        checked(normalized.as_bytes(), RuleId::NON_NFC_V1, FULL)
            .unwrap()
            .outcome(),
        Outcome::Pass(_)
    ));
    assert!(matches!(
        checked("\u{0301}".as_bytes(), RuleId::NON_NFC_V1, FULL)
            .unwrap()
            .outcome(),
        Outcome::Pass(_)
    ));

    let input = "\r\n\ra\n\x0B\x0C\u{0085}\u{2028}\u{2029}";
    for (rule, expected) in [
        (RuleId::CR_V1, vec![0..2, 2..3]),
        (
            RuleId::LINE_BREAKS_V1,
            vec![0..2, 2..3, 4..5, 5..6, 6..7, 7..9, 9..12, 12..15],
        ),
    ] {
        let decision = checked(input.as_bytes(), rule, FULL).unwrap();
        let Outcome::Refuse(refused) = decision.outcome() else {
            panic!("expected refusal for {rule}");
        };
        assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(rule)
        );
        let breaks: Vec<_> = decision
            .report()
            .findings()
            .iter()
            .map(|f| exact_range(f.attribution()))
            .collect();
        assert_eq!(breaks, expected);
    }
    let lf = edited(input, RuleId::CR_V1, FULL)
        .unwrap()
        .accepted()
        .unwrap()
        .as_str()
        .to_owned();
    assert_eq!(lf, "\n\na\n\x0B\x0C\u{0085}\u{2028}\u{2029}");
    assert_eq!(
        edited(&lf, RuleId::CR_V1, FULL)
            .unwrap()
            .accepted()
            .unwrap()
            .as_str(),
        lf
    );
    assert!(matches!(
        checked(lf.as_bytes(), RuleId::CR_V1, FULL)
            .unwrap()
            .outcome(),
        Outcome::Pass(_)
    ));
    let text = "👩\u{200D}🔬";
    let MeasureOutcome::Complete(report) =
        measure_input(Edition::U18_0_2026, Input::str(text), FULL).unwrap()
    else {
        panic!("expected complete measurement");
    };
    let counts = *report.counts().unwrap();
    assert_eq!(
        (
            counts.bytes,
            counts.scalars,
            counts.utf16_units,
            counts.graphemes
        ),
        (11, 3, 5, 1)
    );
    assert_eq!(counts.unicode_version, "18.0.0");
    assert_eq!(report.edition(), Edition::U18_0_2026);
    let MeasureOutcome::Complete(empty) =
        measure_input(Edition::U18_0_2026, Input::str(""), FULL).unwrap()
    else {
        panic!("expected complete measurement");
    };
    let counts = empty.counts().copied().unwrap();
    assert_eq!(
        (
            counts.bytes,
            counts.scalars,
            counts.utf16_units,
            counts.graphemes,
            counts.unicode_version
        ),
        (0, 0, 0, 0, "18.0.0")
    );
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
        let full = edited(&input, RuleId::NON_NFC_V1, FULL).unwrap();
        assert_eq!(full.accepted().unwrap().as_str(), normalized);

        // The smallest storage cap that completes gives the full result; one byte less refuses.
        let with_storage =
            |storage| edited(&input, RuleId::NON_NFC_V1, FULL.with_storage_bytes(storage));
        let (mut low, mut high) = (0, FULL.storage_bytes());
        while low < high {
            let mid = low + (high - low) / 2;
            if with_storage(mid).is_ok() {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        assert!(low > 0);
        assert_eq!(with_storage(low).unwrap(), full);
        assert_eq!(
            with_storage(low - 1),
            Err(OperationError::Capacity {
                resource: Resource::Storage,
                limit: low - 1,
            })
        );

        // The output cap bounds the normalized text before it is materialized.
        let limit = normalized.len() as u64 - 1;
        assert_eq!(
            edited(&input, RuleId::NON_NFC_V1, FULL.with_output_bytes(limit)),
            Err(OperationError::Capacity {
                resource: Resource::Output,
                limit,
            })
        );
    }
}

#[test]
fn a_single_cluster_passes_a_grapheme_limit_but_not_a_byte_limit() {
    let input = "\u{1100}".repeat(4096);
    let MeasureOutcome::Complete(measured) =
        measure_input(Edition::U18_0_2026, Input::str(&input), FULL).unwrap()
    else {
        panic!("expected complete measurement");
    };
    let counts = *measured.counts().unwrap();
    assert_eq!(
        (counts.bytes, counts.scalars, counts.graphemes),
        (12288, 4096, 1)
    );

    let limit = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(1),
            },
        );
    let graphemes = limit.clone().build().unwrap();
    assert!(matches!(
        graphemes
            .evaluate_with_options(Input::str(&input), FULL, &ReportOptions::default())
            .unwrap()
            .outcome(),
        Outcome::Pass(_)
    ));
    let bytes = limit
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some((input.len() - 1) as u64),
            },
        )
        .build()
        .unwrap();
    let eval = bytes
        .evaluate_with_options(Input::str(&input), FULL, &ReportOptions::default())
        .unwrap();
    let Outcome::Refuse(refused) = eval.outcome() else {
        panic!("expected limit refusal");
    };
    assert_eq!(
        refused.deciding_refusal().class(),
        RefusalClass::MaxLimitExceeded
    );
}

#[test]
fn surrogate_encodings_are_invalid_utf8() {
    for bytes in [b"\xED\xA0\x80", b"\xED\xBF\xBF"] {
        assert!(matches!(
            inspect_input(Edition::U18_0_2026, Input::utf8_bytes(bytes), FULL, &ALL_OBSERVATIONS),
            Ok(MeasureOutcome::InvalidEncoding(failure)) if failure.kind() == EncodingErrorKind::InvalidUtf8
        ));
        let check = checked(bytes, RuleId::CONTROLS_V1, FULL).unwrap();
        let Outcome::Refuse(refused) = check.outcome() else {
            panic!("expected invalid encoding refusal");
        };
        assert_eq!(
            refused.deciding_refusal().class(),
            RefusalClass::InvalidEncoding
        );
        assert_eq!(refused.deciding_refusal().target(), &DecidingTarget::Absent);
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
        let outcome = inspect_input(
            Edition::U18_0_2026,
            Input::utf8_bytes(&bytes),
            FULL,
            &ALL_OBSERVATIONS,
        );
        assert_eq!(
            matches!(outcome, Ok(MeasureOutcome::Complete(_))),
            std::str::from_utf8(&bytes).is_ok()
        );
        let ascii = escape(&bytes).to_string();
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
            let limit = cut as u64;
            let too_large = OperationError::InputTooLarge { limit };
            let options = FULL.with_input_bytes(limit);
            assert_eq!(
                inspect_input(
                    Edition::U18_0_2026,
                    Input::utf8_bytes(text.as_bytes()),
                    options,
                    &ALL_OBSERVATIONS
                ),
                Err(too_large)
            );
            for rule in [
                RuleId::TAG_PAYLOADS_V1,
                RuleId::EMOJI_V1,
                RuleId::NON_NFC_V1,
                RuleId::CR_V1,
                RuleId::LINE_BREAKS_V1,
            ] {
                assert_eq!(
                    checked(text.as_bytes(), rule, options).err(),
                    Some(too_large)
                );
            }
            if !text.is_char_boundary(cut) {
                assert!(matches!(
                    inspect_input(
                        Edition::U18_0_2026,
                        Input::utf8_bytes(&text.as_bytes()[..cut]),
                        FULL,
                        &ALL_OBSERVATIONS
                    ),
                    Ok(MeasureOutcome::InvalidEncoding(_))
                ));
            }
        }
    }
    let overlong = b"\xC0\xAF";
    assert!(matches!(
        inspect_input(Edition::U18_0_2026, Input::utf8_bytes(overlong), FULL, &ALL_OBSERVATIONS),
        Ok(MeasureOutcome::InvalidEncoding(failure)) if failure.kind() == EncodingErrorKind::InvalidUtf8
    ));
    let overlong_check = checked(overlong, RuleId::CONTROLS_V1, FULL).unwrap();
    let Outcome::Refuse(refused) = overlong_check.outcome() else {
        panic!("expected invalid encoding refusal");
    };
    assert_eq!(
        refused.deciding_refusal().class(),
        RefusalClass::InvalidEncoding
    );

    let raw = b"e\xF0\x9F\x92\xe2\x80\xae\xFF";
    assert_eq!(unescape(&escape(raw).to_string()), raw);
    assert!(matches!(
        inspect_input(Edition::U18_0_2026, Input::utf8_bytes(raw), FULL, &ALL_OBSERVATIONS),
        Ok(MeasureOutcome::InvalidEncoding(failure)) if failure.span().as_usize_range() == Some(1..4)
    ));
    let separated = format!("🇫{}🇮", char::REPLACEMENT_CHARACTER);
    let mut split = "🇫".as_bytes().to_vec();
    split.push(0xFF);
    split.extend_from_slice("🇮".as_bytes());
    assert!(emoji(&separated).is_empty());
    let split_eval = checked(&split, RuleId::EMOJI_V1, FULL).unwrap();
    assert!(matches!(
        split_eval.outcome(),
        Outcome::Refuse(refused)
            if refused.deciding_refusal().class() == RefusalClass::InvalidEncoding
    ));
    assert!(split_eval.report().findings().is_empty());

    let encoded = format!("{} {}", tag("secret"), tag("hidden"));
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::TAG_PAYLOADS_V1, Action::Reject)
        .build()
        .unwrap();
    let observed = profile
        .evaluate_with_options(Input::utf8_bytes(encoded.as_bytes()), FULL, &ALL_FINDINGS)
        .unwrap();
    let capped = profile
        .evaluate_with_options(
            Input::utf8_bytes(encoded.as_bytes()),
            FULL,
            &ReportOptions::new().findings(1),
        )
        .unwrap();
    let omitted = profile
        .evaluate_with_options(
            Input::utf8_bytes(encoded.as_bytes()),
            FULL,
            &ReportOptions::new().findings(0),
        )
        .unwrap();
    assert_eq!(capped.outcome(), observed.outcome());
    assert_eq!(omitted.outcome(), observed.outcome());
    assert_eq!(capped.report().findings().len(), 1);
    assert_eq!(
        capped.report().omitted_findings(),
        observed.report().findings().len() - 1
    );
    assert_eq!(observed.report().findings_state(), SectionState::Complete);
    assert_eq!(capped.report().findings_state(), SectionState::Truncated);
    assert_eq!(omitted.report().findings_state(), SectionState::Omitted);
    assert!(omitted.report().findings().is_empty());

    for (input, limit) in [("é", 0), ("\u{0344}", 3)] {
        assert_eq!(
            edited(input, RuleId::NON_NFC_V1, FULL.with_output_bytes(limit)),
            Err(OperationError::Capacity {
                resource: Resource::Output,
                limit,
            })
        );
    }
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
        assert!(hidden_passes(&text));
        assert!(matches!(
            inspect_input(
                Edition::U18_0_2026,
                Input::utf8_bytes(text.as_bytes()),
                FULL,
                &ALL_OBSERVATIONS
            ),
            Ok(MeasureOutcome::Complete(_))
        ));
    }
}
