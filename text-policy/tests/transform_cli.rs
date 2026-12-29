//! `text-inspect clean`, the change list of every policy check, the clean line a refusal
//! suggests, and `compare`'s classified differences, run through the command.
#![cfg(all(feature = "edition-u18", feature = "emoji-data"))]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod support {
    #[allow(dead_code)]
    pub mod inspector;
}

use std::path::PathBuf;
use std::process::Output;

use support::inspector::{Json, command, pipe};
use text_policy::transform::{Recipe, clean};
use text_policy::{Options, Policy};

/// The cleanup tester's samples (field trial E), with invisible characters escaped.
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

const MARKDOWN: &[&str] = &[
    "--policy",
    "prose",
    "--permit",
    "controls-except-lf",
    "--reject",
    "controls-except-tab-lf",
    "--repair",
    "soft-hyphens",
    "--repair",
    "hyphen-variants",
    "--permit",
    "line-end-whitespace",
];

fn commit() -> Vec<&'static str> {
    MARKDOWN[..MARKDOWN.len() - 2].to_vec()
}

fn text(output: &Output) -> &str {
    std::str::from_utf8(&output.stdout).unwrap()
}

/// Everything a run said, for an assertion's message: a failure that went to standard error
/// would otherwise show as an empty message.
fn shown(output: &Output) -> String {
    format!(
        "status: {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn first_line(text: &str) -> &str {
    text.split_inclusive('\n').next().unwrap()
}

/// The policy the command builds from `policy` options, read back from its pinned string.
fn policy(policy: &[&str]) -> Policy {
    let output = command()
        .arg("--print-policy-string")
        .args(policy)
        .output()
        .unwrap();
    Policy::parse(text(&output).trim_end()).unwrap()
}

/// The library's accepted text for a cleaning the command was asked for with `ops`.
fn library(policy_args: &[&str], recipe: &str, source: &str) -> String {
    let policy = policy(policy_args);
    let recipe: Recipe = format!("tx-experimental-1:{}:{recipe}", policy.edition().id())
        .parse()
        .unwrap();
    let cleaned = clean(&recipe, &policy, source, &Options::for_max_input(4096)).unwrap();
    cleaned.accepted().unwrap().as_str().to_owned()
}

/// Every source into every destination: the command writes exactly the text the library
/// accepts, and the policy accepts it.
#[test]
fn the_cleanup_matrix_writes_what_the_library_accepts() {
    let markdown = MARKDOWN.to_vec();
    let commit = commit();
    let label = vec!["--policy", "label"];
    let cases: &[(&str, &[&str], &[&str], &str)] = &[
        (
            PDF,
            &markdown,
            &[
                "--remove",
                "U+000C",
                "--replace",
                "U+0003=U+005D",
                "--nfkc",
                "--collapse-spaces",
            ],
            "remove=U+000C,replace=U+0003>U+005D,nfkc,collapse-spaces",
        ),
        (
            PDF,
            &commit,
            &[
                "--remove",
                "U+000C",
                "--replace",
                "U+0003=U+005D",
                "--nfkc",
                "--collapse-spaces",
            ],
            "remove=U+000C,replace=U+0003>U+005D,nfkc,collapse-spaces",
        ),
        (first_line(PDF), &label, &[], ""),
        (
            WORD,
            &markdown,
            &["--replace", "U+2028=LF"],
            "replace=U+2028>U+000A",
        ),
        (
            WORD,
            &commit,
            &["--replace", "U+2028=LF", "--ascii-punctuation"],
            "replace=U+2028>U+000A,ascii-punctuation",
        ),
        (
            first_line(WORD),
            &label,
            &["--ascii-punctuation"],
            "ascii-punctuation",
        ),
        (WEB, &commit, &["--ascii-punctuation"], "ascii-punctuation"),
        (
            first_line(WEB),
            &label,
            &["--ascii-punctuation"],
            "ascii-punctuation",
        ),
        (
            EMAIL,
            &commit,
            &["--ascii-punctuation"],
            "ascii-punctuation",
        ),
        (CELLS, &markdown, &[], ""),
        (
            CELLS,
            &label,
            &["--replace", "U+0009=SPACE"],
            "replace=U+0009>U+0020",
        ),
        (
            VT,
            &["--policy", "prose"],
            &["--replace", "U+0007=SPACE", "--replace", "U+000B=LF"],
            "replace=U+0007>U+0020,replace=U+000B>U+000A",
        ),
        (
            VT,
            &label,
            &[
                "--replace",
                "U+0007=SPACE",
                "--replace",
                "U+000B=LF",
                "--replace",
                "U+000A=SPACE",
                "--collapse-spaces",
            ],
            "replace=U+0007>U+0020,replace=U+000B>U+000A,replace=U+000A>U+0020,collapse-spaces",
        ),
        (
            WEB,
            &["--policy", "prose"],
            &["--replace", "U+0009=SPACE"],
            "replace=U+0009>U+0020",
        ),
    ];
    for &(source, policy_args, ops, recipe) in cases {
        let mut args = vec!["clean"];
        args.extend_from_slice(policy_args);
        args.extend_from_slice(ops);
        args.extend(["--write", "-"]);
        let output = pipe(&args, source.as_bytes());
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert_eq!(
            text(&output),
            library(policy_args, recipe, source),
            "{args:?}"
        );
    }
}

#[test]
fn a_clean_preview_lists_each_change_in_position_order_and_writes_nothing() {
    let output = pipe(
        &[
            "clean",
            "--policy",
            "prose",
            "--remove",
            "U+0003+U+000C",
            "--stdin-filename",
            "pdf.txt",
            "-",
        ],
        PDF.as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        text(&output),
        "pdf.txt: prose: accepted after cleaning: 3 changes (the output differs)\n\
         pdf.txt:2:25: change[--remove U+0003+U+000C]: removed U+0003 END OF TEXT; may have stood \
         for a character, in \"... system was tuned [1[[\\u{0003}]] and the e\u{FB00}ect of ...\"; \
         consider --replace\n\
         pdf.txt:4:1: change[--remove U+0003+U+000C]: removed U+000C FORM FEED (FF)\n\
         pdf.txt:4:43: change[line-end-whitespace]: removed 2 x U+0020 SPACE\n  \
         preview only: nothing written; add -o PATH or --in-place to write the accepted text\n"
    );
}

#[test]
fn a_cleaning_the_policy_still_refuses_is_located_in_the_original_and_writes_nothing() {
    let output = pipe(
        &[
            "clean",
            "--policy",
            "prose",
            "--remove",
            "U+0003",
            "--stdin-filename",
            "pdf.txt",
            "-",
        ],
        PDF.as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output),
        "pdf.txt: prose: refused after cleaning: 1 place\n\
         pdf.txt:2:25: change[--remove U+0003]: removed U+0003 END OF TEXT; may have stood for a \
         character, in \"... system was tuned [1[[\\u{0003}]] and the e\u{FB00}ect of ...\"; \
         consider --replace\n\
         pdf.txt:4:1: error[controls-except-tab-lf]: U+000C FORM FEED (FF)\n  \
         to preview a cleaning: text-inspect clean --policy prose --remove U+0003 --remove U+000C pdf.txt\n  \
         nothing written: the policy refuses the cleaned text\n"
    );
    let json = pipe(
        &[
            "clean", "--policy", "prose", "--remove", "U+0003", "--detail", "--format", "json", "-",
        ],
        PDF.as_bytes(),
    );
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("operation").text(), "clean");
    assert_eq!(report.field("outcome").text(), "refuse");
    assert!(report.field("recipe").text().ends_with(":remove=U+0003"));
    assert!(!report.field("proposed").text().contains('\u{0003}'));
    assert_eq!(report.field("changes").field("total").num(), 1);
    assert!(report.get("accepted").is_none());
}

#[test]
fn every_policy_check_lists_its_changes_in_plain_words() {
    let output = pipe(
        &["--policy", "label", "-"],
        "\u{FEFF}\r\u{200C}e".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    let lines: Vec<&str> = text(&output).lines().skip(1).collect();
    assert_eq!(
        lines,
        [
            "<stdin>:1:1: change[paste-debris]: removed U+FEFF ZERO WIDTH NO-BREAK SPACE, at the \
             start, where a file's encoding signature stands, which this policy reads as text",
            "<stdin>:1:2: change[cr, outer-whitespace]: removed U+000D CARRIAGE RETURN (CR)",
            "<stdin>:1:3: change[paste-debris]: removed U+200C ZERO WIDTH NON-JOINER",
            "  the accepted text differs from the input: write it with -o PATH or --write",
        ]
    );
    assert!(!text(&output).contains("(spelling)"));
    let json = pipe(
        &["--policy", "label", "--format", "json", "-"],
        "a\u{00A0}b".as_bytes(),
    );
    let report = Json::parse(&json.stdout);
    let change = &report.field("changes").field("items").list()[0];
    assert_eq!(change.field("removed").text(), "\u{00A0}");
    assert_eq!(change.field("replacement").text(), " ");
    assert_eq!(change.field("precision").text(), "exact");
}

/// `path` as one word of the command line the CLI suggests: bare when plain, else in single quotes.
fn shell_word(path: &std::path::Path) -> String {
    let word = path.to_str().unwrap();
    let plain = word
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_./=@+:,".contains(&b));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("integrity-clean-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// The suggested command is runnable: run as given, it previews a cleaning the policy accepts.
/// A control inside a line, which may have stood for a character, is replaced, not deleted, and
/// nothing the policy accepts, such as a ligature, is changed.
#[test]
fn a_refusal_suggests_a_clean_command_that_runs() {
    let path = scratch("pdf.txt");
    std::fs::write(&path, PDF).unwrap();
    let output = command()
        .args(["--policy", "prose"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let line = text(&output)
        .lines()
        .find_map(|line| line.strip_prefix("  to preview a cleaning: text-inspect "))
        .unwrap();
    assert_eq!(
        line,
        format!(
            "clean --policy prose --remove U+000C --replace U+0003=SPACE {}",
            shell_word(&path)
        )
    );
    // A shell would read the quoted path back as the path itself.
    let words = line.strip_suffix(&shell_word(&path)).unwrap();
    let preview = command()
        .args(words.split_whitespace())
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(preview.status.code(), Some(0), "{}", shown(&preview));
    assert!(text(&preview).contains(": prose: accepted after cleaning"));

    // The README's incident and the RLO name each get the selector that removes them.
    for (input, wanted) in [
        (
            "echo hi\u{0003} && rm -rf foo\n",
            "--replace U+0003=SPACE -",
        ),
        ("line\n\u{0003}\n", "--remove U+0003 -"),
        ("Invoice_\u{202E}fdp.exe", "--remove direction-controls -"),
        ("a\u{2028}b", "--replace U+2028=LF -"),
        // A cell mark separates words, so the hint replaces it rather than joining them.
        ("Cell A\u{0007}Cell B\n", "--replace U+0007=SPACE -"),
    ] {
        let output = pipe(&["--policy", "prose", "-"], input.as_bytes());
        assert!(
            text(&output).contains(&format!(
                "to preview a cleaning, give the same text on standard input to: text-inspect clean \
                 --policy prose {wanted}"
            )),
            "{}",
            shown(&output)
        );
    }
    // A refusal no selector fixes suggests nothing.
    let output = pipe(
        &["--policy", "label", "--allow", "latin-text", "-"],
        "\u{0436}".as_bytes(),
    );
    assert!(
        !text(&output).contains("to preview a cleaning"),
        "{}",
        shown(&output)
    );
}

/// The two meaning-preserving repairs as a reader meets them: `label` writes an acute accent
/// between letters as an apostrophe, a pack's refusal of one suggests the repair, and a pack's
/// refusal of vertical parentheses suggests `--fold-width`, whose preview gives `(` and `)`. The
/// review notes each as a compatibility character and warns about neither.
#[test]
fn accents_and_vertical_forms_are_repaired_or_suggested_with_a_command_that_runs() {
    let repaired = pipe(&["--policy", "label", "-"], "don\u{00B4}t".as_bytes());
    assert_eq!(repaired.status.code(), Some(0), "{}", shown(&repaired));
    assert!(
        text(&repaired).contains(
            "<stdin>:1:4: change[apostrophe-variants]: replaced U+00B4 ACUTE ACCENT with U+2019 \
             RIGHT SINGLE QUOTATION MARK"
        ),
        "{}",
        shown(&repaired)
    );
    let written = pipe(
        &["--policy", "label", "--write", "-"],
        "it\u{00B4}s".as_bytes(),
    );
    assert_eq!(
        written.stdout,
        "it\u{2019}s".as_bytes(),
        "{}",
        shown(&written)
    );
    // Not between two letters, the accent is itself: label leaves it.
    for input in ["\u{00B4}a", "a \u{00B4}", "\u{00B4}"] {
        let left = pipe(&["--policy", "label", "--write", "-"], input.as_bytes());
        assert_eq!(left.stdout, input.as_bytes(), "{}", shown(&left));
    }

    let refused = pipe(
        &["--policy-string", "prose:latin-text", "-"],
        "don\u{00B4}t".as_bytes(),
    );
    assert_eq!(refused.status.code(), Some(1), "{}", shown(&refused));
    let hint = "  to preview a cleaning, give the same text on standard input to: text-inspect clean \
                --policy-string prose:latin-text --repair apostrophe-variants -";
    assert!(text(&refused).contains(hint), "{}", shown(&refused));
    let preview = pipe(
        &[
            "clean",
            "--policy-string",
            "prose:latin-text",
            "--repair",
            "apostrophe-variants",
            "-",
        ],
        "don\u{00B4}t".as_bytes(),
    );
    assert_eq!(preview.status.code(), Some(0), "{}", shown(&preview));
    assert!(text(&preview).contains("accepted after cleaning: 1 change"));
    // An accent at a word start has no repair to suggest.
    let alone = pipe(
        &["--policy-string", "prose:latin-text", "-"],
        "\u{00B4}a".as_bytes(),
    );
    assert!(
        !text(&alone).contains("to preview a cleaning"),
        "{}",
        shown(&alone)
    );

    let vertical = "\u{FE35}\u{5C71}\u{7530}\u{FE36}";
    let refused = pipe(
        &["--policy-string", "prose:east-asian-text", "-"],
        vertical.as_bytes(),
    );
    assert_eq!(refused.status.code(), Some(1), "{}", shown(&refused));
    let hint = "  to preview a cleaning, give the same text on standard input to: text-inspect clean \
                --policy-string prose:east-asian-text --fold-width -";
    assert!(text(&refused).contains(hint), "{}", shown(&refused));
    let written = pipe(
        &[
            "clean",
            "--policy-string",
            "prose:east-asian-text",
            "--fold-width",
            "--write",
            "-",
        ],
        vertical.as_bytes(),
    );
    assert_eq!(written.status.code(), Some(0), "{}", shown(&written));
    assert_eq!(
        written.stdout,
        "(\u{5C71}\u{7530})".as_bytes(),
        "{}",
        shown(&written)
    );

    for (input, first) in [
        ("don\u{00B4}t", "U+00B4 ACUTE ACCENT at 1:4"),
        (
            vertical,
            "U+FE35 PRESENTATION FORM FOR VERTICAL LEFT PARENTHESIS at 1:1",
        ),
    ] {
        let review = pipe(&["-"], input.as_bytes());
        assert_eq!(review.status.code(), Some(0), "{}", shown(&review));
        assert!(
            text(&review).contains("no inspection warnings"),
            "{}",
            shown(&review)
        );
        assert!(
            text(&review).contains("Typography: Compatibility character ("),
            "{}",
            shown(&review)
        );
        assert!(text(&review).contains(first), "{}", shown(&review));
    }
}

// Replacing a file needs its links and identity, which this platform shows.
#[cfg(unix)]
#[test]
fn clean_writes_with_output_and_in_place_and_refuses_bad_recipes() {
    let source = scratch("word.txt");
    let written = scratch("word-clean.txt");
    std::fs::write(&source, WORD).unwrap();
    let _ = std::fs::remove_file(&written);
    let output = command()
        .args(["clean", "--policy", "prose", "--replace", "U+2028=LF", "-o"])
        .arg(&written)
        .arg(&source)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", shown(&output));
    let cleaned = std::fs::read_to_string(&written).unwrap();
    assert!(!cleaned.contains('\u{2028}') && !cleaned.contains('\r'));
    let output = command()
        .args([
            "clean",
            "--policy",
            "prose",
            "--replace",
            "U+2028=LF",
            "--in-place",
        ])
        .arg(&source)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(std::fs::read_to_string(&source).unwrap(), cleaned);
    let again = command()
        .args(["--policy", "prose"])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        text(&again).contains("requirements met"),
        "{}",
        shown(&again)
    );

    // Malformed input is refused at decoding, before any transform, never replaced.
    let output = pipe(
        &["clean", "--policy", "prose", "--remove", "controls", "-"],
        b"a\xFFb",
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output).contains("refused at ingress"),
        "{}",
        shown(&output)
    );
}

/// `clean` with a policy and no transform previews the policy's own repairs, and
/// `--require-unchanged` makes a preview that would change the text fail.
#[test]
fn clean_without_a_transform_previews_the_policys_repairs() {
    let crlf = b"line1\r\nline2\r\n";
    let output = pipe(&["clean", "--policy", "prose", "-"], crlf);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        text(&output),
        "<stdin>: prose: accepted after cleaning: 2 changes (the output differs)\n\
         <stdin>:1:6: change[cr]: replaced U+000D CARRIAGE RETURN (CR), U+000A LINE FEED (LF) with U+000A LINE FEED (LF)\n\
         <stdin>:2:6: change[cr]: replaced U+000D CARRIAGE RETURN (CR), U+000A LINE FEED (LF) with U+000A LINE FEED (LF)\n  \
         preview only: nothing written; add -o PATH or --in-place to write the accepted text\n"
    );
    let output = pipe(
        &["clean", "--policy", "prose", "--require-unchanged", "-"],
        crlf,
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        first_line(text(&output))
            .contains(": prose: refused by --require-unchanged: the cleaning changes 2 places\n"),
        "{}",
        shown(&output)
    );
    let report = Json::parse(
        &pipe(
            &[
                "clean",
                "--policy",
                "prose",
                "--require-unchanged",
                "--format",
                "json",
                "-",
            ],
            crlf,
        )
        .stdout,
    );
    assert_eq!(report.field("outcome").text(), "changed");
    // A transform that changes the text counts, as a repair does.
    let output = pipe(
        &[
            "clean",
            "--policy",
            "prose",
            "--remove",
            "U+0041",
            "--require-unchanged",
            "-",
        ],
        b"xAy\n",
    );
    assert_eq!(output.status.code(), Some(1));
    for args in [
        &["clean", "--policy", "prose", "-"][..],
        &["clean", "--policy", "prose", "--require-unchanged", "-"][..],
    ] {
        let output = pipe(args, b"ok\n");
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert!(
            text(&output).contains(": prose: requirements met; the cleaning changes nothing\n"),
            "{}",
            shown(&output)
        );
        assert!(text(&output).ends_with("  unchanged: nothing to write\n"));
    }
}

#[test]
fn compare_classifies_each_difference_with_both_locations() {
    let before = scratch("before.txt");
    let after = scratch("after.txt");
    std::fs::write(&before, "Free\u{200B} gift\u{00A0}card\r\nok\n").unwrap();
    std::fs::write(&after, "Free gift card\nok\n").unwrap();
    let output = command()
        .current_dir(before.parent().unwrap())
        .args(["compare", "before.txt", "after.txt"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output),
        "before.txt, after.txt: compare: bytes differ at byte 4 | 3 differences: 2 removals, 1 \
         replacement\n  \
         before 1:5, after 1:5: removed U+200B ZERO WIDTH SPACE\n  \
         before 1:11, after 1:10: replaced U+00A0 NO-BREAK SPACE with U+0020 SPACE\n  \
         before 1:16, after 1:15: removed U+000D CARRIAGE RETURN (CR)\n"
    );
    // Equality is still byte equality: canonically equivalent texts differ.
    std::fs::write(&before, "e\u{0301}").unwrap();
    std::fs::write(&after, "\u{00E9}").unwrap();
    let output = command()
        .arg("compare")
        .arg(&before)
        .arg(&after)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    // A large reordering past the alignment bound is one coarse region.
    let a: String = (0..3000)
        .map(|i| if i % 2 == 0 { 'a' } else { 'b' })
        .collect();
    let b: String = (0..3000)
        .map(|i| if i % 3 == 0 { 'a' } else { 'c' })
        .collect();
    std::fs::write(&before, a).unwrap();
    std::fs::write(&after, b).unwrap();
    let output = command()
        .args(["compare", "--format", "json"])
        .arg(&before)
        .arg(&after)
        .output()
        .unwrap();
    let report = Json::parse(&output.stdout);
    let differences = report.field("differences");
    assert_eq!(differences.field("total").num(), 1);
    assert!(matches!(differences.field("coarse"), Json::Bool(true)));
}

/// The exact size of a file over the input cap is in its not-evaluated line; standard input
/// has no size to give.
#[test]
fn an_input_over_the_cap_gives_its_size_when_it_is_a_file() {
    let path = scratch("big.txt");
    std::fs::write(&path, "x".repeat(40)).unwrap();
    let output = command()
        .args(["--policy", "prose", "--input-bytes", "16"])
        .arg(&path)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert!(
        text(&output).contains(
            "not evaluated: 40 bytes, longer than the 16-byte input cap; to \
                                check it, raise --input-bytes to at least 40"
        ),
        "{}",
        shown(&output)
    );
    let output = pipe(
        &["--policy", "prose", "--input-bytes", "16", "-"],
        &[b'x'; 40],
    );
    assert!(
        text(&output).contains(
            "not evaluated: longer than the 16-byte input cap; to check it, \
                                raise --input-bytes\n"
        ),
        "{}",
        shown(&output)
    );
}

/// A removed control inside a line may have stood for a character, and the change line says so;
/// one before a line feed does not.
#[test]
fn a_removed_control_inside_a_line_says_it_may_have_stood_for_a_character() {
    let output = pipe(
        &["clean", "--policy", "prose", "--remove", "U+0007"],
        b"Cell A\x07Cell B\x07\n",
    );
    let report = text(&output);
    assert!(
        report.contains(
            "<stdin>:1:7: change[--remove U+0007]: removed U+0007 BELL; may have stood for a \
             character, in \"Cell A[[\\u{0007}]]Cell B\\u{0007}\"; consider --replace\n"
        ),
        "{report}"
    );
    assert!(
        report.contains("<stdin>:1:14: change[--remove U+0007]: removed U+0007 BELL\n"),
        "{report}"
    );
}

/// A byte-order mark at the start of a file checked literally says to read it as the encoding
/// signature, as source does by default.
#[test]
fn a_leading_byte_order_mark_says_to_strip_it_as_a_signature() {
    let output = pipe(
        &["--policy", "source", "--bom", "text", "--detail"],
        "\u{FEFF}# readme\n".as_bytes(),
    );
    let report = text(&output);
    assert!(
        report.contains(
            "what to do: Check the file's bytes with a policy that reads it as the encoding \
             signature, as the preset for source files does"
        ),
        "{report}"
    );
    let output = pipe(&["--policy", "source"], "\u{FEFF}# readme\n".as_bytes());
    assert_eq!(output.status.code(), Some(0), "{}", shown(&output));
}
