//! The cleanup tester's cases (field trial E): each source (PDF, Word, web, email, spreadsheet)
//! into each destination (Markdown, commit message, label), as cleaning.md's table gives them:
//! what the policy's refusal suggests, then the recipe the writer runs, the suggestion with any
//! transforms they choose, checked against the accepted text and every net change. The sources
//! are the tester's samples, copied here with invisible characters escaped.
#![cfg(all(feature = "edition-u18", feature = "emoji-data"))]
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use text_policy::changes::cleaned_changes;
use text_policy::transform::{Operation, Recipe, Selector, clean, suggest_cleaning};
use text_policy::{Action, Admission, Edition, Options, Policy, PolicyBuilder, PresetId, RuleId};

const EDITION: Edition = Edition::U18_0_2026;

const PDF: &str = "The e\u{FB03}cient \u{FB01}lter of the con-\ntrol system was tuned [1\u{0003} and \
                   the e\u{FB00}ect of the\u{00AD}rmal\ndrift was \u{FB02}at. See \
                   Fig.\u{00A0}2.\n\u{000C}Page 2 begins here  with  doubled spaces.  \n";
const WORD: &str = "\u{FEFF}\u{201C}Hello,\u{201D} she said \u{2014} it\u{2019}s 10\u{2013}20 \
                    pages.\r\nSecond line\u{200B} here third line   \r\nLine\u{2028}break \
                    here\r\nFourth bonjour\u{00A0}!\r\n";
const WEB: &str = "Title \u{2013} Site\u{200B}\n\n  Read more \u{2026}  \n\u{00AD}cafe\u{0301} \
                   caf\u{00E9}\nTab\there\n";
const EMAIL: &str = "> Hi Bob,\r\n>\r\n> Thanks \u{2014} see you.\r\n-- \r\nAlice \u{200B}\r\n";
const CELLS: &str = "Ada\tAnalyst\tLondon\n";
const VT: &str = "Line one\u{000B}line two\u{0007}\n";

/// The tester's Markdown policy: prose@1, allowing TAB and keeping line-end spaces, which
/// CommonMark reads as a hard break, and repairing soft hyphens and hyphen variants. Space variants
/// stay, since French puts a no-break space before `:`, `;`, `?` and `!`.
fn markdown() -> Policy {
    commit()
        .into_builder()
        .action(RuleId::LINE_END_WHITESPACE_V1, Action::Permit)
        .build()
        .unwrap()
}

/// The tester's commit-message policy: the Markdown policy, trimming line-end spaces.
fn commit() -> Policy {
    PolicyBuilder::new(EDITION)
        .preset(PresetId::PROSE_V1)
        .action(RuleId::CONTROLS_EXCEPT_LF_V1, Action::Permit)
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF_V1, Action::Reject)
        .action(RuleId::SOFT_HYPHENS_V1, Action::Repair)
        .action(RuleId::HYPHEN_VARIANTS_V1, Action::Repair)
        .build()
        .unwrap()
}

fn label() -> Policy {
    PolicyBuilder::new(EDITION)
        .preset(PresetId::LABEL_V1)
        .build()
        .unwrap()
}

fn prose() -> Policy {
    PolicyBuilder::new(EDITION)
        .preset(PresetId::PROSE_V1)
        .build()
        .unwrap()
}

fn scalars(list: &[char]) -> Selector {
    Selector::scalars(list.iter().copied()).unwrap()
}

/// The first line, as the tester used for the label field.
fn first_line(text: &str) -> &str {
    text.split_inclusive('\n').next().unwrap()
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            ' '..='~' => c.to_string(),
            _ => format!("<U+{:04X}>", u32::from(c)),
        })
        .collect()
}

/// Clean `source` and give the accepted text and each net change as
/// `original-range removed => replacement [contributors]`, all escaped.
fn run(source: &str, operations: Vec<Operation>, policy: &Policy) -> (String, Vec<String>) {
    let recipe = Recipe::new(EDITION, operations).unwrap();
    let options = Options::for_max_input(4096);
    let cleaned = clean(&recipe, policy, source, &options).unwrap();
    let Some(accepted) = cleaned.accepted() else {
        panic!(
            "refused {}: {:?}",
            escape(cleaned.transformed().as_str()),
            cleaned.refused()
        );
    };
    let view = cleaned_changes(&cleaned, &options).unwrap().unwrap();
    let changes = view
        .iter()
        .map(|change| {
            let range = change.original_range();
            let mut who: Vec<String> = change
                .operations()
                .map(|i| recipe.operations()[i].to_string())
                .collect();
            who.extend(change.rules().map(|rule| rule.as_str().to_owned()));
            format!(
                "{}..{} {} => {} [{}]",
                range.start,
                range.end,
                escape(change.removed()),
                escape(change.replacement()),
                who.join(" ")
            )
        })
        .collect();
    (escape(accepted.as_str()), changes)
}

/// What the policy's refusal of `source` suggests adding, or nothing when it accepts `source`.
fn suggested(source: &str, policy: &Policy) -> Vec<Operation> {
    let options = Options::for_max_input(4096);
    match policy.admit(source, &options).unwrap() {
        Admission::Pass(_) => Vec::new(),
        Admission::Refuse(refused) => suggest_cleaning(policy, source, &refused, None, &options)
            .unwrap()
            .added()
            .to_vec(),
    }
}

macro_rules! case {
    ($name:ident, $source:expr, $policy:expr, suggests [$($suggested:expr),* $(,)?], runs [$($op:expr),* $(,)?], $text:expr, [$($change:expr),* $(,)?] $(,)?) => {
        #[test]
        fn $name() {
            let expected: Vec<Operation> = vec![$($suggested),*];
            assert_eq!(suggested($source, &$policy), expected);
            let (text, changes) = run($source, vec![$($op),*], &$policy);
            println!("{text}");
            for change in &changes {
                println!("  {change}");
            }
            assert_eq!(text, $text);
            let expected: &[&str] = &[$($change),*];
            assert_eq!(changes, expected);
        }
    };
}

use Operation::{AsciiPunctuation, CollapseSpaces, Nfkc, Remove, Replace};

case!(
    pdf_to_markdown,
    PDF,
    markdown(),
    suggests [
        Remove(scalars(&['\u{000C}'])),
        Replace(scalars(&['\u{0003}']), " ".into()),
    ],
    runs [
        Remove(scalars(&['\u{000C}'])),
        Replace(scalars(&['\u{0003}']), "]".into()),
        Nfkc,
        CollapseSpaces,
    ],
    "The efficient filter of the con-<U+000A>trol system was tuned [1] and the effect of thermal<U+000A>drift was flat. See Fig. 2.<U+000A>Page 2 begins here with doubled spaces. <U+000A>",
    [
        "5..8 <U+FB03> => ffi [nfkc]",
        "14..17 <U+FB01> => fi [nfkc]",
        "58..59 <U+0003> => ] [replace=U+0003>U+005D]",
        "69..72 <U+FB00> => ff [nfkc]",
        "82..84 <U+00AD> =>  [soft-hyphens@1]",
        "99..102 <U+FB02> => fl [nfkc]",
        "114..116 <U+00A0> =>   [nfkc]",
        "119..120 <U+000C> =>  [remove=U+000C]",
        "138..140    =>   [collapse-spaces]",
        "144..146    =>   [collapse-spaces]",
        "161..163    =>   [collapse-spaces]",
    ],
);

case!(
    pdf_to_commit,
    PDF,
    commit(),
    suggests [
        Remove(scalars(&['\u{000C}'])),
        Replace(scalars(&['\u{0003}']), " ".into()),
    ],
    runs [
        Remove(scalars(&['\u{000C}'])),
        Replace(scalars(&['\u{0003}']), "]".into()),
        Nfkc,
        CollapseSpaces,
    ],
    "The efficient filter of the con-<U+000A>trol system was tuned [1] and the effect of thermal<U+000A>drift was flat. See Fig. 2.<U+000A>Page 2 begins here with doubled spaces.<U+000A>",
    [
        "5..8 <U+FB03> => ffi [nfkc]",
        "14..17 <U+FB01> => fi [nfkc]",
        "58..59 <U+0003> => ] [replace=U+0003>U+005D]",
        "69..72 <U+FB00> => ff [nfkc]",
        "82..84 <U+00AD> =>  [soft-hyphens@1]",
        "99..102 <U+FB02> => fl [nfkc]",
        "114..116 <U+00A0> =>   [nfkc]",
        "119..120 <U+000C> =>  [remove=U+000C]",
        "138..140    =>   [collapse-spaces]",
        "144..146    =>   [collapse-spaces]",
        "161..163    =>  [collapse-spaces line-end-whitespace@1]",
    ],
);

case!(
    pdf_to_label,
    first_line(PDF),
    label(),
    suggests [],
    runs [],
    "The efficient filter of the con-",
    [
        "5..8 <U+FB03> => ffi [latin-ligatures@1]",
        "14..17 <U+FB01> => fi [latin-ligatures@1]",
        "33..34 <U+000A> =>  [outer-whitespace@1]",
    ],
);

case!(
    word_to_markdown,
    WORD,
    markdown(),
    suggests[Replace(scalars(&['\u{2028}']), "\n".into())],
    runs[Replace(scalars(&['\u{2028}']), "\n".into())],
    "<U+201C>Hello,<U+201D> she said <U+2014> it<U+2019>s 10<U+2013>20 pages.<U+000A>Second line here third line   <U+000A>Line<U+000A>break here<U+000A>Fourth bonjour<U+00A0>!<U+000A>",
    [
        "0..3 <U+FEFF> =>  [paste-debris@1]",
        "50..52 <U+000D><U+000A> => <U+000A> [cr@1]",
        "63..66 <U+200B> =>  [paste-debris@1]",
        "85..87 <U+000D><U+000A> => <U+000A> [cr@1]",
        "91..94 <U+2028> => <U+000A> [replace=U+2028>U+000A]",
        "104..106 <U+000D><U+000A> => <U+000A> [cr@1]",
        "123..125 <U+000D><U+000A> => <U+000A> [cr@1]",
    ],
);

case!(
    word_to_commit,
    WORD,
    commit(),
    suggests [Replace(scalars(&['\u{2028}']), "\n".into())],
    runs [
        Replace(scalars(&['\u{2028}']), "\n".into()),
        AsciiPunctuation,
    ],
    "\"Hello,\" she said -- it's 10-20 pages.<U+000A>Second line here third line<U+000A>Line<U+000A>break here<U+000A>Fourth bonjour<U+00A0>!<U+000A>",
    [
        "0..3 <U+FEFF> =>  [paste-debris@1]",
        "3..6 <U+201C> => \" [ascii-punctuation]",
        "12..15 <U+201D> => \" [ascii-punctuation]",
        "25..28 <U+2014> => -- [ascii-punctuation]",
        "31..34 <U+2019> => ' [ascii-punctuation]",
        "38..41 <U+2013> => - [ascii-punctuation]",
        "50..52 <U+000D><U+000A> => <U+000A> [cr@1]",
        "63..66 <U+200B> =>  [paste-debris@1]",
        "82..85     =>  [line-end-whitespace@1]",
        "85..87 <U+000D><U+000A> => <U+000A> [cr@1]",
        "91..94 <U+2028> => <U+000A> [replace=U+2028>U+000A]",
        "104..106 <U+000D><U+000A> => <U+000A> [cr@1]",
        "123..125 <U+000D><U+000A> => <U+000A> [cr@1]",
    ],
);

case!(
    word_to_label,
    first_line(WORD),
    label(),
    suggests [],
    runs [AsciiPunctuation],
    "\"Hello,\" she said -- it's 10-20 pages.",
    [
        "0..3 <U+FEFF> =>  [paste-debris@1]",
        "3..6 <U+201C> => \" [ascii-punctuation]",
        "12..15 <U+201D> => \" [ascii-punctuation]",
        "25..28 <U+2014> => -- [ascii-punctuation]",
        "31..34 <U+2019> => ' [ascii-punctuation]",
        "38..41 <U+2013> => - [ascii-punctuation]",
        "50..52 <U+000D><U+000A> =>  [cr@1 outer-whitespace@1]",
    ],
);

case!(
    web_to_markdown,
    WEB,
    markdown(),
    suggests [],
    runs [],
    "Title <U+2013> Site<U+000A><U+000A>  Read more <U+2026>  <U+000A>caf<U+00E9> caf<U+00E9><U+000A>Tab<U+0009>here<U+000A>",
    [
        "14..17 <U+200B> =>  [paste-debris@1]",
        "37..39 <U+00AD> =>  [soft-hyphens@1]",
        "42..45 e<U+0301> => <U+00E9> [non-nfc@1]",
    ],
);

case!(
    web_to_commit,
    WEB,
    commit(),
    suggests [],
    runs [AsciiPunctuation],
    "Title - Site<U+000A><U+000A>  Read more ...<U+000A>caf<U+00E9> caf<U+00E9><U+000A>Tab<U+0009>here<U+000A>",
    [
        "6..9 <U+2013> => - [ascii-punctuation]",
        "14..17 <U+200B> =>  [paste-debris@1]",
        "31..34 <U+2026> => ... [ascii-punctuation]",
        "34..36    =>  [line-end-whitespace@1]",
        "37..39 <U+00AD> =>  [soft-hyphens@1]",
        "42..45 e<U+0301> => <U+00E9> [non-nfc@1]",
    ],
);

case!(
    web_to_label,
    first_line(WEB),
    label(),
    suggests [],
    runs [AsciiPunctuation],
    "Title - Site",
    [
        "6..9 <U+2013> => - [ascii-punctuation]",
        "14..17 <U+200B> =>  [paste-debris@1]",
        "17..18 <U+000A> =>  [outer-whitespace@1]",
    ],
);

case!(
    email_to_markdown,
    EMAIL,
    markdown(),
    suggests [],
    runs [],
    "> Hi Bob,<U+000A>><U+000A>> Thanks <U+2014> see you.<U+000A>-- <U+000A>Alice <U+000A>",
    [
        "9..11 <U+000D><U+000A> => <U+000A> [cr@1]",
        "12..14 <U+000D><U+000A> => <U+000A> [cr@1]",
        "35..37 <U+000D><U+000A> => <U+000A> [cr@1]",
        "40..42 <U+000D><U+000A> => <U+000A> [cr@1]",
        "48..51 <U+200B> =>  [paste-debris@1]",
        "51..53 <U+000D><U+000A> => <U+000A> [cr@1]",
    ],
);

case!(
    email_to_commit,
    EMAIL,
    commit(),
    suggests [],
    runs [AsciiPunctuation],
    "> Hi Bob,<U+000A>><U+000A>> Thanks -- see you.<U+000A>--<U+000A>Alice<U+000A>",
    [
        "9..11 <U+000D><U+000A> => <U+000A> [cr@1]",
        "12..14 <U+000D><U+000A> => <U+000A> [cr@1]",
        "23..26 <U+2014> => -- [ascii-punctuation]",
        "35..37 <U+000D><U+000A> => <U+000A> [cr@1]",
        "39..40   =>  [line-end-whitespace@1]",
        "40..42 <U+000D><U+000A> => <U+000A> [cr@1]",
        "47..48   =>  [line-end-whitespace@1]",
        "48..51 <U+200B> =>  [paste-debris@1]",
        "51..53 <U+000D><U+000A> => <U+000A> [cr@1]",
    ],
);

case!(
    email_to_label,
    first_line(EMAIL),
    label(),
    suggests [],
    runs [],
    "> Hi Bob,",
    ["9..11 <U+000D><U+000A> =>  [cr@1 outer-whitespace@1]",],
);

case!(
    cells_to_markdown,
    CELLS,
    markdown(),
    suggests [],
    runs [],
    "Ada<U+0009>Analyst<U+0009>London<U+000A>",
    [],
);

case!(
    cells_to_commit,
    CELLS,
    commit(),
    suggests [],
    runs [],
    "Ada<U+0009>Analyst<U+0009>London<U+000A>",
    [],
);

case!(
    cells_to_label,
    CELLS,
    label(),
    suggests[Replace(scalars(&['\t']), " ".into())],
    runs[Replace(scalars(&['\t']), " ".into())],
    "Ada Analyst London",
    [
        "3..4 <U+0009> =>   [replace=U+0009>U+0020]",
        "11..12 <U+0009> =>   [replace=U+0009>U+0020]",
        "18..19 <U+000A> =>  [outer-whitespace@1]",
    ],
);

case!(
    cells_under_prose,
    CELLS,
    prose(),
    suggests[Replace(scalars(&['\t']), " ".into())],
    runs[Replace(scalars(&['\t']), " ".into())],
    "Ada Analyst London<U+000A>",
    [
        "3..4 <U+0009> =>   [replace=U+0009>U+0020]",
        "11..12 <U+0009> =>   [replace=U+0009>U+0020]",
    ],
);

case!(
    word_vertical_tab_and_bell_under_prose,
    VT,
    prose(),
    suggests [
        Replace(scalars(&['\u{0007}']), " ".into()),
        Replace(scalars(&['\u{000B}']), "\n".into()),
    ],
    runs [
        Replace(scalars(&['\u{0007}']), " ".into()),
        Replace(scalars(&['\u{000B}']), "\n".into()),
    ],
    "Line one<U+000A>line two<U+000A>",
    [
        "8..9 <U+000B> => <U+000A> [replace=U+000B>U+000A]",
        "17..18 <U+0007> =>  [replace=U+0007>U+0020 line-end-whitespace@1]",
    ],
);

case!(
    word_vertical_tab_and_bell_to_label,
    VT,
    label(),
    suggests [
        Replace(scalars(&['\u{0007}']), " ".into()),
        Replace(scalars(&['\u{000B}']), "\n".into()),
        Replace(scalars(&['\n']), " ".into()),
        CollapseSpaces,
    ],
    runs [
        Replace(scalars(&['\u{0007}']), " ".into()),
        Replace(scalars(&['\u{000B}']), "\n".into()),
        Replace(scalars(&['\n']), " ".into()),
        CollapseSpaces,
    ],
    "Line one line two",
    [
        "8..9 <U+000B> =>   [replace=U+000B>U+000A replace=U+000A>U+0020]",
        "17..19 <U+0007><U+000A> =>  [replace=U+0007>U+0020 replace=U+000A>U+0020 collapse-spaces outer-whitespace@1]",
    ],
);

case!(
    web_tab_under_prose,
    WEB,
    prose(),
    suggests[Replace(scalars(&['\t']), " ".into())],
    runs[Replace(scalars(&['\t']), " ".into())],
    "Title <U+2013> Site<U+000A><U+000A>  Read more <U+2026><U+000A><U+00AD>caf<U+00E9> caf<U+00E9><U+000A>Tab here<U+000A>",
    [
        "14..17 <U+200B> =>  [paste-debris@1]",
        "34..36    =>  [line-end-whitespace@1]",
        "42..45 e<U+0301> => <U+00E9> [non-nfc@1]",
        "55..56 <U+0009> =>   [replace=U+0009>U+0020]",
    ],
);

/// The cleanup tester's finding 2: transforms run before the policy's repairs, and
/// `collapse-spaces` collapses the doubled spaces those repairs would leave, so one run gives the
/// final text whatever the order of the operations.
#[test]
fn collapse_spaces_is_idempotent_and_order_free_beside_repairs() {
    let options = Options::for_max_input(4096);
    for (policy, source, expected) in [
        (prose(), "Ada \u{200B} Lovelace\n", "Ada Lovelace\n"),
        (label(), "Ada \u{200B} Lovelace\n", "Ada Lovelace"),
        (label(), "  Ada\u{00A0} Lovelace\u{200B} ", "Ada Lovelace"),
        (label(), "a \u{00AD} b", "a b"),
    ] {
        for operations in [
            vec![CollapseSpaces],
            vec![CollapseSpaces, Nfkc],
            vec![Nfkc, CollapseSpaces],
        ] {
            let recipe = Recipe::new(EDITION, operations.clone()).unwrap();
            let cleaned = clean(&recipe, &policy, source, &options).unwrap();
            let accepted = cleaned
                .accepted()
                .unwrap_or_else(|| panic!("{source:?} {operations:?}: {:?}", cleaned.refused()));
            assert_eq!(accepted.as_str(), expected, "{source:?} {operations:?}");
            let again = clean(&recipe, &policy, accepted.as_str(), &options).unwrap();
            assert_eq!(again.accepted().unwrap().as_str(), expected);
            assert!(again.transformed().is_unchanged());
        }
    }
}

/// A cleaning with no operations is the policy's own repairs, previewed.
#[test]
fn a_recipe_with_no_operations_previews_the_policy_repairs() {
    let options = Options::for_max_input(4096);
    let recipe = Recipe::new(EDITION, Vec::new()).unwrap();
    let cleaned = clean(&recipe, &label(), "  Ada\u{200B} Lovelace ", &options).unwrap();
    assert!(cleaned.transformed().is_unchanged());
    assert_eq!(cleaned.accepted().unwrap().as_str(), "Ada Lovelace");
    let view = cleaned_changes(&cleaned, &options).unwrap().unwrap();
    assert!(view.iter().all(|change| change.operations().count() == 0));
    assert_eq!(view.len(), 3);
}

/// The cleanup tester's finding 1: removing a control that stood between characters can lose
/// what it stood for, so the change says it may have stood for a character.
#[test]
fn removing_a_control_inside_a_line_may_lose_a_character() {
    let options = Options::for_max_input(4096);
    let flags = |source: &str, operations: Vec<Operation>| -> Vec<(String, bool)> {
        let recipe = Recipe::new(EDITION, operations).unwrap();
        let cleaned = clean(&recipe, &prose(), source, &options).unwrap();
        let view = cleaned_changes(&cleaned, &options).unwrap().unwrap();
        view.iter()
            .map(|change| (escape(change.removed()), change.may_stand_for_character()))
            .collect()
    };
    let remove = |list: &[char]| vec![Remove(scalars(list))];
    // U+0003 for a `]` in text copied from a PDF, before a space.
    assert_eq!(
        flags("[3\u{0003} on pp. 12", remove(&['\u{0003}'])),
        [("<U+0003>".to_owned(), true)]
    );
    // BEL between cells glues them; BEL before the line feed does not.
    assert_eq!(
        flags("Cell A\u{0007}Cell B\u{0007}\n", remove(&['\u{0007}'])),
        [
            ("<U+0007>".to_owned(), true),
            ("<U+0007>".to_owned(), false)
        ]
    );
    // A tab between columns, removed or replaced with a space.
    assert_eq!(
        flags("Ada\tAnalyst\n", vec![Remove(Selector::Controls)]),
        [
            ("<U+0009>".to_owned(), true),
            ("<U+000A>".to_owned(), false)
        ]
    );
    assert_eq!(
        flags(
            "Ada\tAnalyst\n",
            vec![Replace(scalars(&['\t']), " ".into())]
        ),
        [("<U+0009>".to_owned(), false)]
    );
    // A form feed between a line's end and a line feed, and a control between two spaces.
    assert_eq!(
        flags(
            "state.\u{000C}\nnext \u{0003} x\n",
            remove(&['\u{000C}', '\u{0003}'])
        ),
        [
            ("<U+000C>".to_owned(), false),
            ("<U+0003>".to_owned(), false)
        ]
    );
}
