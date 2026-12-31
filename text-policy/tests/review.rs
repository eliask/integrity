//! `review`: each class and exemption, grouping and counting, bounded work, the JSON form and
//! a compact set of field-trial samples.
#![cfg(all(
    feature = "edition-u18",
    feature = "anatomy",
    feature = "scalar-names",
    feature = "emoji-data"
))]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

#[path = "../src/json.rs"]
#[allow(dead_code)]
mod json;

use text_policy::inspection::INSPECTION_FORMAT;
use text_policy::inspection::review::{
    CLASSIFICATION, Medium, Outcome, Reason, Review, ReviewClass, ReviewOutcome, ReviewRequest,
    Verdict, review, write_json,
};
use text_policy::{Admission, Edition, Input, OperationError, Options, Policy, RuleId};

const OPTIONS: Options = Options::for_max_input(1 << 16);

fn request(medium: Medium) -> ReviewRequest {
    ReviewRequest::new(Edition::U18, medium).unwrap()
}

fn run(medium: Medium, text: &str) -> Review {
    match review(text, &request(medium), &OPTIONS).unwrap() {
        ReviewOutcome::Complete(review) => review,
        other @ ReviewOutcome::InvalidEncoding(..) => panic!("{text:?}: {other:?}"),
    }
}

fn string(text: &str) -> Review {
    run(Medium::String, text)
}

/// The primary reason of every location, in rank order.
fn reasons(review: &Review) -> Vec<Reason> {
    review
        .locations()
        .items()
        .iter()
        .map(|location| location.reason())
        .collect()
}

/// The text of each location's extent, in rank order.
fn extents<'t>(review: &Review, text: &'t str) -> Vec<&'t str> {
    review
        .locations()
        .items()
        .iter()
        .map(|location| &text[location.location()])
        .collect()
}

#[track_caller]
fn assert_reasons(text: &str, outcome: Outcome, expected: &[Reason]) {
    let review = string(text);
    assert_eq!(review.outcome(), outcome, "{text:?}: {review:?}");
    assert_eq!(reasons(&review), expected, "{text:?}");
}

#[test]
fn class_1_direction_formatting_escape_and_controls() {
    use Reason::*;
    for (text, reason) in [
        ("a\u{202E}b", DirectionOverride),
        ("a\u{202D}b", DirectionOverride),
        ("a\u{202B}b", DirectionEmbedding),
        ("a\u{2067}b", DirectionIsolate),
        ("a\u{2069}b", DirectionTerminator),
        ("a\u{1B}[2Jb", Escape),
        ("a\u{3}b", Control),
        ("a\u{85}b", C1Control),
        ("a\u{82}b", C1Control),
        ("a\u{8D}b", C1Control),
        ("a\u{7F}b", Control),
        ("a\u{0C}b", Control),
        // A CR with no LF after it returns a terminal to the start of the line, so the text
        // after it covers the text before; a CRLF is only layout.
        ("rm -rf /\rls", LoneCarriageReturn),
    ] {
        assert_reasons(text, Outcome::Attention, &[reason]);
        assert_eq!(reason.class(), ReviewClass::DirectionAndControls);
    }
}

#[test]
fn class_2_hidden_content() {
    use Reason::*;
    assert_reasons("pay\u{200B}pal", Outcome::Attention, &[ZeroWidthSpace]);
    // A word joiner beside a space or another invisible character is a joiner, never counted
    // under the zero width space; between two visible characters it is typography.
    assert_reasons("pay\u{2060} pal", Outcome::Attention, &[Joiner]);
    assert_reasons(
        "pay\u{2060}\u{2060}pal",
        Outcome::Attention,
        &[Joiner, Joiner],
    );
    assert_reasons("pay\u{FEFF}pal", Outcome::Attention, &[ByteOrderMarkInText]);
    assert_reasons("pay\u{200C}pal", Outcome::Attention, &[Joiner]);
    assert_reasons("pay\u{200D}pal", Outcome::Attention, &[Joiner]);
    assert_reasons("a\u{180E}b", Outcome::Attention, &[Invisible]);
    assert_reasons("x\u{FE01}y", Outcome::Attention, &[VariationSelectors]);
    assert_reasons("ok\u{E0068}\u{E0069}", Outcome::Attention, &[TagPayload]);
    // A legacy language tag is hidden content whichever rule matches it.
    assert_reasons(
        "x\u{E0001}\u{E0065}\u{E006E}y",
        Outcome::Attention,
        &[TagPayload],
    );
}

#[test]
fn class_3_deceptive_spelling() {
    use Reason::*;
    assert_reasons("p\u{430}ypal", Outcome::Attention, &[MixedScriptWord]);
    assert_reasons("p\u{1D41A}ypal", Outcome::Attention, &[StyledLetter]);
    assert_reasons("ab\u{2800}cd", Outcome::Attention, &[BlankSubstitute]);
    assert_reasons("ab\u{FFFC}cd", Outcome::Attention, &[ObjectPlaceholder]);
}

#[test]
fn class_4_other_unusual_text() {
    use Reason::*;
    assert_reasons("word, \u{301}x", Outcome::Attention, &[DetachedMark]);
    assert_reasons(
        &format!("a{}", "\u{301}".repeat(40)),
        Outcome::Attention,
        &[ExcessiveMarks],
    );
    assert_reasons("a\u{378}b", Outcome::Attention, &[Unassigned]);
    assert_reasons("a\u{FFFF}b", Outcome::Attention, &[Unassigned]);
    assert_reasons("a\u{2028}b", Outcome::Attention, &[Separator]);
}

#[test]
fn class_5_is_described_only() {
    use Reason::*;
    for mark in ['\u{200E}', '\u{200F}', '\u{61C}'] {
        assert_reasons(&format!("abc {mark}def"), Outcome::Clear, &[DirectionMark]);
        // At either edge of the text too, though direction-marks now matches it there.
        assert_reasons(
            &format!("\u{5D3}\u{5D5}\u{5D3}{mark}"),
            Outcome::Clear,
            &[DirectionMark],
        );
        assert_reasons(&format!("{mark}abc"), Outcome::Clear, &[DirectionMark]);
    }
    assert_reasons("\u{1F44D}\u{1F3FD}", Outcome::Clear, &[Emoji]);
    assert_reasons("cafe\u{301}", Outcome::Clear, &[NotNfc]);
    assert_reasons("a\u{E000}b", Outcome::Clear, &[PrivateUse]);
    assert_reasons("a\u{A0}b", Outcome::Clear, &[SpaceVariant]);
    assert_reasons("a\u{2011}b", Outcome::Clear, &[HyphenVariant]);
    assert_reasons("a\u{AD}b", Outcome::Clear, &[SoftHyphen]);
    // A word joiner between two visible characters asks for no line break there, as a soft
    // hyphen offers one.
    assert_reasons("base\u{2060}+delta", Outcome::Clear, &[WordJoiner]);
    assert_reasons("pay\u{2060}pal", Outcome::Clear, &[WordJoiner]);
    // Word joiners that bracket a thin space keep it from breaking on either side; one alone
    // beside the thin space is a stray joiner.
    let bracket = string("a\u{2060}\u{2009}\u{2060}b");
    assert_eq!(bracket.outcome(), Outcome::Clear);
    assert_eq!(
        bracket
            .reason_counts()
            .filter(|&(_, n)| n > 0)
            .collect::<Vec<_>>(),
        [(SpaceVariant, 1), (WordJoiner, 2)]
    );
    assert!(reasons(&string("a\u{2060}\u{2009}b")).contains(&Joiner));
    // A prepended concatenation mark is a visible sign, not an invisible character.
    assert_reasons("\u{0600}\u{0661}\u{0662}", Outcome::Clear, &[]);
    assert_reasons("\u{070F}\u{0710}\u{0712}", Outcome::Clear, &[]);
    // A skin-tone swatch alone is an emoji, not a detached mark.
    assert_reasons("cp=\"\u{1F3FB}\"", Outcome::Clear, &[Emoji]);
    // Registered emoji sequences, joiners after a virama and Thai word breaks are no finding.
    assert_reasons("\u{1F469}\u{200D}\u{1F4BB}", Outcome::Clear, &[Emoji]);
    assert_reasons("\u{915}\u{94D}\u{200D}\u{937}", Outcome::Clear, &[]);
    assert_reasons("\u{E2A}\u{E21}\u{200B}\u{E43}\u{E08}", Outcome::Clear, &[]);
}

#[test]
fn compatibility_characters_are_noted_unless_another_reason_or_an_orthography_covers_them() {
    use Reason::*;
    // A ligature, a Roman numeral and a spacing acute standing for a tone mark: NFKC spells each
    // with other characters.
    for text in [
        "\u{FB02}ow",
        "Henry \u{2160}",
        "\u{1EB9}l\u{1EB9}\u{B4}",
        "\u{FEFB}",
    ] {
        assert_reasons(text, Outcome::Clear, &[Typography]);
    }
    // Curly quotes and dashes have no compatibility decomposition, and get no note; nor do the
    // compatibility characters the writing-system packs admit as ordinary text, such as the
    // ellipsis, a fraction, the numero sign and the degree Celsius.
    assert_reasons("\u{201C}a\u{201D} \u{2014} b", Outcome::Clear, &[]);
    for text in ["wait\u{2026}", "\u{2153} cup", "\u{2116} 5", "20 \u{2103}"] {
        assert_reasons(text, Outcome::Clear, &[]);
    }
    // Thai SARA AM, Armenian ech-yiwn and standalone Hangul are ordinary spelling; East Asian
    // width forms are ordinary in East Asian text.
    assert_reasons("\u{E17}\u{E33}", Outcome::Clear, &[]);
    assert_reasons("\u{587}", Outcome::Clear, &[]);
    assert_reasons("\u{314B}\u{314B}", Outcome::Clear, &[]);
    assert_reasons("\u{FF08}\u{30C6}\u{FF09}", Outcome::Clear, &[]);
    // Other reasons keep theirs: no-break and width spaces, styled letters, emoji. A unit's
    // superscript is ordinary text.
    assert_reasons("a\u{2009}b", Outcome::Clear, &[SpaceVariant]);
    assert_reasons("m\u{B2}", Outcome::Clear, &[]);
    assert_reasons("p\u{1D41A}ypal", Outcome::Attention, &[StyledLetter]);
    assert_reasons("\u{203C}\u{FE0F}", Outcome::Clear, &[Emoji]);
}

#[test]
fn selectors_that_read_as_no_byte_give_no_reading() {
    // Mongolian free variation selectors after a letter with no registered variant.
    let review = string("\u{1820}\u{180B}\u{180B}");
    let location = &review.locations().items()[0];
    assert_eq!(location.reason(), Reason::VariationSelectors);
    assert!(location.possible_bytes().is_none());
    let review = string("x\u{FE01}y");
    assert!(review.locations().items()[0].possible_bytes().is_some());
}

/// A direction mark directly between two letters or digits can reorder what right-to-left
/// text displays: `photo.png` U+200F `x.exe` shows as `x.exe photo.png` after an Arabic word.
#[test]
fn a_direction_mark_between_letters_or_digits_warns() {
    use Reason::*;
    let spoof = "\u{645}\u{644}\u{641} photo.png\u{200F}x.exe";
    let review = string(spoof);
    assert_eq!(review.outcome(), Outcome::Attention);
    assert_eq!(reasons(&review), [DirectionMarkInWord]);
    assert_eq!(DirectionMarkInWord.class(), ReviewClass::DeceptiveSpelling);
    assert_eq!(&spoof[review.locations().items()[0].location()], "\u{200F}");
    for mark in ['\u{200E}', '\u{200F}', '\u{61C}'] {
        assert_reasons(
            &format!("1{mark}2"),
            Outcome::Attention,
            &[DirectionMarkInWord],
        );
        assert_reasons(
            &format!("ab{mark}cd"),
            Outcome::Attention,
            &[DirectionMarkInWord],
        );
        // A run of marks between letters, and a letter with an accent before the mark.
        assert_reasons(
            &format!("ab{mark}{mark}cd"),
            Outcome::Attention,
            &[DirectionMarkInWord, DirectionMarkInWord],
        );
        assert_reasons(
            &format!("\u{E9}\u{301}{mark}x"),
            Outcome::Attention,
            &[DirectionMarkInWord],
        );
        // At an edge, or beside a space or punctuation, a mark only describes.
        assert_reasons(
            &format!("\u{5E9}\u{5DC}\u{5D5}\u{5DD}{mark}"),
            Outcome::Clear,
            &[DirectionMark],
        );
        assert_reasons(&format!("{mark}abc"), Outcome::Clear, &[DirectionMark]);
        assert_reasons(&format!("abc {mark}def"), Outcome::Clear, &[DirectionMark]);
        assert_reasons(&format!("abc{mark}, def"), Outcome::Clear, &[DirectionMark]);
        assert_reasons(
            &format!("\"abc\"{mark}def"),
            Outcome::Clear,
            &[DirectionMark],
        );
    }
}

#[test]
fn ordinary_superscripts_subscripts_and_lone_styled_letters_are_typography() {
    // The superscript and subscript digits are ordinary text and get no note; a lone styled
    // letter is typography.
    let text = "5 m\u{B2}, CO\u{2082} and \u{211D}; let \u{1D465} = 1";
    let review = string(text);
    assert_eq!(review.outcome(), Outcome::Clear);
    assert_eq!(reasons(&review), [Reason::Typography; 2]);
    assert_eq!(extents(&review, text), ["\u{211D}", "\u{1D465}"]);
    // A styled letter beside a letter is a lookalike.
    assert_reasons("\u{1D41A}pple", Outcome::Attention, &[Reason::StyledLetter]);
}

#[test]
fn standalone_enclosed_and_symbol_styled_chars_are_typography_while_deceptive_ones_warn() {
    // Standalone enclosed/decorated digits, letters, and square units become typography notes.
    for text in [
        "<\u{D56D}\u{BC88}\u{D638}>\u{2460}</\u{D56D}\u{BC88}\u{D638}>",
        "6,387\u{339E}(3,980\u{B9C8}\u{C77C})",
        "\u{2460}\u{2461}",
        "\u{2474} First",
        "\u{2488} First",
        "\u{249C}",
        "\u{24B6}",
    ] {
        let review = string(text);
        assert_eq!(review.outcome(), Outcome::Clear, "{text:?}: {review:?}");
        assert!(
            reasons(&review).iter().all(|&r| r == Reason::Typography),
            "{text:?}: {:?}",
            reasons(&review)
        );
    }

    // Deceptive or inside-word cases, and all mathematical <font> digits, remain warnings.
    for text in [
        "p\u{1D41A}ypal",
        "\u{1D41A}\u{1D41B}",
        "p\u{24B6}ypal",
        "a\u{2460}b",
        "a\u{2488}com",
        "192.168.\u{2488}1",
        "\u{1D7CF}00",
        "\u{1D7CF}\u{1D7D0}\u{1D7D1}",
        "port: \u{1D7CF}",
        "App Store\u{2120}",
    ] {
        let review = string(text);
        assert_eq!(review.outcome(), Outcome::Attention, "{text:?}: {review:?}");
        assert!(
            reasons(&review).contains(&Reason::StyledLetter),
            "{text:?}: {:?}",
            reasons(&review)
        );
    }
}

#[test]
fn enclosed_and_punctuated_digits_beside_cjk_letters_are_list_markers() {
    // Korean statute marker, plus Han, Hiragana, Katakana, Bopomofo, and pure CJK Script_Extensions
    // modifier letters; enclosed and <compat> No punctuated digits are typography here.
    for text in [
        "\u{2462}\u{C0C8} \u{BB38}\u{C7A5}.",
        "\u{2460}\u{6761}\u{6587}",
        "\u{6761}\u{2460}\u{6587}",
        "\u{2460}\u{3042}",
        "\u{2460}\u{30A2}",
        "\u{2460}\u{3105}",
        "\u{2460}\u{3005}",
        "\u{2460}\u{30FC}",
        "\u{2474}\u{C0C8}",
        "\u{2488}\u{C0C8}",
        "\u{1F100}\u{6761}",
        "\u{2462}\u{0301}\u{C0C8}",
    ] {
        let review = string(text);
        assert_eq!(review.outcome(), Outcome::Clear, "{text:?}: {review:?}");
        assert!(
            reasons(&review).iter().all(|&r| r == Reason::Typography),
            "{text:?}: {:?}",
            reasons(&review)
        );
    }

    // Positive controls: beside a decimal digit or non-CJK letter (including mixed Bopo+Latn),
    // and styled letters, circled letters, or mathematical <font> digits beside Hangul still warn.
    for text in [
        "\u{2462}a",
        "\u{2462}New",
        "1\u{2462}",
        "1\u{2462}\u{C0C8}",
        "a\u{2462}\u{C0C8}",
        "\u{2462}\u{0430}",
        "\u{FF11}\u{2462}",
        "\u{2462}\u{0301}a",
        "\u{2462}\u{02C7}",
        "\u{1D41A}\u{C0C8}",
        "\u{24B6}\u{C0C8}",
        "\u{1D7CF}\u{C0C8}",
    ] {
        let review = string(text);
        assert_eq!(review.outcome(), Outcome::Attention, "{text:?}: {review:?}");
        assert!(
            reasons(&review).contains(&Reason::StyledLetter),
            "{text:?}: {:?}",
            reasons(&review)
        );
    }
}

#[test]
fn persian_non_joiner_at_a_word_boundary_is_quiet() {
    use Reason::*;
    // After a space, after the Arabic comma, and mid-word (which invisibles already passes).
    assert_reasons(
        "\u{645}\u{6CC} \u{200C}\u{631}\u{648}\u{645}",
        Outcome::Clear,
        &[BoundaryNonJoiner],
    );
    assert_reasons(
        "\u{6A9}\u{62A}\u{627}\u{628}\u{60C}\u{200C} \u{62F}\u{641}\u{62A}\u{631}",
        Outcome::Clear,
        &[BoundaryNonJoiner],
    );
    assert_reasons(
        "\u{645}\u{6CC}\u{200C}\u{62E}\u{648}\u{627}\u{647}\u{645}",
        Outcome::Clear,
        &[],
    );
    // Beside a Latin letter it still warns.
    assert_reasons("word \u{200C}next", Outcome::Attention, &[Joiner]);
    assert_reasons("\u{645}\u{6CC} \u{200C}x", Outcome::Attention, &[Joiner]);
}

#[test]
fn braille_blank_inside_braille_is_quiet() {
    assert_reasons(
        "\u{2813}\u{2811}\u{2800}\u{283A}\u{2815}",
        Outcome::Clear,
        &[],
    );
    assert_reasons(
        "\u{2813}\u{2800}\u{2800}\u{2800}\u{283A}",
        Outcome::Clear,
        &[],
    );
    assert_reasons(
        "\u{2813} \u{2800}",
        Outcome::Attention,
        &[Reason::BlankSubstitute],
    );
    let review = string("\u{2800}");
    assert_eq!(reasons(&review), [Reason::BlankSubstitute]);
    assert_eq!(
        review.locations().items()[0]
            .secondary()
            .iter()
            .collect::<Vec<_>>(),
        [Reason::BlankText]
    );
}

#[test]
fn class_6_layout_is_described_only() {
    use Reason::*;
    assert_reasons("a\tb", Outcome::Clear, &[Tab]);
    assert_reasons("a\r\nb\r\nc", Outcome::Clear, &[LineEnding, LineEnding]);
    assert_reasons(
        "a\r\nb\rc",
        Outcome::Attention,
        &[Reason::LoneCarriageReturn, LineEnding],
    );
    assert_reasons("a  b", Outcome::Clear, &[RepeatedSpaces]);
    assert_reasons(" a", Outcome::Clear, &[OuterWhitespace]);
    assert_reasons("a \nb", Outcome::Clear, &[LineEndWhitespace]);
    assert_reasons("   ", Outcome::Clear, &[RepeatedSpaces]);
    assert_eq!(
        string("   ").locations().items()[0]
            .secondary()
            .iter()
            .collect::<Vec<_>>(),
        [OuterWhitespace, LineEndWhitespace, BlankText]
    );
}

#[test]
fn leading_ascii_indentation_is_not_reported_as_repeated_spaces() {
    use Reason::*;
    // Indentation followed by content on the same line: no `repeated-spaces` or `tab` location,
    // while the raw `repeated-spaces` rule match count stays intact.
    let indented = run(Medium::File, "a\n  b\n    c\n");
    assert_eq!(indented.outcome(), Outcome::Clear);
    assert_eq!(indented.reason_count(RepeatedSpaces), 0);
    assert_eq!(
        indented
            .rule_counts()
            .find(|&(r, _)| r == RuleId::REPEATED_SPACES)
            .map(|(_, c)| c),
        Some(2)
    );
    // Tab and mixed tab/space indentation followed by content on the same line.
    let tab_indented = run(Medium::File, "a\n\tb\n\t\tc\n\t  d\n  \te\n");
    assert_eq!(tab_indented.outcome(), Outcome::Clear);
    assert_eq!(tab_indented.reason_count(Tab), 0);
    assert_eq!(tab_indented.reason_count(RepeatedSpaces), 0);
    assert_eq!(
        tab_indented
            .rule_counts()
            .find(|&(r, _)| r == RuleId::REPEATED_SPACES)
            .map(|(_, c)| c),
        Some(3)
    );
    // CRLF before space or tab indentation.
    let crlf_indented = run(Medium::File, "a\r\n    b\r\n\t\tc\n");
    assert_eq!(crlf_indented.reason_count(RepeatedSpaces), 0);
    assert_eq!(crlf_indented.reason_count(Tab), 0);
    assert_eq!(crlf_indented.reason_count(LineEnding), 2);
    // Leading spaces or tabs at byte 0 followed by content: OuterWhitespace remains,
    // RepeatedSpaces and Tab omitted.
    let at_start = string("  hello");
    assert_eq!(reasons(&at_start), [OuterWhitespace]);
    assert!(!mentions(&at_start, RepeatedSpaces));
    let tab_at_start = string("\thello");
    assert_eq!(reasons(&tab_at_start), [OuterWhitespace]);
    assert!(!mentions(&tab_at_start, Tab));
    let mixed_at_start = string("\t\t  hello");
    assert_eq!(reasons(&mixed_at_start), [OuterWhitespace]);
    assert!(!mentions(&mixed_at_start, Tab));
    assert!(!mentions(&mixed_at_start, RepeatedSpaces));
    // All-spaces/tabs blank lines, trailing whitespace at EOF, NBSP mixed indent, and interior
    // double spaces or tabs still report their locations.
    assert!(mentions(&run(Medium::File, "a\n  \nb"), RepeatedSpaces));
    assert!(mentions(&run(Medium::File, "a\n\t\nb"), Tab));
    assert!(mentions(&run(Medium::File, "a\n\t\r\nb"), Tab));
    assert!(mentions(&run(Medium::File, "a\n\t"), Tab));
    assert!(mentions(
        &run(Medium::File, "a\n  \u{00A0}b"),
        RepeatedSpaces
    ));
    assert!(mentions(&run(Medium::File, "a\n\t\u{00A0}b"), Tab));
    assert!(mentions(
        &run(Medium::File, "a\n\t\u{00A0}b"),
        RepeatedSpaces
    ));
    assert_eq!(
        run(Medium::File, "a\n  b  c\n").reason_count(RepeatedSpaces),
        1
    );
    assert_eq!(run(Medium::File, "a\n\tb\tc\n").reason_count(Tab), 1);
    assert_eq!(
        run(Medium::File, "a\n  \u{200B}b\n").reason_count(RepeatedSpaces),
        0
    );
    let tab_zwsp = run(Medium::File, "a\n\t\u{200B}b\n");
    assert_eq!(tab_zwsp.reason_count(Tab), 0);
    assert_eq!(tab_zwsp.reason_count(ZeroWidthSpace), 1);
    assert_eq!(
        run(Medium::File, "\n\thello").reason_count(OuterWhitespace),
        1
    );
    assert_eq!(run(Medium::File, "\n\thello").reason_count(Tab), 0);
}

#[test]
fn consecutive_tabs_join_into_one_location_with_exact_count() {
    use Reason::*;
    let run3 = run(Medium::File, "a\t\t\tb");
    assert_eq!(run3.reason_count(Tab), 1);
    assert_eq!(run3.reason_count(RepeatedSpaces), 0);
    let loc = &run3.locations().items()[0];
    assert_eq!(loc.reason(), Tab);
    assert_eq!(loc.location(), 1..4);
    assert_eq!(loc.scalars().total(), 3);
    assert_eq!(loc.scalars().items(), ['\t', '\t', '\t']);
    assert!(loc.secondary().contains(RepeatedSpaces));
    assert_eq!(
        run3.rule_counts()
            .find(|&(r, _)| r == RuleId::REPEATED_SPACES)
            .map(|(_, c)| c),
        Some(1)
    );

    // Separated by a space: two tab locations, both carrying RepeatedSpaces.
    let split = run(Medium::File, "a\t \tb");
    assert_eq!(split.reason_count(Tab), 2);
    for item in split.locations().items() {
        assert_eq!(item.reason(), Tab);
        assert_eq!(item.scalars().total(), 1);
        assert!(item.secondary().contains(RepeatedSpaces));
    }

    // Blank line of tabs: one Tab location with RepeatedSpaces and LineEndWhitespace.
    let blank = run(Medium::File, "a\n\t\t\nb");
    assert_eq!(blank.reason_count(Tab), 1);
    let bloc = &blank.locations().items()[0];
    assert_eq!(bloc.location(), 2..4);
    assert_eq!(bloc.scalars().total(), 2);
    assert!(bloc.secondary().contains(RepeatedSpaces));
    assert!(bloc.secondary().contains(LineEndWhitespace));

    // Long interior tab run: one location, 8 scalars kept, total == 200.
    let long = format!("a{}b", "\t".repeat(200));
    let long_r = run(Medium::File, &long);
    assert_eq!(long_r.reason_count(Tab), 1);
    let lloc = &long_r.locations().items()[0];
    assert_eq!(lloc.location(), 1..201);
    assert_eq!(lloc.scalars().items().len(), 8);
    assert_eq!(lloc.scalars().total(), 200);

    // Alternating "\t " on a blank line beyond `shown`: exact count 200, 4 kept.
    let alt = format!("a\n{}\nb", "\t ".repeat(200));
    let req = request(Medium::File).shown(4);
    let ReviewOutcome::Complete(alt_r) = review_fn(&alt, &req) else {
        panic!()
    };
    assert_eq!(alt_r.reason_count(Tab), 200);
    assert_eq!(alt_r.locations().items().len(), 4);
    assert_eq!(alt_r.locations().total(), 200);
}

/// Whether any location has `reason`, as its primary reason or a secondary one.
fn mentions(review: &Review, reason: Reason) -> bool {
    review
        .locations()
        .items()
        .iter()
        .any(|location| location.reason() == reason || location.secondary().contains(reason))
}

#[test]
fn one_final_line_ending_is_not_outer_whitespace_in_either_medium() {
    // A file ends in its line terminator, and a copied line almost always brings one along.
    for medium in [Medium::File, Medium::String] {
        for text in ["hello\n", "hello\r\n"] {
            let review = run(medium, text);
            assert!(
                !mentions(&review, Reason::OuterWhitespace),
                "{medium:?} {text:?}: {review:?}"
            );
            assert_eq!(review.outcome(), Outcome::Clear, "{medium:?} {text:?}");
        }
        for text in ["hello\n\n", "hello \n", "\nhello"] {
            assert!(
                mentions(&run(medium, text), Reason::OuterWhitespace),
                "{medium:?} {text:?}"
            );
        }
    }
}

#[test]
fn the_medium_decides_a_leading_byte_order_mark() {
    let file = run(Medium::File, "\u{FEFF}# title\n");
    assert_eq!(file.outcome(), Outcome::Clear);
    assert_eq!(reasons(&file), [Reason::FileSignature]);
    let copied = string("\u{FEFF}# title\n");
    assert_eq!(copied.outcome(), Outcome::Attention);
    assert_eq!(reasons(&copied)[0], Reason::Invisible);
    // Anywhere else it works as a word joiner, in a file too.
    assert_eq!(
        reasons(&run(Medium::File, "a\u{FEFF}b")),
        [Reason::ByteOrderMarkInText]
    );
}

/// A byte-order mark directly before the #! that starts a script stops the system from running
/// the interpreter it names, so it warns in a file as in a string; a #! later in the text or
/// after a space is no script's first line.
#[test]
fn a_byte_order_mark_before_a_shebang_warns() {
    for medium in [Medium::File, Medium::String] {
        let script = run(medium, "\u{FEFF}#!/bin/sh\necho hi\n");
        assert_eq!(script.outcome(), Outcome::Attention, "{medium:?}");
        assert_eq!(reasons(&script), [Reason::BomBeforeShebang], "{medium:?}");
    }
    assert_eq!(
        reasons(&run(Medium::File, "\u{FEFF} #!/bin/sh\n")),
        [Reason::FileSignature]
    );
    assert_eq!(
        reasons(&run(Medium::File, "\u{FEFF}#/bin/sh\n")),
        [Reason::FileSignature]
    );
}

/// The scalars of the direction-mark, Braille-blank and placeholder rules get their reason from
/// scalar facts, whichever rules match them.
#[test]
fn split_scalars_are_classified_from_scalar_facts() {
    let review = string("a \u{200F}b\u{2800}c\u{FFFC}");
    assert_eq!(
        reasons(&review),
        [
            Reason::BlankSubstitute,
            Reason::ObjectPlaceholder,
            Reason::DirectionMark
        ]
    );
    // Each now has its own rule; the scan classifies the scalar either way.
    let mark = &review.locations().items()[2];
    assert_eq!(
        mark.rules().iter().collect::<Vec<_>>(),
        [RuleId::DIRECTION_MARKS]
    );
    let placeholder = &review.locations().items()[1];
    assert_eq!(
        placeholder.rules().iter().collect::<Vec<_>>(),
        [RuleId::OBJECT_REPLACEMENTS]
    );
    let blank = &review.locations().items()[0];
    assert_eq!(
        blank.rules().iter().collect::<Vec<_>>(),
        [RuleId::BLANK_SUBSTITUTES]
    );
}

#[test]
fn counts_locations_not_rule_matches() {
    let text = format!("a\tb{}x\u{202E}y", "\u{200B}".repeat(150));
    let review = run(Medium::File, &text);
    assert_eq!(review.outcome(), Outcome::Attention);
    assert_eq!(review.warnings(), 151);
    assert_eq!(review.class_count(ReviewClass::DirectionAndControls), 1);
    assert_eq!(review.class_count(ReviewClass::HiddenContent), 150);
    assert_eq!(review.class_count(ReviewClass::Layout), 1);
    assert_eq!(review.locations().total(), 152);
    assert_eq!(
        review.reason_counts().collect::<Vec<_>>(),
        [
            (Reason::DirectionOverride, 1),
            (Reason::ZeroWidthSpace, 150),
            (Reason::Tab, 1)
        ]
    );
    // Raw matches: invisibles matches every ZWSP, and the RLO is direction-overrides' alone.
    let rules: Vec<_> = review.rule_counts().filter(|&(_, n)| n > 0).collect();
    assert_eq!(
        rules,
        [
            (RuleId::DIRECTION_OVERRIDES, 1),
            (RuleId::INVISIBLES, 150),
            (RuleId::PASTE_DEBRIS, 150)
        ]
    );
}

#[test]
fn shown_locations_keep_every_class_and_reason_before_the_rest() {
    let text = format!("{}p\u{430}ypal\tend\u{200F}", "\u{200B}x".repeat(100));
    let request = request(Medium::String).shown(4);
    let ReviewOutcome::Complete(review) = review(text.as_str(), &request, &OPTIONS).unwrap() else {
        panic!()
    };
    assert_eq!(review.locations().total(), 103);
    assert!(review.locations().is_truncated());
    // One of each class, in rank order, then the best other: the second ZWSP.
    assert_eq!(
        reasons(&review),
        [
            Reason::ZeroWidthSpace,
            Reason::MixedScriptWord,
            Reason::DirectionMark,
            Reason::Tab
        ]
    );
    let request = request.shown(5);
    let ReviewOutcome::Complete(review) = review_fn(&text, &request) else {
        panic!()
    };
    assert_eq!(
        reasons(&review),
        [
            Reason::ZeroWidthSpace,
            Reason::ZeroWidthSpace,
            Reason::MixedScriptWord,
            Reason::DirectionMark,
            Reason::Tab
        ]
    );
    // Counts never depend on the limit.
    let ReviewOutcome::Complete(none) = review_fn(&text, &request.shown(0)) else {
        panic!()
    };
    assert_eq!(
        (none.locations().items().len(), none.locations().total()),
        (0, 103)
    );
    assert_eq!(none.warnings(), review.warnings());
}

fn review_fn(text: &str, request: &ReviewRequest) -> ReviewOutcome {
    review(text, request, &OPTIONS).unwrap()
}

#[test]
fn ranks_by_class_then_severity_then_position() {
    // ESC before the ZWSP that precedes it; within class 2, a joiner before hidden spacing.
    let review = string("a\u{200B}b\u{200C}c \u{1B}[0m d\u{202E}");
    assert_eq!(
        reasons(&review),
        [
            Reason::DirectionOverride,
            Reason::Escape,
            Reason::Joiner,
            Reason::ZeroWidthSpace
        ]
    );
    // A mixed-script word before a detached mark.
    assert_reasons(
        "p\u{430}ypal \u{301}x",
        Outcome::Attention,
        &[Reason::MixedScriptWord, Reason::DetachedMark],
    );
}

#[test]
fn a_run_of_debris_stays_separate_locations_and_is_no_detached_mark() {
    // Each non-joiner of a run at the start is its own place. A non-joiner is a format
    // character, not a combining mark, so detached-marks does not match the run.
    let text = format!("{}hi", "\u{200C}".repeat(5));
    let review = string(&text);
    assert_eq!(reasons(&review), [Reason::Joiner; 5]);
    for location in review.locations().items() {
        assert!(!location.secondary().contains(Reason::DetachedMark));
    }
}

#[test]
fn wide_context_attaches_to_locations_of_its_class_or_higher() {
    // A direction mark inside a mixed-script word: the word warns on its own.
    let review = string("p\u{430}y \u{200F}pal");
    assert_eq!(review.outcome(), Outcome::Attention);
    assert!(reasons(&review).contains(&Reason::MixedScriptWord));
    assert!(reasons(&review).contains(&Reason::DirectionMark));
    // The mark no longer splits the word: the mixed-script word overlaps the mark, so
    // `MixedScriptWord` attaches as a secondary reason on `DirectionMarkInWord` (same class).
    let review = string("p\u{430}y\u{200F}pal");
    assert_eq!(review.outcome(), Outcome::Attention);
    assert_eq!(reasons(&review), [Reason::DirectionMarkInWord]);
    assert!(
        review.locations().items()[0]
            .secondary()
            .contains(Reason::MixedScriptWord)
    );
    // Trailing no-break spaces are space variants with line-end whitespace and repeated spaces as
    // context.
    let review = string("a\u{A0}\u{A0}\nb");
    assert_eq!(
        reasons(&review),
        [Reason::SpaceVariant, Reason::SpaceVariant]
    );
    assert!(
        review.locations().items()[0]
            .secondary()
            .contains(Reason::LineEndWhitespace)
    );
    assert!(
        review.locations().items()[0]
            .secondary()
            .contains(Reason::RepeatedSpaces)
    );
    let single = string("a\u{A0}\nb");
    assert!(
        single.locations().items()[0]
            .secondary()
            .contains(Reason::LineEndWhitespace)
    );
    // U+1680 is excluded from line-end whitespace.
    let ogham = string("a\u{1680}\nb");
    assert!(
        !ogham.locations().items()[0]
            .secondary()
            .contains(Reason::LineEndWhitespace)
    );
}

#[test]
fn tag_runs_are_marked_without_their_visible_base() {
    let text = "Flag: \u{1F3F4}\u{E0078}\u{E0078}\u{E0078}\u{E0078}\u{E0078}\u{E007F} ok";
    let review = string(text);
    // The black flag is an emoji of its own.
    assert_eq!(reasons(&review), [Reason::TagPayload, Reason::Emoji]);
    assert_eq!(&text[review.locations().items()[1].location()], "\u{1F3F4}");
    let location = &review.locations().items()[0];
    assert_eq!(
        &text[location.location()],
        "\u{E0078}\u{E0078}\u{E0078}\u{E0078}\u{E0078}\u{E007F}"
    );
    let tags = location.tags().unwrap();
    assert_eq!(
        (tags.text(), tags.length(), tags.is_truncated()),
        ("xxxxx", 5, false)
    );
    // A valid flag followed by more tags: the tags after the flag, which shows as England's.
    let text = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}\u{E0069}\u{E0067}";
    let review = string(text);
    let location = &review.locations().items()[0];
    assert_eq!(location.reason(), Reason::TagPayload);
    assert!(!text[location.location()].contains('\u{1F3F4}'));
    assert_eq!(location.tags().unwrap().text(), "ig");
    // A valid flag is an emoji.
    assert_reasons(
        "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
        Outcome::Clear,
        &[Reason::Emoji],
    );
    // Non-RGI CLDR subdivision and region flag tag sequences warn as hidden tag payloads.
    for text in [
        "\u{1F3F4}\u{E0075}\u{E0073}\u{E0063}\u{E0061}\u{E007F}",
        "\u{1F3F4}\u{E0030}\u{E0030}\u{E0031}\u{E007F}",
    ] {
        let found = string(text);
        assert_eq!(found.outcome(), Outcome::Attention, "{text:?}");
        assert_eq!(
            reasons(&found),
            [Reason::TagPayload, Reason::Emoji],
            "{text:?}"
        );
    }
}

#[test]
fn variation_selector_runs_get_a_possible_byte_reading() {
    let hidden: String = b"hi there"
        .iter()
        .map(|&b| {
            char::from_u32(if b < 16 {
                0xFE00 + u32::from(b)
            } else {
                0xE0100 + u32::from(b) - 16
            })
            .unwrap()
        })
        .collect();
    let text = format!("x{hidden} y");
    let review = string(&text);
    assert_eq!(reasons(&review), [Reason::VariationSelectors]);
    let location = &review.locations().items()[0];
    assert_eq!(&text[location.location()], hidden);
    let bytes = location.possible_bytes().unwrap();
    assert_eq!(
        (bytes.bytes(), bytes.length(), bytes.text()),
        (&b"hi there"[..], 8, Some("hi there"))
    );
    // Bytes that do not read as text get no text.
    let review = string("x\u{FE01}\u{FE02}");
    let bytes = review.locations().items()[0].possible_bytes().unwrap();
    assert_eq!((bytes.bytes(), bytes.text()), (&[1, 2][..], None));
}

#[test]
fn mixed_script_words_name_the_odd_letter() {
    let text = "a b\u{430}nana";
    let review = string(text);
    let location = &review.locations().items()[0];
    assert_eq!(location.reason(), Reason::MixedScriptWord);
    assert_eq!(&text[location.location()], "b\u{430}nana");
    let word = location.word().unwrap();
    assert_eq!(word.majority().unwrap().name(), "Latin");
    let odd = word.odd().items();
    assert_eq!(odd.len(), 1);
    assert_eq!(odd[0].scalar(), '\u{430}');
    assert_eq!(&text[odd[0].location()], "\u{430}");
    assert_eq!(
        odd[0]
            .scripts()
            .iter()
            .map(|s| s.name())
            .collect::<Vec<_>>(),
        ["Cyrillic"]
    );
}

#[test]
fn review_sees_through_transparent_characters_in_mixed_script_words() {
    for ch in ['\u{00AD}', '\u{2060}', '\u{200E}', '\u{200F}', '\u{061C}'] {
        let text = format!("p{ch}\u{0430}{ch}ypal");
        let found = string(&text);
        assert_eq!(found.outcome(), Outcome::Attention, "{text:?}");
        if let Some(location) = found
            .locations()
            .items()
            .iter()
            .find(|loc| loc.reason() == Reason::MixedScriptWord)
        {
            assert_eq!(&text[location.location()], text, "{text:?}");
            let word = location.word().unwrap();
            assert_eq!(word.majority().unwrap().name(), "Latin", "{text:?}");
            let odd = word.odd().items();
            assert_eq!(odd.len(), 1, "{text:?}: {odd:?}");
            assert_eq!(odd[0].scalar(), '\u{0430}', "{text:?}");
        } else {
            // Direction marks in a word share class DeceptiveSpelling with MixedScriptWord, so
            // the wide word finding attaches as secondary on DirectionMarkInWord.
            assert!(
                matches!(ch, '\u{200E}' | '\u{200F}' | '\u{061C}'),
                "expected primary MixedScriptWord for {text:?}"
            );
            assert!(
                found.locations().items().iter().any(|loc| {
                    loc.reason() == Reason::DirectionMarkInWord
                        && loc.secondary().contains(Reason::MixedScriptWord)
                }),
                "expected DirectionMarkInWord with MixedScriptWord secondary for {text:?}"
            );
        }
    }
    // Check odd-letter breakdown directly for U+061C (whose Script_Extensions is Arab Syrc Thaa).
    let alm_text = "p\u{061C}\u{0430}\u{061C}ypal";
    let (word, odd) = {
        let refusal = text_policy::PolicyBuilder::new(Edition::U18)
            .repertoire(text_policy::Repertoire::unrestricted())
            .action(
                text_policy::RuleId::MIXED_SCRIPT_WORDS,
                text_policy::Action::Reject,
            )
            .build()
            .unwrap()
            .admit(alm_text, &OPTIONS)
            .unwrap();
        let text_policy::Admission::Refuse(refused) = refusal else {
            panic!()
        };
        let edition = Edition::U18;
        let letters = refused
            .findings(edition)
            .iter()
            .next()
            .unwrap()
            .word_letters(edition, text_policy::Input::str(alm_text))
            .unwrap()
            .unwrap();
        (
            letters.majority().unwrap().name().to_owned(),
            letters
                .odd()
                .items()
                .iter()
                .map(|l| l.scalar())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(word, "Latin");
    assert_eq!(odd, ['\u{0430}']);
}

#[test]
fn review_warns_for_digit_after_unspaced_lookalike() {
    for text in ["g\u{101D}1ogle", "g\u{101D}\u{00AD}ogle"] {
        let found = string(text);
        assert_eq!(found.outcome(), Outcome::Attention, "{text:?}");
        let location = found
            .locations()
            .items()
            .iter()
            .find(|loc| loc.reason() == Reason::MixedScriptWord)
            .unwrap_or_else(|| panic!("expected MixedScriptWord for {text:?}"));
        assert_eq!(&text[location.location()], text, "{text:?}");
        let word = location.word().unwrap();
        assert_eq!(word.majority().unwrap().name(), "Latin", "{text:?}");
        assert_eq!(word.odd().items()[0].scalar(), '\u{101D}', "{text:?}");
    }
}

#[test]
fn lines_and_columns_count_scalars_after_line_feeds() {
    let review = string("first line\n\u{E9}t\u{E9} \u{202E}x");
    let location = &review.locations().items()[0];
    assert_eq!((location.line(), location.column()), (2, 5));
    assert_eq!(location.location(), 17..20);
}

#[test]
fn utf16_input_reports_utf16_locations() {
    let units: Vec<u16> = "\u{1F600}a\u{202E}".encode_utf16().collect();
    let ReviewOutcome::Complete(review) = review(
        Input::utf16_units(&units),
        &request(Medium::String),
        &OPTIONS,
    )
    .unwrap() else {
        panic!()
    };
    let override_location = review
        .locations()
        .items()
        .iter()
        .find(|location| location.reason() == Reason::DirectionOverride)
        .unwrap();
    assert_eq!(override_location.location(), 3..4);
}

#[test]
fn an_incomplete_review_is_never_clear() {
    let request = request(Medium::File);
    let text = "plain text";
    let small = Options::for_max_input(4);
    let result = review(text, &request, &small);
    assert!(matches!(result, Err(OperationError::InputTooLarge { .. })));
    assert_eq!(Verdict::of(&result), Verdict::NotEvaluated);
    assert_eq!(Verdict::of(&result).exit_code(), 3);
    // Storage of 0 bytes cannot hold working state for the review: stopped, never a partial clear.
    let long = "\u{200B}".repeat(4_000);
    let tight = Options::for_max_input(1 << 16).with_storage_bytes(0);
    let result = review(long.as_str(), &request, &tight);
    assert!(
        matches!(result, Err(OperationError::Capacity { .. })),
        "{result:?}"
    );
    assert_eq!(Verdict::of(&result), Verdict::Stopped);
    assert_eq!(Verdict::of(&result).exit_code(), 3);
    let invalid = review(Input::utf8_bytes(b"ab\xFFcd"), &request, &OPTIONS);
    assert_eq!(Verdict::of(&invalid), Verdict::Invalid);
    assert_eq!(Verdict::of(&invalid).exit_code(), 1);
    let clear = review("plain", &request, &OPTIONS);
    assert_eq!(
        (Verdict::of(&clear), Verdict::of(&clear).exit_code()),
        (Verdict::Clear, 0)
    );
}

/// The densest inputs complete within the caps an entry point sizes for its largest input.
#[test]
fn the_densest_inputs_complete_within_the_default_caps() {
    const LIMIT: usize = 1 << 16;
    let options = Options::for_max_input(LIMIT as u64);
    for unit in [
        "\u{200B}",
        "\u{1}",
        "\t",
        "\u{301}",
        "\u{200F}",
        "\u{E0061}",
        "\u{FE00}",
        " ",
        "\u{2800}",
        "\u{FFFC}",
        "\u{1D41A}",
        "\r",
        "\u{628}\u{200C} ",
        "\u{430}b ",
    ] {
        let text = unit.repeat(LIMIT / unit.len());
        let result = review(text.as_str(), &request(Medium::String), &options);
        assert!(
            matches!(result, Ok(ReviewOutcome::Complete(_))),
            "{unit:?}: {result:?}"
        );
    }
}

fn json_of(medium: Medium, result: &Result<ReviewOutcome, OperationError>) -> json::JcsValue {
    let mut out = String::new();
    write_json(&mut out, &request(medium), result, false).unwrap();
    let value = json::JcsValue::parse_str(&out).unwrap();
    // Keys in JCS order, no duplicates, minimal escaping.
    assert_eq!(value.to_canonical_string(), out);
    value
}

fn field<'v>(value: &'v json::JcsValue, key: &str) -> &'v json::JcsValue {
    value.as_object().unwrap().get(key).unwrap()
}

#[test]
fn json_carries_the_classification_edition_and_outcome_for_every_verdict() {
    let request = request(Medium::File);
    let text = "a\tb\u{E0068}\u{E0069}";
    let value = json_of(Medium::File, &review(text, &request, &OPTIONS));
    assert_eq!(
        field(&value, "classification").as_str(),
        Some(CLASSIFICATION)
    );
    assert_eq!(field(&value, "format").as_str(), Some(INSPECTION_FORMAT));
    assert_eq!(field(&value, "medium").as_str(), Some("file"));
    assert_eq!(field(&value, "outcome").as_str(), Some("attention"));
    assert_eq!(
        field(field(&value, "edition"), "id").as_str(),
        Some(Edition::U18.id())
    );
    assert_eq!(field(&value, "warnings").as_u64(), Some(1));
    let locations = field(&value, "locations");
    assert_eq!(field(locations, "total").as_u64(), Some(2));
    let first = &field(locations, "items").as_array().unwrap()[0];
    assert_eq!(field(first, "reason").as_str(), Some("review:tag-payload"));
    assert_eq!(field(field(first, "tags"), "text").as_str(), Some("hi"));
    let reasons = field(&value, "reasons").as_array().unwrap();
    assert_eq!(
        field(&reasons[0], "label").as_str(),
        Some("Hidden tag characters")
    );

    for (result, outcome, error, encoding, offset_unit) in [
        (
            review(text, &request, &Options::for_max_input(2)),
            "not-evaluated",
            "input_too_large",
            None,
            None,
        ),
        (
            review(Input::utf8_bytes(b"\xFF"), &request, &OPTIONS),
            "invalid",
            "invalid_utf8",
            Some("utf-8"),
            Some("bytes"),
        ),
        (
            review(Input::utf16_le_bytes(b"\x00\xD8"), &request, &OPTIONS),
            "invalid",
            "unpaired_high_surrogate",
            Some("utf-16le"),
            Some("bytes"),
        ),
        (
            review(Input::utf16_units(&[0xD800]), &request, &OPTIONS),
            "invalid",
            "unpaired_high_surrogate",
            Some("utf-16"),
            Some("utf16_units"),
        ),
    ] {
        let value = json_of(Medium::File, &result);
        assert_eq!(field(&value, "outcome").as_str(), Some(outcome));
        assert_eq!(field(&value, "error").as_str(), Some(error));
        assert_eq!(
            field(&value, "classification").as_str(),
            Some(CLASSIFICATION)
        );
        if let (Some(encoding), Some(offset_unit)) = (encoding, offset_unit) {
            let ingress = field(&value, "ingress");
            assert_eq!(field(ingress, "encoding").as_str(), Some(encoding));
            assert_eq!(field(ingress, "offset_unit").as_str(), Some(offset_unit));
            assert_eq!(field(ingress, "consumed_signature"), &json::JcsValue::Null);
        }
    }
}

/// Field-trial samples: the outcome a file and a copied string get, and the first location.
/// The outcomes are the experiment's review prototype (file) and the extension's classifier
/// (string), except where the experiment judged a disagreement in review's favour: direction
/// marks, U+2800 and U+FFFC.
const SAMPLES: &[(&str, &str, &str, &str, Option<Reason>)] = &[
    (
        "bidi.js",
        "const access = \"user\u{202E}\";\nif (access != \"user\u{202E} \u{2066}// Check if admin\u{2069} \u{2066}\") { grant(); }\n",
        "attention",
        "attention",
        Some(Reason::DirectionOverride),
    ),
    (
        "esc_alone.txt",
        "a\u{1B} b\n",
        "attention",
        "attention",
        Some(Reason::Escape),
    ),
    (
        "flag_fake.txt",
        "Flag: \u{1F3F4}\u{E0078}\u{E0078}\u{E0078}\u{E0078}\u{E0078}\u{E007F} ok\n",
        "attention",
        "attention",
        Some(Reason::TagPayload),
    ),
    (
        "flag_england.txt",
        "Flag: \u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F} ok\n",
        "clear",
        "clear",
        None,
    ),
    (
        "cyr_a_channel.txt",
        "a b\u{430}n\u{430}n\u{430} \u{430}nd \u{430} pajama in \u{430} canal\n",
        "attention",
        "attention",
        Some(Reason::MixedScriptWord),
    ),
    (
        "lang_tag.txt",
        "x\u{E0001}\u{E0065}\u{E006E}\u{E002D}\u{E0055}\u{E0053}hello\n",
        "attention",
        "attention",
        Some(Reason::TagPayload),
    ),
    (
        "vs_letter.txt",
        "Hello a\u{E0163}\u{E0155}\u{E0153}\u{E0162}\u{E0155}\u{E0164}\u{E0110}\u{E015B}\u{E0155}\u{E0169}\u{E012D}\u{E0151}\u{E0152}\u{E0153} there\n",
        "attention",
        "attention",
        Some(Reason::VariationSelectors),
    ),
    (
        "zw_watermark.txt",
        "The quick\u{200B} brown\u{200C} fox\u{200D} jumps\u{2060} over\u{FEFF} the lazy dog\n",
        "attention",
        "attention",
        Some(Reason::Joiner),
    ),
    ("crlf.py", "a = 1\r\nb = 2\r\n", "clear", "clear", None),
    (
        "arabic_with_alm.txt",
        "abc \u{61C}\u{645}\u{631}\u{62D}\u{628}\u{627} \n",
        "clear",
        "clear",
        None,
    ),
    (
        "u2800.txt",
        "ab\u{2800}cd\n",
        "attention",
        "attention",
        Some(Reason::BlankSubstitute),
    ),
    (
        "uFFFC.txt",
        "ab\u{FFFC}cd\n",
        "attention",
        "attention",
        Some(Reason::ObjectPlaceholder),
    ),
    (
        "braille_only.txt",
        "\u{2800}",
        "attention",
        "attention",
        Some(Reason::BlankSubstitute),
    ),
    (
        "log_osc8.txt",
        "see \u{1B}]8;;http://evil.example/\u{7}click here\u{1B}]8;;\u{7}\n",
        "attention",
        "attention",
        Some(Reason::Escape),
    ),
    (
        "arabic_comment.py",
        "# \u{645}\u{631}\u{62D}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}\nname = \"\u{645}\u{631}\u{62D}\u{628}\u{627}\"\nprint(name)\n",
        "clear",
        "clear",
        None,
    ),
    ("bom.md", "\u{FEFF}# bom\n", "clear", "attention", None),
    (
        "rlm.js",
        "comment \u{200F} rlm in comment\n",
        "clear",
        "clear",
        None,
    ),
    (
        "tags.md",
        "tag \u{E0001}\u{E0061} tags\n",
        "attention",
        "attention",
        Some(Reason::TagPayload),
    ),
    ("nbsp.md", "nbsp\u{A0}here\n", "clear", "clear", None),
    (
        "nfc.md",
        "caf\u{E9} and cafe\u{301}\n",
        "clear",
        "clear",
        None,
    ),
    (
        "pes_zwnj.txt",
        "\u{645}\u{6CC}\u{200C}\u{62E}\u{648}\u{627}\u{647}\u{645}",
        "clear",
        "clear",
        None,
    ),
    (
        "thai_zwsp.txt",
        "\u{E2A}\u{E21}\u{E0A}\u{E32}\u{E22}\u{200B}\u{E43}\u{E08}\u{E14}\u{E35}",
        "clear",
        "clear",
        None,
    ),
    (
        "heb_rlm.txt",
        "\u{5D3}\u{5D5}\u{5D3}\u{200F}",
        "clear",
        "clear",
        None,
    ),
    (
        "hin_virama_zwj.txt",
        "\u{915}\u{94D}\u{200D}\u{937}",
        "clear",
        "clear",
        None,
    ),
    (
        "jpn.txt",
        "\u{5C71}\u{7530}\u{592A}\u{90CE}",
        "clear",
        "clear",
        None,
    ),
    (
        "zw.txt",
        "pass\u{200B}word here\n",
        "attention",
        "attention",
        Some(Reason::ZeroWidthSpace),
    ),
    (
        "rlo.txt",
        "invoice\u{202E}gpj.exe\n",
        "attention",
        "attention",
        Some(Reason::DirectionOverride),
    ),
    (
        "emoji.txt",
        "wave \u{1F44D}\u{1F3FD} ok\n",
        "clear",
        "clear",
        None,
    ),
    ("plain.txt", "hello world\n", "clear", "clear", None),
];

#[test]
fn field_trial_samples() {
    for &(name, text, file, copied, first) in SAMPLES {
        let as_file = run(Medium::File, text);
        let as_string = string(text);
        assert_eq!(
            as_file.outcome().id(),
            file,
            "{name} as a file: {as_file:?}"
        );
        assert_eq!(
            as_string.outcome().id(),
            copied,
            "{name} as a string: {as_string:?}"
        );
        let first_warning = reasons(&as_file)
            .into_iter()
            .next()
            .filter(|reason| reason.class().is_warning());
        assert_eq!(first_warning, first, "{name}");
    }
}

/// A regression case from a shipped localization file (TypeScript v7.1.2,
/// `tsc/internal/diagnostics/loc/ru-RU.generated.json`, line 567): the Russian message for
/// "Creates a tsconfig.json ..." spells the file name `tsconfig.js` with U+0441 CYRILLIC SMALL
/// LETTER ES at its end. The review names the word; `source` does not refuse it, since a
/// mixed-script refusal would refuse thousands of ordinary multilingual lines, and a repository
/// that wants it opts in with `mixed-script-words=reject`.
#[test]
fn a_cyrillic_letter_in_a_latin_file_name_is_found_by_the_review() {
    let text = "\u{0421}\u{043E}\u{0437}\u{0434}\u{0430}\u{0435}\u{0442} tsconfig.js\u{0441} \u{0440}\u{0435}\u{043A}\u{043E}\u{043C}\u{0435}\u{043D}\u{0434}\u{0443}\u{0435}\u{043C}\u{044B}\u{043C}\u{0438} \u{043F}\u{0430}\u{0440}\u{0430}\u{043C}\u{0435}\u{0442}\u{0440}\u{0430}\u{043C}\u{0438} \u{0432} \u{0440}\u{0430}\u{0431}\u{043E}\u{0447}\u{0435}\u{0439} \u{043F}\u{0430}\u{043F}\u{043A}\u{0435}.";
    let review = run(Medium::File, text);
    assert_eq!(review.outcome(), Outcome::Attention);
    assert_eq!(reasons(&review), [Reason::MixedScriptWord]);
    assert_eq!(extents(&review, text), ["js\u{0441}"]);
    let edition = Edition::U18;
    let source = Policy::parse_or_expand("source", edition).unwrap();
    assert!(matches!(
        source.admit(Input::str(text), &OPTIONS),
        Ok(Admission::Pass(_))
    ));
    let strict = Policy::parse_or_expand("source:any:mixed-script-words=reject", edition).unwrap();
    assert!(matches!(
        strict.admit(Input::str(text), &OPTIONS),
        Ok(Admission::Refuse(_))
    ));
}

#[test]
fn c1_controls_report_windows_1252_and_cp850_readings() {
    let review = run(Medium::File, "Syst\u{008A}me d'Unit\u{0082}s \u{008D}\n");
    assert_eq!(review.outcome(), Outcome::Attention);
    assert_eq!(
        reasons(&review),
        [Reason::C1Control, Reason::C1Control, Reason::C1Control]
    );
    let items = review.locations().items();
    let r8a = items[0].code_page_readings().unwrap();
    assert_eq!(r8a.windows_1252(), Some('\u{0160}'));
    assert_eq!(r8a.cp850(), Some('\u{00E8}'));
    let r82 = items[1].code_page_readings().unwrap();
    assert_eq!(r82.windows_1252(), Some('\u{201A}'));
    assert_eq!(r82.cp850(), Some('\u{00E9}'));
    let r8d = items[2].code_page_readings().unwrap();
    assert_eq!(r8d.windows_1252(), None);
    assert_eq!(r8d.cp850(), Some('\u{00EC}'));

    let mut out = String::new();
    let result = Ok(ReviewOutcome::Complete(review));
    write_json(&mut out, &request(Medium::File), &result, true).unwrap();
    assert!(out.contains("\"code_page_readings\":{\"cp850\":{"), "{out}");
    assert!(out.contains("\"windows_1252\":null"), "{out}");

    // Ensure every C1 byte has a CP850 reading and Windows-1252 is None only for the five gaps.
    for code in 0x80u32..=0x9F {
        let ch = char::from_u32(code).unwrap();
        let reading = text_policy::c1::readings(ch).unwrap();
        assert!(reading.cp850().is_some(), "U+{code:04X}");
        let gap = matches!(code, 0x81 | 0x8D | 0x8F | 0x90 | 0x9D);
        assert_eq!(reading.windows_1252().is_none(), gap, "U+{code:04X}");
    }
}

#[test]
fn invisible_control_separator_and_direction_advice_has_intentional_use_branch() {
    use Reason::*;
    for reason in [
        DirectionOverride,
        DirectionEmbedding,
        DirectionIsolate,
        DirectionTerminator,
        Escape,
        LoneCarriageReturn,
        Control,
        C1Control,
        TagPayload,
        VariationSelectors,
        Joiner,
        ByteOrderMarkInText,
        ZeroWidthSpace,
        Invisible,
        DirectionMarkInWord,
        BlankSubstitute,
        ObjectPlaceholder,
        Unassigned,
        ReplacementCharacter,
        Separator,
        DirectionMark,
        SpaceVariant,
        SoftHyphen,
        WordJoiner,
    ] {
        let next_step = text_policy::catalogue::review_reason(reason).next_step;
        assert!(
            next_step.contains("If it is meant"),
            "{reason:?}: missing intentional-use branch in {next_step:?}"
        );
        assert!(
            next_step.contains("escape") && next_step.contains("name it"),
            "{reason:?}: missing escape/name guidance in {next_step:?}"
        );
        // The intentional-use branch is one closing sentence; the advice before it stays as
        // reviewed, however many sentences it takes.
        assert_eq!(
            next_step.matches("If it is meant").count(),
            1,
            "{reason:?}: the intentional-use branch appears once in {next_step:?}"
        );
        assert!(
            next_step.ends_with("so readers see it."),
            "{reason:?}: the intentional-use branch closes the advice in {next_step:?}"
        );
    }
}

#[test]
fn replacement_character_warns_as_unusual_text() {
    let review = run(Medium::File, "caf\u{FFFD}\n");
    assert_eq!(review.outcome(), Outcome::Attention);
    assert_eq!(reasons(&review), [Reason::ReplacementCharacter]);
    assert_eq!(
        Reason::ReplacementCharacter.class(),
        ReviewClass::UnusualText
    );
    let next_step = text_policy::catalogue::review_reason(Reason::ReplacementCharacter).next_step;
    assert!(next_step.contains("lost"), "{next_step:?}");
    assert!(next_step.contains("source"), "{next_step:?}");
}

#[test]
fn review_mixed_script_word_through_alm_with_arabic_letters() {
    let text = "\u{0633}\u{0644}\u{061C}a";
    let found = string(text);
    assert_eq!(found.outcome(), Outcome::Attention);
    assert!(found.locations().items().iter().any(|loc| {
        loc.reason() == Reason::DirectionMarkInWord
            && loc.secondary().contains(Reason::MixedScriptWord)
    }));

    // Verify odd-letter breakdown excludes U+061C directly via the policy API.
    let edition = Edition::U18;
    let policy = text_policy::PolicyBuilder::new(edition)
        .repertoire(text_policy::Repertoire::packs(
            text_policy::PackId::ARABIC_SCRIPT.into(),
        ))
        .action(
            text_policy::RuleId::MIXED_SCRIPT_WORDS,
            text_policy::Action::Reject,
        )
        .action(
            text_policy::RuleId::DIRECTION_MARKS,
            text_policy::Action::Reject,
        )
        .build()
        .unwrap();
    let Admission::Refuse(refused) = policy.admit(text, &OPTIONS).unwrap() else {
        panic!("expected refusal for {text:?}");
    };
    let mixed = refused
        .findings(edition)
        .iter()
        .find(|f| f.word_letters(edition, Input::str(text)).unwrap().is_some())
        .unwrap();
    let letters = mixed
        .word_letters(edition, Input::str(text))
        .unwrap()
        .unwrap();
    assert_eq!(letters.majority().unwrap().name(), "Arabic");
    let odd: Vec<char> = letters.odd().items().iter().map(|l| l.scalar()).collect();
    assert_eq!(odd, ['a']);
}

#[test]
fn repetitive_layout_conventions_summarize_with_exact_counts_and_departures() {
    use text_policy::inspection::review::LayoutConventionKind;

    // 1. Uniform CRLF (10 lines): summarized, uniform, no departures, locations.items empty,
    //    exact count preserved in reason_count and locations.total.
    let uniform_crlf = "key = val\r\n".repeat(10);
    let r = run(Medium::File, &uniform_crlf);
    assert_eq!(r.outcome(), Outcome::Clear);
    assert_eq!(r.reason_count(Reason::LineEnding), 10);
    assert_eq!(r.locations().total(), 10);
    assert!(r.locations().items().is_empty());
    let convs = r.layout_conventions();
    assert_eq!(convs.len(), 1);
    assert_eq!(convs[0].kind(), LayoutConventionKind::CrlfLineEndings);
    assert!(convs[0].is_uniform());
    assert_eq!(convs[0].matching_lines(), 10);
    assert_eq!(convs[0].total_lines(), 10);
    assert_eq!(convs[0].locations(), 10);
    assert_eq!(convs[0].departures().total(), 0);

    // 2. CRLF with 10 bare LF departures: >= 80% CRLF (40/50), keeps first 8 departures.
    let mut mixed_crlf = String::new();
    for i in 1..=50 {
        mixed_crlf.push_str(&format!("line {i:02}"));
        if i % 5 == 0 {
            mixed_crlf.push('\n');
        } else {
            mixed_crlf.push_str("\r\n");
        }
    }
    let r = run(Medium::File, &mixed_crlf);
    assert_eq!(r.reason_count(Reason::LineEnding), 40);
    assert_eq!(r.layout_conventions().len(), 1);
    let c = &r.layout_conventions()[0];
    assert_eq!(c.kind(), LayoutConventionKind::CrlfLineEndings);
    assert!(!c.is_uniform());
    assert_eq!(c.matching_lines(), 40);
    assert_eq!(c.total_lines(), 50);
    assert_eq!(c.departures().total(), 10);
    assert!(c.departures().is_truncated());
    assert_eq!(c.departures().items().len(), 8);
    assert_eq!(c.departures().kept_lines(), 8);
    assert_eq!(c.departures().items()[0].start_line(), 5);
    assert_eq!(c.departures().items()[0].end_line(), 5);
    assert_eq!(c.departures().items()[0].line_count(), 1);
    assert_eq!(c.departures().items()[7].start_line(), 40);
    assert_eq!(c.departures().items()[7].end_line(), 40);

    // 2b. Multi-line contiguous bare-LF ranges (lines 3 and 7-9) are not truncated.
    let mut ranged_crlf = String::new();
    for i in 1..=25 {
        ranged_crlf.push_str(&format!("line {i:02}"));
        if i == 3 || (7..=9).contains(&i) {
            ranged_crlf.push('\n');
        } else {
            ranged_crlf.push_str("\r\n");
        }
    }
    let r = run(Medium::File, &ranged_crlf);
    let rc = &r.layout_conventions()[0];
    assert_eq!(rc.kind(), LayoutConventionKind::CrlfLineEndings);
    assert_eq!(rc.departures().total(), 4);
    assert_eq!(rc.departures().kept_lines(), 4);
    assert!(!rc.departures().is_truncated());
    assert_eq!(
        rc.departures()
            .items()
            .iter()
            .map(|d| (d.start_line(), d.end_line()))
            .collect::<Vec<_>>(),
        vec![(3, 3), (7, 9)]
    );
    let rv = json_of(Medium::File, &Ok(ReviewOutcome::Complete(r)));
    let dep_items = field(
        field(
            &field(&rv, "layout_conventions").as_array().unwrap()[0],
            "departures",
        ),
        "items",
    )
    .as_array()
    .unwrap();
    assert_eq!(field(&dep_items[0], "start_line").as_u64(), Some(3));
    assert_eq!(field(&dep_items[0], "end_line").as_u64(), Some(3));
    assert_eq!(field(&dep_items[1], "start_line").as_u64(), Some(7));
    assert_eq!(field(&dep_items[1], "end_line").as_u64(), Some(9));
    assert_eq!(
        field(
            field(
                &field(&rv, "layout_conventions").as_array().unwrap()[0],
                "departures"
            ),
            "truncated"
        ),
        &json::JcsValue::Bool(false)
    );

    // 2c. More than 8 disjoint ranges where the 8th range spans multiple lines.
    let lf_lines = [1u64, 3, 5, 7, 9, 11, 13, 15, 16, 17, 18, 20];
    let mut cap_crlf = String::new();
    for i in 1..=80u64 {
        cap_crlf.push_str(&format!("k{i:02} = v"));
        if lf_lines.contains(&i) {
            cap_crlf.push('\n');
        } else {
            cap_crlf.push_str("\r\n");
        }
    }
    let r = run(Medium::File, &cap_crlf);
    let cc = &r.layout_conventions()[0];
    assert_eq!(cc.departures().items().len(), 8);
    assert_eq!(cc.departures().items()[7].start_line(), 15);
    assert_eq!(cc.departures().items()[7].end_line(), 18);
    assert_eq!(cc.departures().kept_lines(), 11);
    assert_eq!(cc.departures().total(), 12);
    assert!(cc.departures().is_truncated());

    // 3. 50/50 CRLF/LF: NOT summarized.
    let half = "a\r\nb\n".repeat(10);
    let r = run(Medium::File, &half);
    assert!(r.layout_conventions().is_empty());
    assert_eq!(r.reason_count(Reason::LineEnding), 10);
    assert!(!r.locations().items().is_empty());

    // 4. Short file (< 5 lines): NOT summarized.
    let short = "a\r\nb\r\nc\r\nd\r\n";
    let r = run(Medium::File, short);
    assert!(r.layout_conventions().is_empty());
    assert_eq!(r.locations().items().len(), 4);

    // 5. Structural tabs with departures (comments/header lines) + trailing tab kept.
    let mut tsv = String::from("# header\n# comment\n");
    for i in 1..=10 {
        tsv.push_str(&format!("en\titem{i}\tval{i}\n"));
    }
    tsv.push_str("en\ttrail\t\n");
    let r = run(Medium::File, &tsv);
    assert_eq!(r.reason_count(Reason::Tab), 22);
    assert_eq!(r.layout_conventions().len(), 1);
    let tc = &r.layout_conventions()[0];
    assert_eq!(tc.kind(), LayoutConventionKind::StructuralTabs);
    assert!(!tc.is_uniform());
    assert_eq!(tc.matching_lines(), 11);
    assert_eq!(tc.total_lines(), 13);
    assert_eq!(tc.departures().total(), 2);
    assert_eq!(tc.departures().kept_lines(), 2);
    assert!(!tc.departures().is_truncated());
    assert_eq!(tc.departures().items().len(), 1);
    assert_eq!(tc.departures().items()[0].start_line(), 1);
    assert_eq!(tc.departures().items()[0].end_line(), 2);
    // Structural tabs with trailing no-tab line without final LF (column > 1 at EOF).
    let mut tsv_eof = String::from("# h1\n# h2\n");
    for i in 1..=8 {
        tsv_eof.push_str(&format!("en\titem{i}\tval{i}\n"));
    }
    tsv_eof.push_str("footer without tab");
    let r_eof = run(Medium::File, &tsv_eof);
    let te = &r_eof.layout_conventions()[0];
    assert_eq!(te.kind(), LayoutConventionKind::StructuralTabs);
    assert_eq!(te.matching_lines(), 8);
    assert_eq!(te.total_lines(), 11);
    assert_eq!(te.departures().total(), 3);
    assert_eq!(te.departures().kept_lines(), 3);
    assert!(!te.departures().is_truncated());
    assert_eq!(
        te.departures()
            .items()
            .iter()
            .map(|d| (d.start_line(), d.end_line()))
            .collect::<Vec<_>>(),
        vec![(1, 2), (11, 11)]
    );
    // Trailing tab carries LineEndWhitespace secondary so it stays in locations.items().
    assert!(
        r.locations()
            .items()
            .iter()
            .any(|l| l.reason() == Reason::Tab && l.secondary().contains(Reason::LineEndWhitespace))
    );

    // 6. Aligned Python (repeated interior spaces on > 50% of lines).
    let mut py = String::from("MAP = {\n");
    for i in 1..=10 {
        py.push_str(&format!("    'k{i}':  {i},  # note\n"));
    }
    py.push_str("}\n");
    let r = run(Medium::File, &py);
    assert_eq!(r.reason_count(Reason::RepeatedSpaces), 20);
    assert_eq!(r.layout_conventions().len(), 1);
    let rc = &r.layout_conventions()[0];
    assert_eq!(rc.kind(), LayoutConventionKind::RepeatedSpaces);
    assert!(!rc.is_uniform());
    assert_eq!(rc.matching_lines(), 10);
    assert_eq!(rc.total_lines(), 12);
    assert_eq!(rc.locations(), 20);
    assert_eq!(rc.departures().total(), 0);
    assert!(r.locations().items().is_empty());

    // 7. JSON output is canonical JCS and carries layout_conventions.
    let val = json_of(Medium::File, &Ok(ReviewOutcome::Complete(r)));
    let lc = field(&val, "layout_conventions").as_array().unwrap();
    assert_eq!(lc.len(), 1);
    assert_eq!(field(&lc[0], "kind").as_str(), Some("repeated-spaces"));
    assert_eq!(field(&lc[0], "matching_lines").as_u64(), Some(10));
    assert_eq!(field(&lc[0], "total_lines").as_u64(), Some(12));
    assert_eq!(field(&lc[0], "locations").as_u64(), Some(20));
    assert_eq!(field(&lc[0], "uniform"), &json::JcsValue::Bool(false));
}

#[test]
fn letter_indices_are_typography_while_embedded_and_font_letters_warn() {
    use Reason::*;

    // Genuine superscript/subscript letter indices -> Typography.
    for text in [
        "A\u{1D40}",
        "x\u{209A}",
        "(A+B)\u{1D40}",
        "2\u{207F}",
        "x\u{1D62}\u{2C7C}",
        "1\u{02E2}\u{1D57}",
        "e\u{0301}\u{1D40}",
        "A\u{1D40}\u{0301} ",
        "A\u{1D40}+B",
        "x\u{209A},",
        "x\u{209A}=0",
        "x\u{209A}.",
        "x\u{209A})",
    ] {
        let r = string(text);
        assert_eq!(r.outcome(), Outcome::Clear, "{text:?}: {r:?}");
        assert_eq!(r.reason_count(StyledLetter), 0, "{text:?}: {r:?}");
        assert!(r.reason_count(Typography) >= 1, "{text:?}: {r:?}");
    }

    // Embedded, identifier-joined, multi-letter standalone, font, and symbol cases -> StyledLetter.
    for text in [
        "p\u{1D43}ypal",
        "p\u{1D43}\u{02B8}pal",
        "\u{1D43}bc",
        "payp\u{1D43}_l",
        "A\u{1D40}\u{200B}B",
        " \u{1D43}\u{1D48}\u{1D50}\u{2071}\u{207F} ",
        "p\u{1D41A}ypal",
        "Word\u{2120}",
        "a\u{1D7CE}b",
        "A\u{1D40}\u{0301}p",
    ] {
        let r = string(text);
        assert_eq!(r.outcome(), Outcome::Attention, "{text:?}: {r:?}");
        assert!(r.reason_count(StyledLetter) >= 1, "{text:?}: {r:?}");
    }

    // Long run of 500 superscript letters under default caps -> exact count, bounded memory.
    let long_index = format!("x{}", "\u{1D40}".repeat(500));
    let r = string(&long_index);
    assert_eq!(r.outcome(), Outcome::Clear);
    assert_eq!(r.reason_count(Typography), 500);
    assert_eq!(r.reason_count(StyledLetter), 0);

    let long_spoof = format!("x{}y", "\u{1D40}".repeat(500));
    let r = string(&long_spoof);
    assert_eq!(r.outcome(), Outcome::Attention);
    assert_eq!(r.reason_count(StyledLetter), 500);
    assert_eq!(r.reason_count(Typography), 0);
}
