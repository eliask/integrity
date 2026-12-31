#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::single_range_in_vec_init
)]

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use bounded_unicode::MajorCategory;
use text_policy::Edition;
use text_policy::inspection::{
    DetailRequest, FeatureKind, FeatureSelection, Inspection, InspectionOutcome, InspectionRequest,
    inspect,
};
use text_policy::{
    Action, Admission, BuildError, CheckPoint, Class, DecompositionTag, Diagnostic, Direction,
    EncodingErrorKind, Input, LimitBounds, Location, MatchKind, OperationError, Options, PackId,
    PackSet, Policy, PolicyBuilder, PresetId, Reason, Refused, Repertoire, Resource, RuleId, Unit,
    escape,
};
use unicode_normalization::UnicodeNormalization;

const FULL: Options = Options::for_max_input(10_000_000);

/// Every occurrence and every classed character an inspection finds.
const ALL_DETAIL: DetailRequest = DetailRequest::NONE
    .occurrences(usize::MAX, usize::MAX)
    .characters(usize::MAX)
    .skip_plain_whitespace(false);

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

fn exact_range(location: Location<'_>) -> Range<usize> {
    match location {
        Location::Exact(span) => span,
        other => panic!("expected Location::Exact, got {other:?}"),
    }
}

/// Inspect `input` under `features`, keeping every occurrence and classed character.
fn inspected(
    input: Input<'_>,
    features: FeatureSelection,
    options: Options,
) -> Result<InspectionOutcome, OperationError> {
    let request = InspectionRequest::new(Edition::U18)
        .unwrap()
        .features(features)
        .detail(ALL_DETAIL);
    inspect(input, &request, &options)
}

fn complete(input: Input<'_>, features: FeatureSelection) -> Inspection {
    match inspected(input, features, FULL).unwrap() {
        InspectionOutcome::Complete(inspection) => inspection,
        other @ InspectionOutcome::InvalidEncoding(..) => panic!("{input:?}: {other:?}"),
    }
}

use std::sync::{Mutex, OnceLock};

fn single_rule_policy(rule: RuleId, action: Action) -> Policy {
    static CACHE: OnceLock<Mutex<Vec<(RuleId, Action, Policy)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = match cache.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if let Some((_, _, policy)) = guard.iter().find(|(r, a, _)| *r == rule && *a == action) {
        return policy.clone();
    }
    let policy = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(rule, action)
        .build()
        .unwrap();
    guard.push((rule, action, policy.clone()));
    policy
}

/// Admission of `input` by a policy that rejects only `rule`.
fn checked(input: &[u8], rule: RuleId, options: Options) -> Result<Admission<'_>, OperationError> {
    single_rule_policy(rule, Action::Reject).admit(Input::utf8_bytes(input), &options)
}

fn refused(admission: Admission<'_>) -> Refused {
    match admission {
        Admission::Refuse(refused) => refused,
        Admission::Pass(accepted) => panic!("expected a refusal, got {accepted:?}"),
    }
}

fn accepted(admission: Admission<'_>) -> String {
    match admission {
        Admission::Pass(accepted) => accepted.as_str().to_owned(),
        Admission::Refuse(refused) => panic!("expected a pass, got {refused:?}"),
    }
}

/// Every match of `rule` on `text`, as inspection reports them. A policy that rejects only
/// `rule` refuses exactly when there is one, counting every match and keeping the first.
fn refusals(text: &str, rule: RuleId) -> Vec<(Range<usize>, MatchKind)> {
    let inspection = complete(
        Input::utf8_bytes(text.as_bytes()),
        FeatureSelection::PROPERTIES.with_rule(rule),
    );
    let matches: Vec<_> = inspection
        .occurrences()
        .items()
        .iter()
        .filter(|occurrence| occurrence.feature() == FeatureKind::Rule(rule))
        .map(|occurrence| (occurrence.location(), occurrence.kind().unwrap()))
        .collect();
    match checked(text.as_bytes(), rule, FULL).unwrap() {
        Admission::Pass(_) => assert!(matches.is_empty(), "{rule} passed {text:?}"),
        Admission::Refuse(refused) => {
            assert_eq!(refused.total(), matches.len() as u64, "{rule} {text:?}");
            let kept: Vec<_> = refused
                .violations()
                .iter()
                .map(|violation| match *violation.reason() {
                    Reason::Rule { id, kind } if id == rule => {
                        (exact_range(violation.location()), kind)
                    }
                    _ => panic!("{rule} {text:?}: {violation:?}"),
                })
                .collect();
            assert_eq!(kept, matches[..kept.len()], "{rule} {text:?}");
        }
    }
    matches
}

/// Admission of `input` by a policy that repairs only `edit`.
fn edited(input: &str, edit: RuleId, options: Options) -> Result<Admission<'_>, OperationError> {
    single_rule_policy(edit, Action::Repair).admit(Input::str(input), &options)
}

fn hidden_passes(text: &str) -> bool {
    matches!(
        checked(text.as_bytes(), RuleId::TAG_PAYLOADS, FULL).unwrap(),
        Admission::Pass(_)
    )
}

fn emoji(text: &str) -> Vec<Range<usize>> {
    refusals(text, RuleId::EMOJI)
        .into_iter()
        .map(|(range, _)| range)
        .collect()
}

/// The encoding failure that refuses `input` at ingress under a policy rejecting `rule`, as its
/// kind and byte range.
fn invalid_encoding(input: &[u8], rule: RuleId) -> (EncodingErrorKind, Range<usize>) {
    let refused = refused(checked(input, rule, FULL).unwrap());
    assert_eq!(refused.at(), CheckPoint::Ingress);
    assert_eq!(refused.total(), 1);
    let violation = &refused.violations()[0];
    let Reason::InvalidEncoding(kind) = *violation.reason() else {
        panic!("expected an encoding failure, got {violation:?}");
    };
    (kind, exact_range(violation.location()))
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
                inspected(
                    Input::utf8_bytes(s.as_bytes()),
                    FeatureSelection::PROPERTIES,
                    FULL
                ),
                Ok(InspectionOutcome::Complete(_))
            ),
            "{s:?}"
        );
        assert!(hidden_passes(s), "{s:?}");
    }
    let inspection = complete(Input::str("é\u{202E}x"), FeatureSelection::PROPERTIES);
    let character = inspection
        .characters()
        .items()
        .iter()
        .find(|character| character.location() == (2..5))
        .unwrap();
    let kind = MatchKind::Scalar {
        scalar: character.scalar(),
        classes: character.classes(),
    };
    assert_eq!(kind.label(Edition::U18), "RIGHT-TO-LEFT OVERRIDE");
    for class in [Class::Format, Class::BidiControl, Class::DefaultIgnorable] {
        assert!(character.classes().contains(class));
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
    // The prepended concatenation marks, visible signs that invisibles passes.
    let mut prepended = vec![false; 0x110000];
    for row in rows(data!("PropList.txt")) {
        let (field, property) = row.split_once(';').unwrap();
        if property.trim() == "Prepended_Concatenation_Mark" {
            let field = field.trim();
            let (from, to) = field.split_once("..").unwrap_or((field, field));
            let hex = |field| usize::from_str_radix(field, 16).unwrap();
            prepended[hex(from)..=hex(to)].fill(true);
        }
    }
    assert_eq!(prepended.iter().filter(|&&p| p).count(), 13);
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

    // The compatibility characters a writing-system pack admits are ordinary text, which the
    // rule passes, as are U+00AA, U+00BA, U+2122 and U+2139.
    let packs = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::packs(
            PackSet::new(PackId::ALL.iter().copied()).unwrap(),
        ))
        .build()
        .unwrap();
    let admitted = |cp: usize| {
        matches!(cp, 0xAA | 0xBA | 0x2122 | 0x2139)
            || matches!(
                packs.admit(
                    char::from_u32(u32::try_from(cp).unwrap())
                        .unwrap()
                        .to_string()
                        .as_str(),
                    &FULL
                ),
                Ok(Admission::Pass(_))
            )
    };
    let mut styles = BTreeMap::new();
    for (cp, combining_class, mapping) in decompositions {
        let (tag, hex) = mapping.split_once(' ').unwrap();
        let style = match tag {
            "<font>" => DecompositionTag::Font,
            "<super>" => DecompositionTag::Super,
            "<sub>" => DecompositionTag::Sub,
            "<circle>" => DecompositionTag::Circle,
            "<square>" => DecompositionTag::Square,
            // The Roman numerals and the enclosed and punctuated letters and digits.
            "<compat>"
                if [
                    0x2160..=0x217F,
                    0x2474..=0x24B5,
                    0x1F100..=0x1F10A,
                    0x1F110..=0x1F12A,
                ]
                .iter()
                .any(|range| range.contains(&cp)) =>
            {
                DecompositionTag::Compat
            }
            _ => continue,
        };
        if !admitted(cp) && spelling(hex).chars().any(|c| alphanumeric[c as usize]) {
            // NFC must preserve styled scalars and their source ranges for early checks.
            assert_eq!(combining_class, "0", "U+{cp:04X}");
            assert!(!canonical_components.contains(&cp), "U+{cp:04X}");
            styles.insert(cp, style);
        }
    }

    let mut tested = 0;
    for start in (0..0x110000).step_by(4096) {
        let text: String = (start..start + 4096).filter_map(char::from_u32).collect();
        let inspection = complete(Input::str(&text), FeatureSelection::PROPERTIES);
        let mut observations = inspection
            .characters()
            .items()
            .iter()
            .map(|character| {
                (
                    character.location(),
                    character.scalar(),
                    character.classes(),
                )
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
            RuleId::DIRECTION_OVERRIDES,
            RuleId::DIRECTION_ISOLATES,
            RuleId::DIRECTION_EMBEDDINGS,
            RuleId::INVISIBLES,
            RuleId::CONTROLS,
            RuleId::CONTROLS_EXCEPT_TAB_LF,
            RuleId::SOURCE_CONTROLS,
            RuleId::STYLED_ALPHANUMERICS,
            RuleId::PRIVATE_USE,
            RuleId::UNASSIGNED,
            RuleId::OBJECT_REPLACEMENTS,
        ] {
            let mut actual = refusals(&isolated, rule).into_iter();
            for (at, c) in isolated.char_indices().step_by(2) {
                let mask = expected[c as usize];
                let has = |class| {
                    let i = classes.iter().position(|&value| value == class).unwrap();
                    mask & (1 << i) != 0
                };
                let refuses = match rule {
                    RuleId::DIRECTION_OVERRIDES => matches!(c, '\u{202D}' | '\u{202E}'),
                    RuleId::DIRECTION_ISOLATES => matches!(c, '\u{2066}'..='\u{2069}'),
                    RuleId::DIRECTION_EMBEDDINGS => matches!(c, '\u{202A}'..='\u{202C}'),
                    // U+00AD, the Bidi_Control scalars, tag payloads and unassigned code points
                    // have rules of their own, and the prepended concatenation marks are visible
                    // signs.
                    RuleId::INVISIBLES => {
                        (has(Class::Format) || has(Class::DefaultIgnorable))
                            && c != '\u{00AD}'
                            && !has(Class::BidiControl)
                            && !has(Class::TagPayload)
                            && !has(Class::Unassigned)
                            && !prepended[c as usize]
                    }
                    RuleId::CONTROLS => has(Class::Control),
                    // A form feed between spaces is not alone on its line.
                    RuleId::CONTROLS_EXCEPT_TAB_LF | RuleId::SOURCE_CONTROLS => {
                        has(Class::Control) && !matches!(c, '\t' | '\n')
                    }
                    RuleId::OBJECT_REPLACEMENTS => c == '\u{FFFC}',
                    RuleId::PRIVATE_USE => has(Class::PrivateUse),
                    RuleId::UNASSIGNED => has(Class::Unassigned) || has(Class::Noncharacter),
                    RuleId::STYLED_ALPHANUMERICS => styles.contains_key(&(c as usize)),
                    _ => panic!("unexpected rule {rule}"),
                };
                if refuses {
                    let kind = if rule == RuleId::STYLED_ALPHANUMERICS {
                        MatchKind::StyledCompatibility {
                            scalar: c,
                            tag: styles[&(c as usize)],
                        }
                    } else {
                        MatchKind::Scalar {
                            scalar: c,
                            classes: Edition::U18.classes(c),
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

/// The `<compat>` characters with a letter or decimal digit in their decomposition, outside the
/// Hangul compatibility jamo and the Latin ligatures other rules decide: the candidates round 4B
/// weighed for `styled-alphanumerics`. Most CJK ideographs are `First`/`Last` range records in
/// `UnicodeData.txt`, so an enumeration that looks each mapped scalar up as its own row misses the
/// Kangxi radicals and finds 299; counting every member of a range finds 561. The rule matches
/// the Roman numerals and the 104 enclosed and punctuated forms, 136, and none of the rest.
#[test]
fn compatibility_candidates_count_every_member_of_a_range_record() {
    let mut category = vec![""; 0x110000];
    let mut row_category = BTreeMap::new();
    let mut compat = Vec::new();
    let mut first = None;
    for row in rows(data!("UnicodeData.txt")) {
        let fields: Vec<&str> = row.split(';').collect();
        let cp = usize::from_str_radix(fields[0], 16).unwrap();
        row_category.insert(cp, fields[2]);
        if fields[1].ends_with(", First>") {
            first = Some(cp);
            continue;
        }
        category[first.take().unwrap_or(cp)..=cp].fill(fields[2]);
        if let Some(mapping) = fields[5].strip_prefix("<compat> ") {
            let mapped: Vec<usize> = mapping
                .split(' ')
                .map(|hex| usize::from_str_radix(hex, 16).unwrap())
                .collect();
            compat.push((cp, mapped));
        }
    }
    let alphanumeric = |category: &str| category.starts_with('L') || category == "Nd";
    let decided = |cp: usize| (0x3131..=0x318E).contains(&cp) || (0xFB00..=0xFB06).contains(&cp);
    let candidates: Vec<usize> = compat
        .iter()
        .filter(|(cp, mapped)| {
            !decided(*cp) && mapped.iter().any(|&scalar| alphanumeric(category[scalar]))
        })
        .map(|&(cp, _)| cp)
        .collect();
    let by_row = compat
        .iter()
        .filter(|(cp, mapped)| {
            !decided(*cp)
                && mapped
                    .iter()
                    .any(|scalar| row_category.get(scalar).is_some_and(|c| alphanumeric(c)))
        })
        .count();
    assert_eq!((candidates.len(), by_row), (561, 299));
    let kangxi = candidates
        .iter()
        .filter(|&&cp| (0x2F00..=0x2FD5).contains(&cp))
        .count();
    assert_eq!(kangxi, 214);
    let text: String = candidates
        .iter()
        .map(|&cp| char::from_u32(u32::try_from(cp).unwrap()).unwrap())
        .collect();
    let matched: Vec<usize> = refusals(&text, RuleId::STYLED_ALPHANUMERICS)
        .into_iter()
        .map(|(_, kind)| kind.scalar().unwrap() as usize)
        .collect();
    let expected: Vec<usize> = (0x2160..=0x217F)
        .chain(0x2474..=0x24B5)
        .chain(0x1F100..=0x1F10A)
        .chain(0x1F110..=0x1F12A)
        .collect();
    assert_eq!(matched.len(), 136);
    assert_eq!(matched, expected);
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
    // Characters the debris test looks past, and those that open the text beside them. A soft
    // hyphen is not paste debris, so the test reads it as a neighbour; nor is a U+FEFF inside
    // the text, which stays for invisibles.
    let passed = |c: char| mark(c) || matches!(c, '\u{200B}' | '\u{200C}' | '\u{2060}');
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
        // (offset of the joiner, scalar probed, passes invisibles, is paste-debris)
        let mut positions = Vec::new();
        for c in (start..start + 1024).filter_map(char::from_u32) {
            let virama = viramas.contains(&c);
            let alone = passed(c) || opens(c);
            let solid_open = opens(c) && !passed(c);
            // Each probe starts after a space or at the start of the text, and ends with a space.
            // A ZWJ after a dual-joining letter, before a space, shows its joined form.
            let joined_form = !mark(c) && joining[c as usize] == "D";
            // Persian keeps a suffix apart from an Arabic-script number with a ZWNJ.
            let number_suffix = matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}');
            for (prefix, middle, suffix, debris, orthographic) in [
                (None, '\u{200D}', None, false, joined_form),
                (
                    None,
                    '\u{200C}',
                    Some(beh),
                    alone,
                    number_suffix || cursive_pair(c, beh),
                ),
                // BEH ZWJ ZWNJ BEH is the Arabic sequence that shows the first letter joined and
                // the second alone.
                (
                    Some(beh),
                    '\u{200C}',
                    Some(beh),
                    solid_open,
                    number_suffix || mark(c) || cursive_pair(c, beh) || c == '\u{200D}',
                ),
                // Directly before a combining mark a ZWNJ is never debris; only a virama before it
                // explains it there.
                (
                    None,
                    '\u{200C}',
                    Some(c),
                    alone && !mark(c),
                    cursive_pair(c, c),
                ),
            ] {
                text.extend(prefix);
                text.push(c);
                positions.push((text.len(), c, !debris && (virama || orthographic), debris));
                text.push(middle);
                text.extend(suffix);
                text.push(' ');
            }
            // A ZWNJ directly before a combining mark is never debris and no letter context
            // explains it: an Arabic vowel mark belongs before the joiner.
            for (suffix, debris, orthographic) in [
                (None, alone && !mark(c), !alone && cursive_pair(beh, c)),
                (Some(beh), solid_open, !mark(c) && cursive_pair(beh, c)),
            ] {
                text.push(beh);
                positions.push((text.len(), c, !debris && orthographic, debris));
                text.push('\u{200C}');
                text.push(c);
                text.extend(suffix);
                text.push(' ');
            }
        }
        let refused: BTreeSet<_> = refusals(&text, RuleId::INVISIBLES)
            .into_iter()
            .map(|(source, _)| source.start)
            .collect();
        let debris: BTreeSet<_> = refusals(&text, RuleId::PASTE_DEBRIS)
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
fn complete_flag_contexts_and_every_other_tag_payload() {
    let rgi: BTreeSet<String> = ["gbeng", "gbsct", "gbwls"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    let codes = flag_ids();
    assert_eq!(codes.len(), 5684);
    for id in codes {
        let flag = format!("🏴{}\u{E007F}", tag(&id));
        if rgi.contains(&id) {
            assert!(hidden_passes(&flag), "{id}");
            assert_eq!(emoji(&flag), [0..flag.len()], "{id}");
            assert!(refusals(&flag, RuleId::INVISIBLES).is_empty(), "{id}");
            // A mark after the flag leaves its cluster no RGI sequence: the cancel tag is an
            // invisible character again, and the payload, a valid flag's, is not hidden text.
            let extended = format!("{flag}\u{0301}");
            assert_eq!(
                refusals(&extended, RuleId::INVISIBLES),
                [(
                    flag.len() - 4..flag.len(),
                    MatchKind::Scalar {
                        scalar: '\u{E007F}',
                        classes: Edition::U18.classes('\u{E007F}'),
                    }
                )],
                "{id}"
            );
            assert!(refusals(&extended, RuleId::TAG_PAYLOADS).is_empty(), "{id}");
        } else {
            // Non-RGI CLDR subdivision/region tag sequences are refused.
            assert!(!hidden_passes(&flag), "{id}");
            assert_eq!(emoji(&flag), [0..4], "{id}");
            assert_eq!(
                refusals(&flag, RuleId::TAG_PAYLOADS),
                [(4..flag.len() - 4, MatchKind::TagPayload)],
                "{id}"
            );
            // The payload is tag-payloads' alone; invisibles refuses only the cancel tag.
            assert_eq!(
                refusals(&flag, RuleId::INVISIBLES),
                [(
                    flag.len() - 4..flag.len(),
                    MatchKind::Scalar {
                        scalar: '\u{E007F}',
                        classes: Edition::U18.classes('\u{E007F}'),
                    }
                )],
                "{id}"
            );
        }
    }
    // Markers without a payload pass: the rule matches payload runs.
    for s in ["\u{E007F}", "\u{E0001}", "\u{E002}", "\u{E0002}"] {
        assert!(hidden_passes(s));
    }
    for (before, payload, after) in [
        ("ok", "secret", ""),
        ("🏴", "gbeng", ""),
        ("X", "gbeng", "\u{E007F}"),
        ("🏴", "gbeng", "\u{E007E}"),
        ("🏴", "gbzzz", "\u{E007F}"),
        ("🏴", "USCA", "\u{E007F}"),
        ("🏴", "usca", "\u{E007F}"),
        ("🏴", "usny", "\u{E007F}"),
        ("🏴", "001", "\u{E007F}"),
        // A language tag no longer exempts its payload, however well formed.
        ("\u{E0001}", "ja-JP", "日本語"),
        ("\u{E0001}", "ja", ""),
        ("\u{E0001}", "a-12-bCd", "x"),
        ("\u{E0001}", "ja--JP", ""),
        ("\u{E0001}", "123", ""),
        ("\u{E0001}", "abcdefghi", ""),
        ("\u{E0001}", "ja-abcdefghi", ""),
        (&format!("🏴{}\u{E007F}", tag("gbeng")), "x", ""),
    ] {
        let encoded = tag(payload);
        let input = format!("{before}{encoded}{after}");
        let refused = refused(checked(input.as_bytes(), RuleId::TAG_PAYLOADS, FULL).unwrap());
        let extra = usize::from(after == "\u{E007E}") * after.len();
        let expected_range = before.len()..before.len() + encoded.len() + extra;
        assert_eq!(refused.at(), CheckPoint::Candidate, "{input:?}");
        let causes: Vec<_> = refused
            .violations()
            .iter()
            .map(|violation| (*violation.reason(), exact_range(violation.location())))
            .collect();
        assert_eq!(
            causes,
            [(
                Reason::Rule {
                    id: RuleId::TAG_PAYLOADS,
                    kind: MatchKind::TagPayload,
                },
                expected_range
            )],
            "{input:?}"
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
    let prose_unrestricted = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();

    for row in rows(data!("StandardizedVariants.txt")) {
        let s = spelling(row.split_once(';').unwrap().0);
        assert!(
            refusals(&s, RuleId::INVISIBLES).is_empty(),
            "invisibles refused SV row: {row}"
        );
        let first = s.chars().next().unwrap();
        if Edition::U18.unicode().major_category(first) == MajorCategory::Punctuation {
            assert!(
                refusals(&s, RuleId::DETACHED_MARKS).is_empty(),
                "detached-marks refused punctuation SV row: {row}"
            );
            assert_eq!(
                accepted(prose_unrestricted.admit(s.as_str(), &FULL).unwrap()),
                s,
                "unrestricted prose refused punctuation SV row: {row}"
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
            refusals(&s, RuleId::INVISIBLES).is_empty(),
            "invisibles refused IVD row: {row}"
        );
        ivd_count += 1;
    }
    assert_eq!(ivd_count, 39509);

    assert!(refusals("\u{1000}\u{1031}\u{FE00}", RuleId::INVISIBLES).is_empty());
    assert!(refusals("\u{1000}\u{1031}\u{FE00}", RuleId::DETACHED_MARKS).is_empty());

    assert_eq!(refusals("A\u{FE00}", RuleId::INVISIBLES).len(), 1);
    assert_eq!(refusals("\u{FE00}", RuleId::INVISIBLES).len(), 1);
    assert_eq!(
        refusals("\u{3402}\u{E0100}\u{E0100}", RuleId::INVISIBLES)
            .into_iter()
            .map(|(r, _)| r)
            .collect::<Vec<_>>(),
        [7..11]
    );
    assert_eq!(
        refusals("\u{3402}\u{0301}\u{E0100}", RuleId::INVISIBLES).len(),
        1
    );
    assert_eq!(
        refusals("\u{2018}\u{FE00}\u{0301}", RuleId::DETACHED_MARKS)
            .into_iter()
            .map(|(r, _)| r)
            .collect::<Vec<_>>(),
        [6..8]
    );
    assert_eq!(
        refusals("\u{1031}\u{FE00}", RuleId::DETACHED_MARKS).len(),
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
        assert!(refusals(&s, RuleId::INVISIBLES).is_empty(), "{row}");
        let joiners_and_selectors: Vec<_> = s
            .char_indices()
            .filter(|&(_, c)| matches!(c, '\u{200D}' | '\u{FE0E}' | '\u{FE0F}'))
            .map(|(at, c)| at..at + c.len_utf8())
            .collect();
        if !joiners_and_selectors.is_empty() {
            let extended = format!("{s}\u{0301}");
            let refused: Vec<_> = refusals(&extended, RuleId::INVISIBLES)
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
        assert!(refusals(&s, RuleId::INVISIBLES).is_empty(), "{row}");
        let extended = format!("{s}\u{0301}");
        let refused: Vec<_> = refusals(&extended, RuleId::INVISIBLES)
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
        PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::EMOJI, Action::Repair)
            .build()
            .unwrap_err(),
        BuildError::NoRepair(RuleId::EMOJI)
    );
}

#[test]
fn nfc_lines_and_count_units() {
    let input = "\u{1100}\u{1161} e\u{301} \u{16D63}\u{16D68} \u{0344}";
    let normalized = accepted(edited(input, RuleId::NON_NFC, FULL).unwrap());
    assert_eq!(normalized, "가 é \u{16D6A} \u{0308}\u{0301}");
    assert_eq!(normalized, input.nfc().collect::<String>());
    assert_eq!(
        accepted(edited(&normalized, RuleId::NON_NFC, FULL).unwrap()),
        normalized
    );
    let refused_spans: Vec<_> = refusals(input, RuleId::NON_NFC)
        .into_iter()
        .map(|(range, _)| &input[range])
        .collect();
    assert_eq!(
        refused_spans,
        [
            "\u{1100}\u{1161}",
            "e\u{301}",
            "\u{16D63}\u{16D68}",
            " \u{0344}"
        ]
    );
    assert!(matches!(
        checked(normalized.as_bytes(), RuleId::NON_NFC, FULL).unwrap(),
        Admission::Pass(_)
    ));
    assert!(matches!(
        checked("\u{0301}".as_bytes(), RuleId::NON_NFC, FULL).unwrap(),
        Admission::Pass(_)
    ));

    let input = "\r\n\ra\n\x0B\x0C\u{0085}\u{2028}\u{2029}";
    for (rule, expected) in [
        (RuleId::CR, vec![0..2, 2..3]),
        (
            RuleId::LINE_BREAKS,
            vec![0..2, 2..3, 4..5, 5..6, 6..7, 7..9, 9..12, 12..15],
        ),
    ] {
        let refused = refused(checked(input.as_bytes(), rule, FULL).unwrap());
        assert_eq!(refused.at(), CheckPoint::Candidate);
        let breaks: Vec<_> = refused
            .violations()
            .iter()
            .map(|violation| {
                assert!(
                    matches!(*violation.reason(), Reason::Rule { id, .. } if id == rule),
                    "{violation:?}"
                );
                exact_range(violation.location())
            })
            .collect();
        assert_eq!(breaks, expected);
    }
    let lf = accepted(edited(input, RuleId::CR, FULL).unwrap());
    assert_eq!(lf, "\n\na\n\x0B\x0C\u{0085}\u{2028}\u{2029}");
    assert_eq!(accepted(edited(&lf, RuleId::CR, FULL).unwrap()), lf);
    assert!(matches!(
        checked(lf.as_bytes(), RuleId::CR, FULL).unwrap(),
        Admission::Pass(_)
    ));
    let inspection = complete(Input::str("👩\u{200D}🔬"), FeatureSelection::PROPERTIES);
    let counts = *inspection.counts();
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
    assert_eq!(inspection.edition(), Edition::U18);
    let counts = *complete(Input::str(""), FeatureSelection::PROPERTIES).counts();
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
        let full = edited(&input, RuleId::NON_NFC, FULL).unwrap();
        assert_eq!(accepted(full.clone()), normalized);

        // The smallest storage cap that completes gives the full result; one byte less refuses.
        let with_storage =
            |storage| edited(&input, RuleId::NON_NFC, FULL.with_storage_bytes(storage));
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
            edited(&input, RuleId::NON_NFC, FULL.with_output_bytes(limit)),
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
    let counts = *complete(Input::str(&input), FeatureSelection::PROPERTIES).counts();
    assert_eq!(
        (counts.bytes, counts.scalars, counts.graphemes),
        (12288, 4096, 1)
    );

    let limit = PolicyBuilder::new(Edition::U18)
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
        graphemes.admit(Input::str(&input), &FULL).unwrap(),
        Admission::Pass(_)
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
    let refused = refused(bytes.admit(Input::str(&input), &FULL).unwrap());
    assert_eq!(refused.at(), CheckPoint::Output);
    let violations: Vec<_> = refused
        .violations()
        .iter()
        .map(|violation| (*violation.reason(), violation.location()))
        .collect();
    assert_eq!(
        violations,
        [(
            Reason::Limit {
                unit: Unit::Bytes,
                direction: Direction::Max,
                bound: (input.len() - 1) as u64,
                actual: input.len() as u64,
            },
            Location::WholeField
        )]
    );
}

#[test]
fn surrogate_encodings_are_invalid_utf8() {
    for bytes in [b"\xED\xA0\x80", b"\xED\xBF\xBF"] {
        let Ok(InspectionOutcome::InvalidEncoding(failure, _)) =
            inspected(Input::utf8_bytes(bytes), FeatureSelection::PROPERTIES, FULL)
        else {
            panic!("expected an encoding failure for {bytes:?}");
        };
        assert_eq!(failure.kind(), EncodingErrorKind::InvalidUtf8);
        assert_eq!(
            invalid_encoding(bytes, RuleId::CONTROLS),
            (EncodingErrorKind::InvalidUtf8, failure.location())
        );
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
        let outcome = inspected(
            Input::utf8_bytes(&bytes),
            FeatureSelection::PROPERTIES,
            FULL,
        );
        assert_eq!(
            matches!(outcome, Ok(InspectionOutcome::Complete(_))),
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
            let too_large = OperationError::InputTooLarge {
                limit,
                size: Some(text.len() as u64),
            };
            let options = FULL.with_input_bytes(limit);
            assert_eq!(
                inspected(
                    Input::utf8_bytes(text.as_bytes()),
                    FeatureSelection::ALL,
                    options
                ),
                Err(too_large)
            );
            for rule in [
                RuleId::TAG_PAYLOADS,
                RuleId::EMOJI,
                RuleId::NON_NFC,
                RuleId::CR,
                RuleId::LINE_BREAKS,
            ] {
                assert_eq!(
                    checked(text.as_bytes(), rule, options).err(),
                    Some(too_large)
                );
            }
            if !text.is_char_boundary(cut) {
                assert!(matches!(
                    inspected(
                        Input::utf8_bytes(&text.as_bytes()[..cut]),
                        FeatureSelection::PROPERTIES,
                        FULL
                    ),
                    Ok(InspectionOutcome::InvalidEncoding(..))
                ));
            }
        }
    }
    let overlong = b"\xC0\xAF";
    assert!(matches!(
        inspected(Input::utf8_bytes(overlong), FeatureSelection::PROPERTIES, FULL),
        Ok(InspectionOutcome::InvalidEncoding(failure, _)) if failure.kind() == EncodingErrorKind::InvalidUtf8
    ));
    assert_eq!(
        invalid_encoding(overlong, RuleId::CONTROLS).0,
        EncodingErrorKind::InvalidUtf8
    );

    let raw = b"e\xF0\x9F\x92\xe2\x80\xae\xFF";
    assert_eq!(unescape(&escape(raw).to_string()), raw);
    assert!(matches!(
        inspected(Input::utf8_bytes(raw), FeatureSelection::PROPERTIES, FULL),
        Ok(InspectionOutcome::InvalidEncoding(failure, _)) if failure.location() == (1..4)
    ));
    let separated = format!("🇫{}🇮", char::REPLACEMENT_CHARACTER);
    let mut split = "🇫".as_bytes().to_vec();
    split.push(0xFF);
    split.extend_from_slice("🇮".as_bytes());
    assert!(emoji(&separated).is_empty());
    // Ingress fails first, so the refusal reports the invalid byte and no emoji match.
    assert_eq!(
        invalid_encoding(&split, RuleId::EMOJI),
        (EncodingErrorKind::InvalidUtf8, 4..5)
    );

    // The detail kept never changes a result: a refusal counts and lists both payloads whether
    // or not it keeps the refused text, and an inspection keeping one occurrence or none still
    // counts both.
    let encoded = format!("{} {}", tag("secret"), tag("hidden"));
    let input = Input::utf8_bytes(encoded.as_bytes());
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::TAG_PAYLOADS, Action::Reject)
        .build()
        .unwrap();
    let plain = refused(profile.admit(input, &FULL).unwrap());
    let kept = refused(profile.admit(input, &FULL.with_diagnostic(true)).unwrap());
    assert_eq!((plain.total(), plain.violations().len()), (2, 2));
    assert_eq!(
        (kept.at(), kept.violations(), kept.total()),
        (plain.at(), plain.violations(), plain.total())
    );
    assert_eq!(plain.diagnostic(), None);
    assert_eq!(
        kept.diagnostic().map(Diagnostic::text),
        Some(encoded.as_str())
    );
    let features = FeatureSelection::PROPERTIES.with_rule(RuleId::TAG_PAYLOADS);
    let every = complete(input, features);
    for spans in [0, 1] {
        let request = InspectionRequest::new(Edition::U18)
            .unwrap()
            .features(features)
            .detail(DetailRequest::NONE.occurrences(usize::MAX, spans));
        let Ok(InspectionOutcome::Complete(capped)) = inspect(input, &request, &FULL) else {
            panic!("expected a complete inspection keeping {spans} occurrences");
        };
        assert_eq!(capped.features(), every.features());
        assert_eq!(capped.occurrences().total(), 2);
        assert_eq!(
            capped.occurrences().items(),
            &every.occurrences().items()[..spans]
        );
        assert!(capped.occurrences().is_truncated());
    }

    for (input, limit) in [("é", 0), ("\u{0344}", 3)] {
        assert_eq!(
            edited(input, RuleId::NON_NFC, FULL.with_output_bytes(limit)),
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
            inspected(
                Input::utf8_bytes(text.as_bytes()),
                FeatureSelection::PROPERTIES,
                FULL
            ),
            Ok(InspectionOutcome::Complete(_))
        ));
    }
}
