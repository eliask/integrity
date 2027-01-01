#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;

mod support {
    pub mod inspector;
}
use std::io::Write;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};
use support::inspector::{Json, command, pipe};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/inspector");

/// A path as the CLI shows it: each backslash escaped as `\\`, which introduces `\u{...}` escapes.
fn shown_path(path: &std::path::Path) -> String {
    path.to_str().unwrap().replace('\\', "\\\\")
}

/// The platform's message for a missing file, as the CLI passes it through: without the
/// " (os error N)" the standard library appends.
fn missing_message() -> String {
    let error = std::fs::File::open(temp_file("no-such-file"))
        .unwrap_err()
        .to_string();
    error
        .rsplit_once(" (os error ")
        .map_or(error.clone(), |(message, _)| message.to_owned())
}

fn temp_file(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("integrity-cli-{}-{name}", std::process::id()))
}

fn run_with_stdin_open(args: &[&str], input: &[u8]) -> Output {
    let mut child = command()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input).unwrap();
    stdin.flush().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "text-inspect waited past EOF");
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(stdin);
    child.wait_with_output().unwrap()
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

/// The violations a refusal lists.
fn violations(report: &Json) -> &[Json] {
    report
        .field("refusal")
        .field("violations")
        .field("items")
        .list()
}

fn first_violation(report: &Json) -> &Json {
    violations(report).first().unwrap()
}

/// The rules a refusal counts violations against.
fn counted_rules(report: &Json) -> Vec<&str> {
    report
        .field("refusal")
        .field("counts")
        .list()
        .iter()
        .filter_map(|entry| entry.field("subject").get("rule").map(Json::text))
        .collect()
}

#[test]
fn cli_checks_packs_and_reports_the_preset_label_and_pack_ids() {
    let args = [
        "--allow",
        "latin-text",
        "--policy",
        "prose",
        "--allow",
        "latin-text",
        "--format=json",
    ];
    let output = pipe(&args, "Hyvää päivää!".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("schema").num(), 10);
    assert_eq!(report.field("operation").text(), "admit");
    assert_eq!(report.field("label").text(), "prose (latin-text)");
    assert_eq!(report.field("outcome").text(), "pass");
    let policy = report.field("policy");
    assert_eq!(policy.field("semantics").text(), "core@1");
    assert!(policy.get("label").is_none());
    assert!(policy.field("limits").list().is_empty());
    assert_eq!(policy.field("bom").text(), "text");
    assert_eq!(policy.field("repertoire").field("mode").text(), "packs");
    let packs = policy.field("repertoire").field("packs").list();
    assert!(packs.iter().map(Json::text).eq(["latin-text@1"]));

    let output = pipe(&[&args[..], &["--limit", "scalars=2"]].concat(), b"abc");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("label").text(),
        "prose, modified (latin-text, at most 2 scalars)"
    );
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(
        report.field("refusal").field("at").field("stage").text(),
        "output"
    );
    let reason = first_violation(&report).field("reason");
    assert_eq!(reason.field("kind").text(), "limit");
    assert_eq!(reason.field("unit").text(), "scalars");
    assert_eq!(reason.field("direction").text(), "max");
    assert_eq!(reason.field("bound").num(), 2);
    assert_eq!(reason.field("actual").num(), 3);
    assert_eq!(
        first_violation(&report)
            .field("location")
            .field("kind")
            .text(),
        "whole_field"
    );

    let output = pipe(
        &["--allow", "latin-text", "--format=json"],
        "pаri".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("label").text(),
        "Writing systems only (latin-text)"
    );
    let first = first_violation(&report);
    assert_eq!(first.field("reason").field("kind").text(), "repertoire");
    assert_eq!(first.field("location").field("span").span(), 1..3);
    assert_eq!(
        first.field("reason").field("match").field("name").text(),
        "CYRILLIC SMALL LETTER A"
    );
    let human = pipe(&["--allow", "latin-text"], "pаri".as_bytes());
    assert!(
        text(&human).starts_with(
            "<stdin>: Writing systems only (latin-text): refused: 1 place\n  \
             Review of the original input: 1 warning (run text-inspect -).\n\
             <stdin>:1:2: error[repertoire]: U+0430 CYRILLIC SMALL LETTER A outside the selected \
             repertoire; --allow cyrillic-text adds Cyrillic, or accept any writing system\n"
        ),
        "{}",
        shown(&human)
    );

    let output = pipe(
        &[
            "--policy",
            "prose",
            "--allow",
            "latin-text",
            "--allow",
            "east-asian-text",
            "--format=json",
        ],
        "Latin\u{3000}text".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert!(
        report
            .field("policy")
            .field("repertoire")
            .field("packs")
            .list()
            .iter()
            .map(Json::text)
            .eq(["east-asian-text@1", "latin-text@1"])
    );
    let first = first_violation(&report);
    assert_eq!(first.field("location").field("span").span(), 5..8);
    let matched = first.field("reason").field("match");
    assert_eq!(matched.field("name").text(), "IDEOGRAPHIC SPACE");
    assert_eq!(matched.field("kind").text(), "ideographic_space_context");

    // --reject and --repair change single rules of a preset; the label follows the rules.
    let output = pipe(
        &[
            "--policy",
            "prose",
            "--allow",
            "latin-text",
            "--reject",
            "line-end-whitespace",
            "--format=json",
        ],
        b"a \n",
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("label").text(),
        "prose, modified (rejects line-end-whitespace, latin-text)"
    );
    assert_eq!(
        first_violation(&report)
            .field("reason")
            .field("rule")
            .text(),
        "line-end-whitespace@1"
    );
    let output = pipe(
        &["--policy", "label", "--repair", "non-nfc", "--format=json"],
        b"Hello",
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("label").text(), "label");
    // Without --allow the repertoire is unrestricted.
    let implicit = pipe(
        &["--policy", "label", "--repair", "non-nfc", "--format=json"],
        b"Hello",
    );
    assert_eq!(implicit.stdout, output.stdout);

    let output = pipe(&["--allow", "latin"], b"");
    assert_eq!(output.status.code(), Some(2));
    assert!(
        std::str::from_utf8(&output.stderr)
            .unwrap()
            .contains("invalid value"),
        "expected `invalid value` in stderr `{}`",
        std::str::from_utf8(&output.stderr).unwrap()
    );
}

/// JSON carries a policy file's path and an input's path as they are; only the human report
/// escapes a backslash. Unix permits a backslash in a file name, so this runs everywhere the
/// path on Windows would show one.
#[cfg(unix)]
#[test]
fn json_carries_paths_with_backslashes_as_they_are() {
    let policy_path = temp_file("back\\slash.tp1");
    let input_path = temp_file("back\\slash.txt");
    let pinned = text_policy::PolicyBuilder::new(text_policy::Edition::U18)
        .preset(text_policy::PresetId::PROSE)
        .build()
        .unwrap();
    std::fs::write(&policy_path, pinned.as_str()).unwrap();
    std::fs::write(&input_path, "ok\n").unwrap();
    let (policy, input) = (policy_path.to_str().unwrap(), input_path.to_str().unwrap());

    let json = command()
        .args(["--policy", policy, "--format=json", input])
        .output()
        .unwrap();
    assert_eq!(json.status.code(), Some(0));
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("label").text(), policy);
    assert_eq!(report.field("path").text(), input);

    let human = command()
        .args(["--policy", policy, input])
        .output()
        .unwrap();
    let words = text(&human);
    assert!(words.contains(&shown_path(&input_path)), "{words}");
    assert!(words.contains(&shown_path(&policy_path)), "{words}");
    assert!(!words.contains(policy), "{words}");
    let _ = std::fs::remove_file(policy_path);
    let _ = std::fs::remove_file(input_path);
}

#[test]
fn cli_loads_policy_files_and_rejects_conflicting_flags() {
    use text_policy::{Action, LimitBounds, PolicyBuilder, PresetId, Repertoire, RuleId, Unit};

    let policy_path = temp_file("policy.tp1");
    let pinned = PolicyBuilder::new(text_policy::Edition::U18)
        .repertoire(Repertoire::packs(text_policy::PackId::LATIN_TEXT.into()))
        .action(RuleId::CR, Action::Repair)
        .action(RuleId::NON_NFC, Action::Repair)
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF, Action::Reject)
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(2),
                max: Some(5),
            },
        )
        .build()
        .unwrap();
    std::fs::write(&policy_path, pinned.as_str()).unwrap();
    let path_str = policy_path.to_str().unwrap();

    let output = pipe(
        &["--policy", path_str, "--format=json"],
        "a\re\u{0301}".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("schema").num(), 10);
    // A policy file is named by its file.
    assert_eq!(report.field("label").text(), path_str);
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("repair_count").num(), 2);
    assert_eq!(report.field("accepted").field("repairs").list().len(), 2);
    let policy = report.field("policy");
    assert_eq!(policy.field("policy_string").text(), pinned.as_str());
    let limits = policy.field("limits").list();
    assert_eq!(limits.len(), 1);
    let graphemes = limits.first().unwrap();
    assert_eq!(graphemes.field("unit").text(), "graphemes");
    assert_eq!(graphemes.field("min").num(), 2);
    assert_eq!(graphemes.field("max").num(), 5);

    // A minimum not met, from a policy file.
    let output = pipe(&["--policy", path_str, "--format=json"], b"x");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let reason = first_violation(&report).field("reason");
    assert_eq!(reason.field("kind").text(), "limit");
    assert_eq!(reason.field("direction").text(), "min");
    assert_eq!(reason.field("unit").text(), "graphemes");

    // A policy file may end with one newline, and a preset's policy reports the preset.
    let label = PolicyBuilder::new(text_policy::Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(text_policy::PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    std::fs::write(&policy_path, format!("{label}\n")).unwrap();
    let output = pipe(&["--policy", path_str, "--format=json"], b"Hello");
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "admit");
    assert_eq!(report.field("label").text(), path_str);

    // Modifiers change a policy file's policy after it is read, whatever their order, and the
    // label says it was modified.
    let output = pipe(
        &[
            "--reject",
            "emoji",
            "--policy",
            path_str,
            "--limit",
            "bytes=8",
            "--format=json",
        ],
        b"Hello",
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("label").text(),
        "label, modified (rejects emoji, latin-text, at most 8 bytes)"
    );
    assert!(
        report
            .field("policy")
            .field("policy_string")
            .text()
            .contains(",bytes=..8,")
    );

    // Two bases, contradicting modifiers and double stdin are rejected with exit code 2.
    for (args, expected) in [
        (
            &["--policy", path_str, "--policy", "label"][..],
            "--policy and --policy both give a base policy",
        ),
        (
            &["--policy", path_str, "--reject", "cr", "--permit", "cr"][..],
            "--reject cr and --permit cr contradict each other",
        ),
        (
            &["--policy", path_str, "--bom", "text", "--bom", "text"][..],
            "--bom is given twice",
        ),
        (
            &["--policy", "-", "-"][..],
            "standard input can be read once",
        ),
    ] {
        let output = pipe(args, b"");
        assert_eq!(output.status.code(), Some(2));
        let stderr = std::str::from_utf8(&output.stderr).unwrap();
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }

    let _ = std::fs::remove_file(policy_path);
}

#[test]
fn measure_operation_reports_counts_invalid_encoding_and_an_input_over_its_cap() {
    let output = pipe(&["measure", "--format=json"], "Cafe\u{0301}".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("schema").num(), 10);
    assert_eq!(report.field("operation").text(), "measure");
    assert!(report.get("label").is_none());
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("counts").field("bytes").num(), 6);
    assert_eq!(report.field("counts").field("scalars").num(), 5);
    assert_eq!(report.field("counts").field("utf16_units").num(), 5);
    assert_eq!(report.field("counts").field("graphemes").num(), 4);
    assert!(report.get("inspection").is_none());

    let output = pipe(&["measure", "--format=json"], b"ok\xFF");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "measure");
    assert_eq!(report.field("outcome").text(), "invalid");
    assert!(report.get("counts").is_none());
    let failure = report.field("failure");
    assert_eq!(failure.field("location").field("span").span(), 2..3);
    assert_eq!(
        failure.field("reason").field("error").text(),
        "invalid_utf8"
    );

    let output = pipe(&["measure", "--input-bytes", "3", "--format=json"], b"abcd");
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "not-evaluated");
    assert_eq!(report.field("error").field("limit").num(), 3);
    assert!(report.get("counts").is_none());
}

#[test]
fn scalar_refusal_headlines_share_the_violation_names() {
    for (args, input, name, code) in [
        (
            &["--reject", "styled-alphanumerics"][..],
            '𝐀',
            "MATHEMATICAL BOLD CAPITAL A",
            "U+1D400",
        ),
        (
            &["--reject", "line-breaks"][..],
            '\u{2028}',
            "LINE SEPARATOR",
            "U+2028",
        ),
        (
            &["--reject", "invisibles"][..],
            '\u{FEFF}',
            "ZERO WIDTH NO-BREAK SPACE",
            "U+FEFF",
        ),
        (
            &["--allow", "latin-text"][..],
            '一',
            "CJK UNIFIED IDEOGRAPH-4E00",
            "U+4E00",
        ),
    ] {
        let mut buf = [0; 4];
        let input = input.encode_utf8(&mut buf);
        let output = pipe(args, input.as_bytes());
        assert_eq!(output.status.code(), Some(1));
        let line = text(&output)
            .lines()
            .skip(1)
            .find(|l| !l.starts_with("  Review of the original input"))
            .unwrap();
        assert!(line.contains(name), "{line}");
        assert!(line.contains(code), "{line}");
        let json = pipe(&[args, &["--format=json"]].concat(), input.as_bytes());
        assert_eq!(json.status.code(), Some(1));
        let report = Json::parse(&json.stdout);
        assert_eq!(
            first_violation(&report)
                .field("reason")
                .field("match")
                .field("name")
                .text(),
            name
        );
    }
}

#[test]
fn repaired_pass_reports_counts_and_can_write_output() {
    let input = "Cafe\u{0301}".as_bytes();
    let json = pipe(&["--repair", "non-nfc", "--format=json"], input);
    assert_eq!(json.status.code(), Some(0));
    let report = Json::parse(&json.stdout);
    let accepted = report.field("accepted");
    assert_eq!(accepted.field("counts").field("scalars").num(), 4);
    assert_eq!(accepted.field("counts").field("bytes").num(), 5);
    assert_eq!(accepted.field("repairs").list().len(), 1);
    assert_eq!(report.field("repair_count").num(), 1);
    assert!(report.get("output").is_none());

    // A zero findings cap lists no repair but keeps their number and the counts.
    let json = pipe(
        &["--repair", "non-nfc", "--findings", "0", "--format=json"],
        input,
    );
    assert_eq!(json.status.code(), Some(0));
    let report = Json::parse(&json.stdout);
    assert_eq!(
        report
            .field("accepted")
            .field("counts")
            .field("bytes")
            .num(),
        5
    );
    assert!(report.field("accepted").field("repairs").list().is_empty());
    assert_eq!(report.field("repair_count").num(), 1);

    let human = pipe(&["--repair", "non-nfc"], input);
    assert_eq!(
        text(&human),
        "<stdin>: Selected checks (repairs non-nfc): accepted with 1 repair (the output differs)\n<stdin>:1:4: change[non-nfc]: \
         replaced U+0065 LATIN SMALL LETTER E, U+0301 COMBINING ACUTE ACCENT with U+00E9 LATIN SMALL LETTER E WITH ACUTE, which looks the same, spelled in NFC\n\
         \x20 the accepted text differs from the input: write it with -o PATH or --write\n"
    );

    let output = pipe(&["--repair", "non-nfc", "--write"], input);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, "Café".as_bytes());
    // Standard output carries the accepted bytes, so the change lines -o prints go to standard
    // error, unless --quiet.
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert_eq!(
        stderr,
        "<stdin>: Selected checks (repairs non-nfc): accepted with 1 repair (the output differs) \
         | wrote 5 bytes to standard output\n<stdin>:1:4: change[non-nfc]: replaced U+0065 LATIN SMALL LETTER E, U+0301 COMBINING ACUTE ACCENT with U+00E9 LATIN SMALL LETTER E WITH ACUTE, which looks the same, spelled in NFC\n"
    );
    let quiet = pipe(&["--repair", "non-nfc", "--write", "--quiet"], input);
    assert_eq!(quiet.stdout, "Café".as_bytes());
    assert!(quiet.stderr.is_empty());
}

#[test]
fn a_refusal_keeps_the_refused_value_at_its_check_only_on_request() {
    let input = b"a\r\nb\x01";
    let args = [
        "--policy",
        "prose",
        "--allow",
        "latin-text",
        "--format=json",
    ];
    let output = pipe(&[&args[..], &["--detail"]].concat(), input);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "refuse");
    let refusal = report.field("refusal");
    assert_eq!(refusal.field("at").field("stage").text(), "candidate");
    let diagnostic = refusal.field("diagnostic");
    assert_eq!(diagnostic.field("at").field("stage").text(), "candidate");
    assert_eq!(diagnostic.field("text").text(), "a\nb\u{1}");
    assert!(report.get("output").is_none());

    let output = pipe(&args, input);
    let report = Json::parse(&output.stdout);
    assert!(report.field("refusal").get("diagnostic").is_none());

    // The refused value is the whole text at that check, so a human report shows it with
    // --full-source; --detail shows an excerpt around each violation.
    let human = pipe(&[&args[..4], &["--full-source"]].concat(), input);
    assert!(
        text(&human).contains("  Refused value at the candidate check  a\\u{000A}b\\u{0001}\n"),
        "{}",
        shown(&human)
    );
}

#[test]
fn whitespace_rule_details_show_only_matching_ranges() {
    let output = pipe(
        &[
            "--repair",
            "space-variants",
            "--repair",
            "line-end-whitespace",
            "--repair",
            "outer-whitespace",
            "--detail",
            "--format=json",
        ],
        " \u{00A0}x \n y ".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    let repairs = report.field("accepted").field("repairs").list();
    assert_eq!(repairs.len(), 4);
    assert!(repairs.iter().all(|rec| {
        rec.get("rule").is_some()
            && rec.get("before").is_some()
            && rec.get("source").is_some()
            && rec.get("surviving").is_some()
    }));
    assert_eq!(report.field("output").text(), "x\n y");
}

#[test]
fn report_headlines_and_json_match_golden_output() {
    for (args, file, name) in [
        (&["--detail"][..], "arabic.input", "arabic"),
        (
            &["--detail", "--reject", "direction-overrides"][..],
            "bidi.input",
            "bidi",
        ),
        (&["--detail"][..], "bidi.input", "bidi-inspect"),
        (
            &["--detail", "--reject", "tag-payloads"][..],
            "tags.input",
            "tags",
        ),
        (
            &["--detail", "target", "terminal-paste"][..],
            "pdf.input",
            "pdf",
        ),
        (&["--detail"][..], "invalid.input", "invalid"),
    ] {
        let mut text_cmd = command();
        text_cmd.current_dir(FIXTURES);
        text_cmd.args(args).arg(file);
        let output = text_cmd.output().unwrap();
        let expected_text = std::fs::read_to_string(format!("{FIXTURES}/{name}.stdout")).unwrap();
        assert_eq!(
            text(&output),
            expected_text,
            "human output mismatch for {name}"
        );

        let mut json_cmd = command();
        json_cmd.current_dir(FIXTURES);
        json_cmd.args(args).arg("--format=json").arg(file);
        let json = json_cmd.output().unwrap();
        let expected_json = std::fs::read_to_string(format!("{FIXTURES}/{name}.json")).unwrap();
        assert_eq!(
            Json::parse(&json.stdout),
            Json::parse(expected_json.as_bytes()),
            "json mismatch for {name}"
        );
    }

    let mut compare_text = command();
    compare_text.current_dir(FIXTURES);
    compare_text.args(["compare", "compare-before.input", "compare-after.input"]);
    let output = compare_text.output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output),
        std::fs::read_to_string(format!("{FIXTURES}/compare.stdout")).unwrap()
    );

    let mut compare_json = command();
    compare_json.current_dir(FIXTURES);
    compare_json.args([
        "--detail",
        "--format=json",
        "compare",
        "compare-before.input",
        "compare-after.input",
    ]);
    let json = compare_json.output().unwrap();
    assert_eq!(json.status.code(), Some(1));
    assert_eq!(
        Json::parse(&json.stdout),
        Json::parse(
            std::fs::read(format!("{FIXTURES}/compare.json"))
                .unwrap()
                .as_slice()
        )
    );
}

#[test]
fn each_conclusion_has_its_own_outcome_and_verdict() {
    let dir = temp_file("outcomes");
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a");
    let b = dir.join("b");
    std::fs::write(&a, b"abc").unwrap();
    std::fs::write(&b, b"abd").unwrap();
    // Every headline starts with what it is about: here both inputs.
    let compared = format!(
        "{}, {}: compare: bytes differ at byte 2",
        shown_path(&a),
        shown_path(&b)
    );
    let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
    for (args, input, outcome, verdict) in [
        (
            &["--reject", "controls"][..],
            &b"a\x01"[..],
            "refuse",
            "<stdin>: Selected checks (rejects controls): refused: 1 place\n",
        ),
        // A policy refuses malformed input at ingress: still a refusal.
        (
            &["--reject", "controls"][..],
            b"a\xFF",
            "refuse",
            "<stdin>: Selected checks (rejects controls): refused at ingress: 1 place\n",
        ),
        (&["compare", a, b][..], b"", "different", compared.as_str()),
        (
            &["--repair", "cr", "--require-unchanged"][..],
            b"a\rb",
            "changed",
            "<stdin>: Selected checks (repairs cr): refused by --require-unchanged: the policy repairs 1 \
             place",
        ),
        (
            &["target", "terminal-paste", "-"][..],
            b"a\x03",
            "attention",
            "<stdin>: terminal-paste: attention needed (interrupt at bytes 1..2)",
        ),
        (
            &["target", "terminal-output", "-"][..],
            b"a\rb",
            "attention",
            "<stdin>: terminal-output: attention needed (lone-cr at bytes 1..2)",
        ),
        (
            &[][..],
            "a\u{202E}b".as_bytes(),
            "attention",
            "<stdin>: review recommended: 1 warning location",
        ),
        (
            &[][..],
            b"a\xFF",
            "invalid",
            "<stdin>: malformed UTF-8 (invalid UTF-8 at bytes 1..2)",
        ),
        (
            &["measure"][..],
            b"a\xFF",
            "invalid",
            "<stdin>: measure: malformed UTF-8",
        ),
        (
            &["anatomy"][..],
            b"a\xFF",
            "invalid",
            "<stdin>: anatomy: decode failed",
        ),
    ] {
        let human = pipe(args, input);
        assert_eq!(human.status.code(), Some(1), "{args:?}");
        assert!(
            text(&human).starts_with(verdict),
            "{args:?}: {}",
            text(&human)
        );
        let json = pipe(&[args, &["--format=json"]].concat(), input);
        assert_eq!(json.status.code(), Some(1), "{args:?}");
        let report = Json::parse(&json.stdout);
        assert_eq!(report.field("outcome").text(), outcome, "{args:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reports_name_the_operation_and_the_label_once() {
    for (args, operation, label) in [
        (&["--policy", "label"][..], "admit", Some("label")),
        (
            &["--reject", "controls"][..],
            "admit",
            Some("Selected checks (rejects controls)"),
        ),
        (
            &["target", "terminal-output", "-"][..],
            "target",
            Some("terminal-output"),
        ),
        (
            &["target", "terminal-paste", "-"][..],
            "target",
            Some("terminal-paste"),
        ),
        (
            &["explain", "--policy", "label"][..],
            "explain",
            Some("label"),
        ),
        (&[][..], "inspect", None),
        (&["measure"][..], "measure", None),
        (&["anatomy"][..], "anatomy", None),
    ] {
        let json = pipe(&[args, &["--format=json"]].concat(), b"Hello");
        let report = Json::parse(&json.stdout);
        assert_eq!(report.field("schema").num(), 10, "{args:?}");
        assert_eq!(report.field("operation").text(), operation, "{args:?}");
        assert_eq!(report.get("label").map(Json::text), label, "{args:?}");

        // The headline names the label once.
        let human = pipe(args, b"Hello");
        let headline = text(&human).lines().next().unwrap();
        if let Some(label) = label {
            assert_eq!(headline.matches(label).count(), 1, "{headline}");
        }
    }
    let human = pipe(&["--policy", "label"], b"Hello");
    assert_eq!(text(&human), "<stdin>: label: requirements met\n");
}

#[test]
fn malformed_input_to_inspect_keeps_the_escaped_source() {
    let bytes = b"a\xFFb\x1B\xE2\x80\xAE";
    let output = pipe(&["--full-source", "--format=json"], bytes);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "invalid");
    let review = report.field("review");
    assert_eq!(review.field("outcome").text(), "invalid");
    assert_eq!(review.field("error").text(), "invalid_utf8");
    let ingress = review.field("ingress");
    assert_eq!(ingress.field("encoding").text(), "utf-8");
    assert_eq!(ingress.field("offset_unit").text(), "bytes");
    assert!(matches!(ingress.field("consumed_signature"), Json::Null));
    assert_eq!(review.field("location").field("span").span(), 1..2);
    assert!(review.get("locations").is_none());
    assert_eq!(report.field("source").text(), "a\\xFFb\\u{001B}\\u{202E}");

    let utf16 = pipe(
        &["--encoding", "utf16le", "--format=json"],
        b"a\x00\x00\xD8",
    );
    assert_eq!(utf16.status.code(), Some(1));
    let utf16_report = Json::parse(&utf16.stdout);
    let review16 = utf16_report.field("review");
    assert_eq!(review16.field("outcome").text(), "invalid");
    assert_eq!(review16.field("error").text(), "unpaired_high_surrogate");
    assert_eq!(
        review16.field("ingress").field("encoding").text(),
        "utf-16le"
    );
    assert_eq!(
        review16.field("ingress").field("offset_unit").text(),
        "bytes"
    );
    assert!(matches!(
        review16.field("ingress").field("consumed_signature"),
        Json::Null
    ));
    assert_eq!(review16.field("location").field("span").span(), 2..4);
}

#[test]
fn inspect_reviews_what_deserves_attention_with_original_ranges() {
    let bytes = "a b\n\u{1B}\u{202E}".as_bytes();
    let output = pipe(&["--format=json"], bytes);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "attention");
    let review = report.field("review");
    assert_eq!(review.field("classification").text(), "review@1");
    assert_eq!(review.field("medium").text(), "file");
    assert_eq!(review.field("counts").field("scalars").num(), 6);
    assert_eq!(review.field("warnings").num(), 2);
    // In position order, whatever their rank: the escape before the override that follows it.
    let items = review.field("locations").field("items").list();
    let reasons: Vec<&str> = items.iter().map(|l| l.field("reason").text()).collect();
    assert_eq!(reasons, ["review:escape", "review:direction-override"]);
    assert_eq!(items[0].field("span").span(), 4..5);
    assert_eq!(items[0].field("line").num(), 2);
    assert_eq!(items[1].field("span").span(), 5..8);

    let human = pipe(&[], bytes);
    assert_eq!(
        text(&human),
        "<stdin>: review recommended: 2 warning locations\n\
         <stdin>:2:1: warning[escape]: U+001B ESCAPE (1 location)\n\
         \x20 what to do: Remove the escape character before pasting the text into a terminal. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it.\n\
         <stdin>:2:2: warning[direction-override]: U+202E RIGHT-TO-LEFT OVERRIDE (1 location)\n\
         \x20 what to do: Remove it. The text then displays in the order it is stored. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it.\n"
    );
    let clear = pipe(&[], b"plain text\n");
    assert_eq!(clear.status.code(), Some(0));
    assert_eq!(
        text(&clear),
        "<stdin>: no inspection warnings\n  UTF-8, 11 graphemes, 1 line; pasted at a shell \
         prompt, each line break runs a line (text-inspect target terminal-paste says what a paste \
         would do)\n"
    );
    // Text without a line break says nothing about pasting.
    let one = pipe(&[], b"plain text");
    assert_eq!(
        text(&one),
        "<stdin>: no inspection warnings\n  UTF-8, 10 graphemes, 1 line\n"
    );
}

/// `target code-bidi` is gone; rejecting `direction-isolates` refuses literal isolates in source
/// code, balanced ones included, and passes escape spellings.
#[test]
fn rejecting_direction_isolates_refuses_balanced_isolates() {
    let balanced = "let s = \"\u{2066}abc\u{2069}\";".as_bytes();
    let output = pipe(
        &["--reject", "direction-isolates", "-", "--format=json"],
        balanced,
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "admit");
    assert_eq!(
        report.field("label").text(),
        "Selected checks (rejects direction-isolates)"
    );
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(
        report
            .field("refusal")
            .field("violations")
            .field("total")
            .num(),
        2
    );
    assert!(violations(&report).iter().all(|violation| {
        violation.field("reason").field("rule").text() == "direction-isolates@1"
    }));

    let escaped = br#"let s = "\u{202E}abc";"#;
    let output = pipe(
        &["--reject", "direction-overrides", "-", "--format=json"],
        escaped,
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "pass");
    let unknown = pipe(&["target", "code-bidi", "-"], escaped);
    assert_eq!(unknown.status.code(), Some(2));
}

#[test]
fn equal_invalid_files_compare_as_bytes_and_difference_is_precise() {
    let a = temp_file("cmp-a");
    let b = temp_file("cmp-b");
    std::fs::write(&a, b"ok\xFF\x80").unwrap();
    std::fs::write(&b, b"ok\xFF\x80").unwrap();
    let a_s = a.to_str().unwrap();
    let b_s = b.to_str().unwrap();

    let output = command()
        .args(["compare", a_s, b_s, "--format=json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "pass");

    std::fs::write(&b, b"ok\xFF\x81").unwrap();
    let output = command()
        .args(["compare", a_s, b_s, "--format=json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "different");
    assert_eq!(report.field("first_difference").num(), 3);

    let _ = std::fs::remove_file(a);
    let _ = std::fs::remove_file(b);
}

#[test]
fn compare_reports_a_length_difference_with_source_detail() {
    let a = temp_file("cmp-len-a");
    let b = temp_file("cmp-len-b");
    std::fs::write(&a, b"abcd").unwrap();
    std::fs::write(&b, b"abcdef").unwrap();
    let a_s = a.to_str().unwrap();
    let b_s = b.to_str().unwrap();

    let output = command()
        .args(["compare", a_s, b_s, "--full-source", "--format=json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("first_difference").num(), 4);
    assert_eq!(report.field("before_source").text(), "abcd");
    assert_eq!(report.field("after_source").text(), "abcdef");

    // --detail shows each input around the first difference, not whole.
    let output = command()
        .args(["compare", a_s, b_s, "--detail"])
        .output()
        .unwrap();
    assert_eq!(
        text(&output),
        format!(
            "{}, {}: compare: bytes differ at byte 4 (before ends there; after is 6 bytes) | 1 \
             difference: 1 addition\n  before 1:5, after 1:5: added \"ef\"\n  Before  \
             abcd[[]]\n  After   abcd[[e]]f\n",
            shown_path(&a),
            shown_path(&b)
        )
    );

    let _ = std::fs::remove_file(a);
    let _ = std::fs::remove_file(b);
}

#[test]
fn every_operation_reports_an_input_over_its_cap_as_not_evaluated() {
    let file = temp_file("over-cap");
    std::fs::write(&file, b"hello world\n").unwrap();
    let f = file.to_str().unwrap();
    let shown = shown_path(&file);
    let cap = ["--input-bytes", "4", "--detail", "--format=json"];

    for (args, operation, label, name) in [
        (&[f][..], "inspect", None, f),
        (&["measure", f][..], "measure", None, "measure"),
        (&["anatomy", f][..], "anatomy", None, "anatomy"),
        (
            &["explain", "--reject", "controls", f][..],
            "explain",
            Some("Selected checks (rejects controls)"),
            "explain",
        ),
        (
            &["--policy", "prose", "--allow", "latin-text", f][..],
            "admit",
            Some("prose (latin-text)"),
            "prose (latin-text)",
        ),
        (
            &["target", "terminal-output", f][..],
            "target",
            Some("terminal-output"),
            "terminal-output",
        ),
        (
            &["target", "terminal-paste", f][..],
            "target",
            Some("terminal-paste"),
            "terminal-paste",
        ),
        (&["compare", f, f][..], "compare", None, "compare"),
    ] {
        let output = command().args(cap).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(3), "{name}");
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("operation").text(), operation);
        assert_eq!(report.get("label").map(Json::text), label);
        assert_eq!(report.field("outcome").text(), "not-evaluated");
        let error = report.field("error");
        assert_eq!(error.field("kind").text(), "input_too_large");
        assert_eq!(error.field("resource").text(), "input");
        assert_eq!(error.field("limit").num(), 4);
        assert_eq!(error.field("option").text(), "--input-bytes");
        for detail in [
            "source",
            "before_source",
            "counts",
            "review",
            "refusal",
            "accepted",
            "findings",
            "scalars",
        ] {
            assert!(report.get(detail).is_none(), "{name} {detail}");
        }

        let human = command()
            .args(["--input-bytes", "4"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(human.status.code(), Some(3));
        // The headline names the input over the cap, the cap and the option that raises it.
        let stdout = text(&human);
        let start = match name {
            "compare" => {
                format!("{shown}, {shown}: compare: not evaluated: before \"{shown}\" is ")
            }
            "anatomy" | "explain" => format!("{shown}: {name}: not evaluated: "),
            _ if name == f => format!("{shown}: not evaluated: "),
            _ => format!("{shown}: {name}: not evaluated: "),
        };
        assert_eq!(
            stdout.to_lowercase(),
            format!(
                "{start}12 bytes, longer than the 4-byte input cap; to check it, raise \
                 --input-bytes to at least 12\n"
            )
            .to_lowercase(),
        );
    }

    let _ = std::fs::remove_file(file);
}

#[test]
fn an_operation_that_needs_more_storage_than_its_cap_stops_with_no_result() {
    let input = b"a\r\nb";
    for (args, operation, label) in [
        (
            &["--repair", "cr"][..],
            "admit",
            "Selected checks (repairs cr)",
        ),
        (
            &["--policy", "prose", "--allow", "latin-text"][..],
            "admit",
            "prose (latin-text)",
        ),
        (
            &["explain", "--repair", "cr"][..],
            "explain",
            "Selected checks (repairs cr)",
        ),
    ] {
        let json = pipe(
            &[args, &["--storage-bytes", "0", "--detail", "--format=json"]].concat(),
            input,
        );
        assert_eq!(json.status.code(), Some(3), "{args:?}");
        let report = Json::parse(&json.stdout);
        assert_eq!(report.field("operation").text(), operation);
        assert_eq!(report.field("label").text(), label);
        assert_eq!(report.field("outcome").text(), "stopped");
        assert_eq!(
            report.field("error").field("kind").text(),
            "storage_capacity"
        );
        assert_eq!(report.field("error").field("limit").num(), 0);
        for detail in ["source", "output", "accepted", "refusal", "policy"] {
            assert!(report.get(detail).is_none(), "{args:?} {detail}");
        }

        let human = pipe(&[args, &["--storage-bytes", "0"]].concat(), input);
        assert_eq!(human.status.code(), Some(3));
        let stdout = text(&human);
        assert!(
            stdout
                .to_lowercase()
                .contains("stopped: needs more working storage than the 0-byte storage cap; raise --storage-bytes"),
            "{stdout}"
        );

        // The default storage cap completes the same check.
        let full = pipe(args, input);
        assert_eq!(full.status.code(), Some(0), "{args:?}");
    }
}

#[test]
fn completed_checks_show_source_and_output_detail() {
    let output = pipe(
        &[
            "--repair",
            "cr",
            "--detail",
            "--full-source",
            "--format=json",
        ],
        b"ab\rcd",
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("source").text(), "ab\\u{000D}cd");
    assert_eq!(report.field("output").text(), "ab\ncd");

    let human = pipe(&["--repair", "cr", "--full-source"], b"ab\rcd");
    assert!(
        text(&human).ends_with("  Source \"-\"  ab\\u{000D}cd\n  Output  ab\\u{000A}cd\n"),
        "{}",
        shown(&human)
    );
}

#[test]
fn edits_check_before_writing_and_the_output_cap_bounds_written_bytes() {
    let output = pipe(
        &["--repair", "cr", "--reject", "line-breaks", "--write"],
        b"a\rb",
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(
        stderr.starts_with("<stdin>: Selected checks (repairs cr, rejects line-breaks): refused"),
        "{stderr}"
    );

    // Output longer than the output cap is not written, whether the engine materializes it
    // (a repair) or the CLI writes the input as accepted.
    for (args, input) in [
        (&["--repair", "non-nfc"][..], "Cafe\u{0301}".as_bytes()),
        (&["--reject", "controls"][..], b"abcd"),
    ] {
        let output = pipe(&[args, &["--output-bytes", "3", "--write"]].concat(), input);
        assert_eq!(output.status.code(), Some(3));
        assert!(output.stdout.is_empty());
        let stderr = std::str::from_utf8(&output.stderr).unwrap();
        assert!(
            stderr.contains(
                "stopped: the accepted text, or a text the check makes on the way to it, is longer \
                 than the 3-byte output cap; raise --output-bytes"
            ),
            "{stderr}"
        );
    }
}

/// A refusal of five controls, whose full report with `--detail` lists them all.
const CONTROLS: &[u8] = b"\x01\x02\x03\x04\x05abc";
const CONTROLS_ARGS: [&str; 4] = ["--reject", "controls", "--detail", "--format=json"];

#[test]
fn a_report_over_the_output_cap_cuts_optional_detail_and_says_so() {
    let full = pipe(&CONTROLS_ARGS, CONTROLS);
    assert_eq!(full.status.code(), Some(1));
    let whole = Json::parse(&full.stdout);
    assert!(whole.get("cut").is_none());
    assert_eq!(violations(&whole).len(), 5);

    let cap = (full.stdout.len() - 1).to_string();
    let cut = pipe(
        &[&CONTROLS_ARGS[..], &["--report-bytes", &cap]].concat(),
        CONTROLS,
    );
    assert_eq!(cut.status.code(), Some(1));
    assert!(cut.stdout.len() < full.stdout.len());
    let report = Json::parse(&cut.stdout);
    assert_eq!(report.field("cut"), &Json::Bool(true));
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(report.field("operation").text(), "admit");
    assert_eq!(
        report.field("label").text(),
        "Selected checks (rejects controls)"
    );
    assert_eq!(report.field("path").text(), "<stdin>");
    let policy = report.field("policy");
    assert!(policy.field("policy_string").text().starts_with("tp1:"));
    assert_eq!(policy.field("edition").text(), "u18.0r1");
    // Optional fields go first: the source, the refused value, the decoded policy.
    assert!(policy.get("rules").is_none());
    assert!(report.get("source").is_none());
    assert!(report.field("refusal").get("diagnostic").is_none());
    assert_eq!(violations(&report).len(), 5);

    // Then further violations. Where admission failed, the exact counts, the total and the
    // first violation stay.
    let cap = (cut.stdout.len() - 1).to_string();
    let cut = pipe(
        &[&CONTROLS_ARGS[..], &["--report-bytes", &cap]].concat(),
        CONTROLS,
    );
    assert_eq!(cut.status.code(), Some(1));
    let report = Json::parse(&cut.stdout);
    assert_eq!(report.field("cut"), &Json::Bool(true));
    let refusal = report.field("refusal");
    assert_eq!(refusal.field("at").field("stage").text(), "candidate");
    assert_eq!(
        refusal
            .field("counts")
            .list()
            .first()
            .unwrap()
            .field("count")
            .num(),
        5
    );
    assert_eq!(refusal.field("violations").field("total").num(), 5);
    assert_eq!(
        refusal.field("violations").field("truncated"),
        &Json::Bool(true)
    );
    assert!(violations(&report).len() < 5);
    assert_eq!(
        first_violation(&report)
            .field("location")
            .field("span")
            .span(),
        0..1
    );

    // A pass keeps its counts and the number of repairs.
    let input = b"a\rb\rc\rd\r";
    let args = ["--repair", "cr", "--format=json"];
    let full = pipe(&args, input);
    let cap = (full.stdout.len() - 1).to_string();
    let cut = pipe(&[&args[..], &["--report-bytes", &cap]].concat(), input);
    assert_eq!(cut.status.code(), Some(0));
    let report = Json::parse(&cut.stdout);
    assert_eq!(report.field("cut"), &Json::Bool(true));
    assert_eq!(report.field("repair_count").num(), 4);
    assert_eq!(
        report
            .field("accepted")
            .field("counts")
            .field("bytes")
            .num(),
        8
    );

    // The human report says so on its last line.
    let human_args = ["--reject", "controls", "--detail"];
    let full = pipe(&human_args, CONTROLS);
    let cap = (full.stdout.len() - 1).to_string();
    let cut = pipe(
        &[&human_args[..], &["--report-bytes", &cap]].concat(),
        CONTROLS,
    );
    assert_eq!(cut.status.code(), Some(1));
    let stdout = text(&cut);
    assert!(
        stdout.starts_with(
            "<stdin>: Selected checks (rejects controls): refused: 5 places | edition"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("<stdin>:1:1: error[controls]: U+0001 START OF HEADING\n"),
        "{stdout}"
    );
    assert!(
        stdout.ends_with(&format!("  (report cut to the {cap}-byte report cap)\n")),
        "{stdout}"
    );
    assert!(!stdout.contains("Source"), "{stdout}");
}

#[test]
fn a_cap_too_small_for_the_mandatory_parts_stops_with_the_output_capacity_error() {
    let output = pipe(
        &[&CONTROLS_ARGS[..], &["--report-bytes", "200"]].concat(),
        CONTROLS,
    );
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "stopped");
    assert_eq!(
        report.field("error").field("kind").text(),
        "report_capacity"
    );
    assert_eq!(report.field("error").field("limit").num(), 200);
    assert_eq!(
        report.field("label").text(),
        "Selected checks (rejects controls)"
    );
    assert!(report.get("refusal").is_none());

    // When even that does not fit, the report is the error alone, within a small allowance past
    // the cap, so a program always reads a document and a person a headline.
    let tiny = pipe(
        &[&CONTROLS_ARGS[..], &["--report-bytes", "30"]].concat(),
        CONTROLS,
    );
    assert_eq!(tiny.status.code(), Some(3));
    assert_minimal_stop(&tiny.stdout, "admit", 30);
    assert!(tiny.stderr.is_empty());
    let human: Vec<&str> = CONTROLS_ARGS
        .iter()
        .copied()
        .filter(|arg| *arg != "--format=json")
        .collect();
    let tiny = pipe(&[&human[..], &["--report-bytes", "30"]].concat(), CONTROLS);
    assert_eq!(tiny.status.code(), Some(3));
    assert!(tiny.stderr.is_empty());
    assert_eq!(
        text(&tiny),
        "<stdin>: Selected checks (rejects controls): stopped: the report does not fit the \
         30-byte report cap; raise --report-bytes\n"
    );
}

/// The report capacity error, which a JSON report is when nothing else fits its cap: the head
/// and the input, nothing that grows with the input.
fn assert_minimal_stop(stdout: &[u8], operation: &str, cap: usize) {
    let report = Json::parse(stdout);
    let Json::Object(fields) = &report else {
        panic!("expected an object")
    };
    let keys: Vec<&str> = fields.keys().map(String::as_str).collect();
    let fixed = [
        "edition",
        "error",
        "exit",
        "label",
        "operation",
        "outcome",
        "path",
        "schema",
    ];
    assert!(keys.iter().all(|key| fixed.contains(key)), "{keys:?}");
    assert_eq!(report.field("exit").num(), 3);
    assert_eq!(report.field("operation").text(), operation);
    assert_eq!(report.field("outcome").text(), "stopped");
    assert_eq!(
        report.field("error").field("kind").text(),
        "report_capacity"
    );
    assert_eq!(report.field("error").field("limit").num(), cap);
}

#[test]
fn every_cap_gives_a_full_report_a_cut_one_or_the_capacity_error() {
    for detail in [true, false] {
        let args: Vec<&str> = CONTROLS_ARGS
            .iter()
            .copied()
            .filter(|arg| detail || *arg != "--detail")
            .collect();
        let full = pipe(&args, CONTROLS).stdout.len();
        for cap in (0..=full + 1).step_by(7) {
            let cap_arg = cap.to_string();
            let output = pipe(
                &[&args[..], &["--report-bytes", &cap_arg]].concat(),
                CONTROLS,
            );
            if output.stdout.len() > cap {
                assert_eq!(output.status.code(), Some(3), "{cap}");
                assert_minimal_stop(&output.stdout, "admit", cap);
                continue;
            }
            let report = Json::parse(&output.stdout);
            match output.status.code() {
                Some(1) => {
                    assert_eq!(report.field("outcome").text(), "refuse");
                    assert_eq!(report.get("cut").is_some(), cap < full, "{cap}");
                    let listed = violations(&report).len();
                    assert!(listed >= 1, "{cap}");
                    let detail = report.field("refusal").field("violations");
                    assert_eq!(detail.field("total").num(), 5);
                    assert_eq!(detail.field("truncated"), &Json::Bool(listed < 5), "{cap}");
                }
                Some(3) => assert_eq!(
                    report.field("error").field("kind").text(),
                    "report_capacity"
                ),
                other => panic!("exit {other:?} at cap {cap}"),
            }
        }
    }
}

#[test]
fn findings_bound_each_list_and_a_capped_list_reads_truncated() {
    let output = pipe(
        &["--reject", "controls", "--findings", "1", "--detail"],
        b"\x01\x02",
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output).contains("  1 further place not listed; raise --findings to list more\n"),
        "{}",
        shown(&output)
    );

    let capped = Json::parse(
        &pipe(
            &["--reject", "controls", "--findings", "1", "--format=json"],
            b"\x01\x02",
        )
        .stdout,
    );
    let listed = capped.field("refusal").field("violations");
    assert_eq!(listed.field("items").list().len(), 1);
    assert_eq!(listed.field("total").num(), 2);
    assert_eq!(listed.field("truncated"), &Json::Bool(true));
    assert!(capped.get("cut").is_none());

    let inspected = Json::parse(&pipe(&["--findings", "1", "--format=json"], b"\x01\x02").stdout);
    let locations = inspected.field("review").field("locations");
    assert_eq!(locations.field("items").list().len(), 1);
    assert_eq!(locations.field("total").num(), 2);
    assert_eq!(locations.field("truncated"), &Json::Bool(true));
    // The human report says how many warning locations it left out, and why.
    let human = pipe(&["--findings", "1", "--detail"], b"\x01\x02");
    assert!(
        text(&human)
            .contains("  1 further warning location not listed; raise --findings to list more\n"),
        "{}",
        shown(&human)
    );

    let whole = Json::parse(&pipe(&["--findings", "2", "--format=json"], b"\x01\x02").stdout);
    assert_eq!(
        whole.field("review").field("locations").field("truncated"),
        &Json::Bool(false)
    );
}

#[test]
fn reports_keep_the_first_violation_at_zero_findings() {
    for (args, input) in [
        (
            &["--reject", "direction-overrides"][..],
            "a\u{202E}b".as_bytes(),
        ),
        (&["--reject", "controls"][..], b"a\x01b"),
        (&["--limit", "bytes=1"][..], b"ab"),
    ] {
        let output = pipe(
            &[args, &["--findings", "0", "--format=json"]].concat(),
            input,
        );
        assert_eq!(output.status.code(), Some(1));
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("outcome").text(), "refuse");
        assert_eq!(violations(&report).len(), 1, "{args:?}");
        assert_eq!(report.field("refusal").field("counts").list().len(), 1);
    }
    let output = pipe(
        &[
            "target",
            "terminal-paste",
            "-",
            "--findings",
            "0",
            "--format=json",
        ],
        b"a\x03b",
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "attention");
    assert!(report.field("findings").list().is_empty());
    assert_eq!(report.field("omitted_findings").num(), 1);
}

#[test]
fn length_limits_report_the_bound_and_the_actual_length() {
    for (args, input, unit, bound, actual) in [
        (
            &["--limit", "bytes=2"][..],
            "e\u{0301}".as_bytes(),
            "bytes",
            2,
            3,
        ),
        (
            &["--limit", "graphemes=1"][..],
            "e\u{0301}x".as_bytes(),
            "graphemes",
            1,
            2,
        ),
        // The limit counts the output, after its repairs.
        (
            &["--repair", "non-nfc", "--limit", "bytes=2"][..],
            "e\u{0301}x".as_bytes(),
            "bytes",
            2,
            3,
        ),
    ] {
        let output = pipe(&[args, &["--format=json"]].concat(), input);
        assert_eq!(output.status.code(), Some(1));
        let report = Json::parse(&output.stdout);
        assert_eq!(
            report.field("refusal").field("at").field("stage").text(),
            "output"
        );
        let violation = first_violation(&report);
        assert_eq!(
            violation.field("location").field("kind").text(),
            "whole_field"
        );
        let reason = violation.field("reason");
        assert_eq!(reason.field("unit").text(), unit);
        assert_eq!(reason.field("bound").num(), bound);
        assert_eq!(reason.field("actual").num(), actual);
    }

    // A refused candidate is never measured: admission stops at the first check that fails.
    let output = pipe(
        &[
            "--reject",
            "controls",
            "--limit",
            "bytes=2",
            "--format=json",
        ],
        b"abc\x01",
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("refusal").field("at").field("stage").text(),
        "candidate"
    );
    assert_eq!(counted_rules(&report), ["controls@1"]);
    assert_eq!(report.field("refusal").field("counts").list().len(), 1);
}

#[test]
fn a_repaired_candidate_is_checked_and_the_refusal_keeps_no_repairs() {
    // cr changes \r to \n, then line-breaks refuses the repaired newline.
    let output = pipe(
        &[
            "--repair",
            "cr",
            "--reject",
            "line-breaks",
            "--detail",
            "--format=json",
        ],
        b"a\rb",
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let first = first_violation(&report);
    assert_eq!(first.field("reason").field("rule").text(), "line-breaks@1");
    assert_eq!(first.field("location").field("span").span(), 1..2);
    let diagnostic = report.field("refusal").field("diagnostic");
    assert_eq!(diagnostic.field("text").text(), "a\nb");
    assert!(report.get("accepted").is_none());
}

/// The standard error of a usage error, which exits 2 with nothing on standard output.
fn usage_error(args: &[&str]) -> String {
    let output = pipe(args, b"");
    assert_eq!(output.status.code(), Some(2), "{args:?}");
    assert!(output.stdout.is_empty(), "{args:?}");
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn usage_errors_name_the_real_problem() {
    let file = temp_file("usage.txt");
    std::fs::write(&file, "a").unwrap();
    let file = file.to_str().unwrap();
    for (args, expected) in [
        (&["--detial", file][..], "did you mean --detail?"),
        (&["--det", file][..], "did you mean --detail?"),
        (&["--detail=1", file][..], "--detail takes no value"),
        (
            &["measure", "--policy-string", "prose:any", file][..],
            "measure does not take a policy, but --policy-string was given",
        ),
        (
            &["target", "terminal-paste", "--reject", "controls", file][..],
            "target does not take a policy, but --reject was given",
        ),
        (
            &["-o", "out.txt", "--reject", "cr", file, file][..],
            "--write and -o write the result for one input; --in-place replaces each of several",
        ),
        (
            &["anatomy", file, file][..],
            "anatomy reads one input, but got 2",
        ),
        (
            &["--output-bytes", "5", file][..],
            "--output-bytes bounds the accepted text that --write, -o or --in-place writes",
        ),
        (
            &["--format", "xml", file][..],
            "expected text, json, jsonl, github or sarif",
        ),
        (&["--null", file][..], "--null applies only to --files-from"),
        (
            &["--stdin-filename", "x.txt", file][..],
            "--stdin-filename names standard input, which is not an input here",
        ),
        (
            &["--in-place", "--reject", "cr"][..],
            "--in-place replaces a file, so it needs a FILE",
        ),
        (
            &["--write", "-o", "out.txt", "--reject", "cr", file][..],
            "give one of --write, -o PATH and --in-place",
        ),
        (
            &["--overwrite", "--reject", "cr", file][..],
            "--overwrite applies only to -o PATH",
        ),
        (
            &["--final-newline=two", file][..],
            "expected one, optional or none",
        ),
        (
            &["measure", "--final-newline", file][..],
            "--final-newline applies to inspect and policy checks, not measure",
        ),
        (
            &["--encoding", "utf16le", "target", "terminal-output", file][..],
            "--encoding does not apply to target",
        ),
        (
            &["--files-from", "-", "-"][..],
            "standard input can be read once",
        ),
        (
            &["--files-from", "list.txt", "anatomy"][..],
            "--files-from applies to inspect, measure, target and policy checks",
        ),
        (&["ANATOMY", file][..], "did you mean anatomy?"),
        (
            &["--final-newline", "one", file][..],
            "--final-newline takes its mode after =, as --final-newline=one",
        ),
        // A cap takes one value, as every other option does, never the last of several.
        (
            &["--input-bytes", "100", "--input-bytes", "1", file][..],
            "--input-bytes is given twice; give it once",
        ),
        (
            &["--findings", "1", "--findings", "2", file][..],
            "--findings is given twice; give it once",
        ),
        (
            &["--report-bytes", "1000", "--report-bytes", "2000", file][..],
            "--report-bytes is given twice; give it once",
        ),
        // A policy value that names no file and looks like a preset or a string gets a hint.
        (
            &["--policy", "prose@2", file][..],
            "is not available in this build",
        ),
        (
            &["--policy", "label:latin-text", file][..],
            "a policy string, not a preset or a file; give it with --policy-string",
        ),
        (
            &["--policy-string", "latin-txt", file][..],
            "unknown preset, rule or pack ID at \"latin-txt\" (bytes 0..9); did you mean \
             latin-text?",
        ),
        (
            &[
                "--policy-string",
                "any:invisibles=reject:tag-payloads=reject",
                file,
            ][..],
            "settings are joined by commas, not colons, but a colon joins two at byte 21",
        ),
        (
            &["--policy-string", "prose:emoji=reject:latin-text", file][..],
            "a short form is PRESET:REPERTOIRE:SETTINGS in that order",
        ),
        (
            &["clean", "--remove", "U+0003", file][..],
            "clean requires a policy",
        ),
        (
            &["--policy", "prose", "--remove", "U+0003", file][..],
            "transform text for clean",
        ),
        (
            &["clean", "--policy", "prose", "--replace", "U+2028", file][..],
            "expected SELECTOR=REPLACEMENT",
        ),
        (
            &["clean", "--policy", "prose", "--remove", "tabs", file][..],
            "expected U+XXXX scalars joined by + or a selector",
        ),
        (&["target", "web", file][..], "unknown target \"web\""),
        (
            &["--reject", "invisibls", file][..],
            "did you mean invisibles?",
        ),
        (
            &["--reject", "bogus", file][..],
            "text-inspect --help lists the rules",
        ),
        (
            &["--policy", "prose@2", file][..],
            "preset version prose@2 is not available in this build (available: prose@1)",
        ),
        (&["--allow", "latin", file][..], "latin-text"),
        (
            &["--input-bytes", "1M", file][..],
            "\"1M\" for \"--input-bytes\"",
        ),
        (
            &["--findings", "+5", file][..],
            "without a sign or a suffix",
        ),
        (
            &["--limit", "bytes=1M", file][..],
            "expected UNIT=MAX, UNIT=MIN..MAX, UNIT=MIN.. or UNIT=..MAX",
        ),
        (&["--limit", "bytes=..", file][..], "names no bound"),
        (
            &["--write", "--detail", "--repair", "cr", file][..],
            "--write cannot be combined with --detail",
        ),
        (&["--policy-string", "", file][..], "it is empty"),
        (
            &["--storage-bytes", "0", "anatomy", file][..],
            "anatomy does not take --storage-bytes",
        ),
        (
            &["--storage-bytes", "0", "compare", file, file][..],
            "compare does not take --storage-bytes",
        ),
        (
            &["--storage-bytes", "0", "measure", file][..],
            "measure does not take --storage-bytes: it uses none of the engine's working storage, \
             and a fixed set of counters bounds what it holds",
        ),
        (
            &["--storage-bytes", "0", "target", "terminal-output", file][..],
            "target terminal-output does not take --storage-bytes",
        ),
        (
            &["target", "terminal", file][..],
            "unknown target \"terminal\" (targets: terminal-output, terminal-paste)",
        ),
        (
            &["--require-unchanged", file][..],
            "--require-unchanged requires a policy:",
        ),
        (&["help", "bogus"][..], "no help page for \"bogus\""),
    ] {
        let stderr = usage_error(args);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }

    // A truncated pinned string is blamed on its missing end, a changed one on its checksum.
    let pinned = text(
        &command()
            .args(["--print-policy-string", "--policy-string", "prose:any"])
            .output()
            .unwrap(),
    )
    .trim_end()
    .to_owned();
    let (body, _) = pinned.rsplit_once(':').unwrap();
    let stderr = usage_error(&["--policy-string", body, file]);
    assert!(stderr.contains("it has no checksum at its end"), "{stderr}");
    let changed = format!("{body}:0000000000000000");
    let stderr = usage_error(&["--policy-string", &changed, file]);
    assert!(
        stderr.contains("its checksum \"0000000000000000\""),
        "{stderr}"
    );
    assert!(stderr.contains("changed after it was pinned"), "{stderr}");
    // An intact pin, its checksum matching, that names an edition this build lacks.
    let later = body.replacen("u18.0r1", "u99.0r1", 1);
    let unavailable = format!("{later}:{}", &sha256::sha256_hex(later.as_bytes())[..16]);
    let output = pipe(&["--policy-string", &unavailable, file], b"");
    assert_eq!(
        output.status.code(),
        Some(4),
        "an edition this build lacks exits 4"
    );
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("edition \"u99.0r1\" is not installed in this build (installed: u18.0r1)"),
        "{stderr}"
    );
    // A line feed or byte-order mark copied with the pin is named once, without its escape.
    let end = pinned.len();
    for (copied, message) in [
        (
            format!("{pinned}\n"),
            format!(
                "expected no line feed at the end; pass the string without it (bytes {end}..{})",
                end + 1
            ),
        ),
        (
            format!("\u{FEFF}{pinned}"),
            "expected no byte-order mark; pass the string without it (bytes 0..3)".to_owned(),
        ),
    ] {
        let stderr = usage_error(&["--policy-string", &copied, file]);
        assert!(
            stderr.contains(&format!("invalid policy string: {message}\n")),
            "{stderr}"
        );
    }
}

#[test]
fn options_take_values_after_an_equals_sign_and_limits_take_ranges() {
    let output = pipe(
        &["--findings=0", "--format=json", "--input-bytes=8", "-"],
        b"a\x01",
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let locations = report.field("review").field("locations");
    assert_eq!(locations.field("items").list().len(), 0);
    assert_eq!(locations.field("total").num(), 1);

    // --limit takes the bounds of the short form.
    for (limit, input, code) in [
        ("graphemes=1..", &b""[..], 1),
        ("graphemes=1..", b"a", 0),
        ("bytes=..2", b"abc", 1),
        ("bytes=2..3", b"abc", 0),
        ("bytes=2..3", b"abcd", 1),
        ("bytes=3", b"abc", 0),
    ] {
        let output = pipe(&["--limit", limit, "-"], input);
        assert_eq!(output.status.code(), Some(code), "{limit} {input:?}");
    }
    let output = command()
        .args(["--print-policy-string", "--limit=graphemes=1..64"])
        .output()
        .unwrap();
    assert!(
        text(&output).contains(":graphemes=1..64:"),
        "{}",
        shown(&output)
    );
}

#[test]
fn help_pages_cover_each_operation_with_examples_that_parse() {
    let reference = text(&command().arg("--help").output().unwrap()).to_owned();
    for args in [
        &["-h"][..],
        &["help"],
        &["--bogus", "--help"],
        &["x.txt", "-h"],
    ] {
        let output = command().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert_eq!(text(&output), reference, "{args:?}");
    }
    // Every rule, preset and pack has its catalogue title.
    let listing: Vec<Vec<&str>> = reference
        .lines()
        .skip_while(|line| !line.starts_with("Rules"))
        .take_while(|line| !line.starts_with("Caps"))
        .filter(|line| line.starts_with(' '))
        .map(|line| {
            line.split_whitespace()
                .skip_while(|&word| word == "*")
                .collect()
        })
        .collect();
    for (id, title) in [
        ("direction-overrides", "Direction overrides"),
        ("paste-debris", "Hidden paste characters"),
        ("prose", "Multiline prose"),
        ("latin-text", "Latin text"),
    ] {
        let entry = listing
            .iter()
            .find(|words| words.first() == Some(&id))
            .unwrap_or_else(|| panic!("{id} is not listed"));
        assert_eq!(entry[1..].join(" "), title);
    }
    let untitled: Vec<_> = listing.iter().filter(|words| words.len() < 2).collect();
    assert!(untitled.is_empty(), "entries without a title: {untitled:?}");
    let version = text(&command().arg("--version").output().unwrap()).to_owned();
    assert_eq!(text(&command().arg("-V").output().unwrap()), version);

    // Each operation's page, however it is asked for, with examples that parse.
    let dir = temp_file("help-examples");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    for name in [
        "copied.txt",
        "name.txt",
        "notes.txt",
        "draft.txt",
        "original.txt",
        "pasted.txt",
        "saved.txt",
        "command.txt",
        "app.log",
        "src/main.rs",
    ] {
        std::fs::write(dir.join(name), "Caf\u{00E9} name, with a longer line\n").unwrap();
    }
    std::fs::write(dir.join("export.txt"), b"\xFF\xFEa\0b\0").unwrap();
    std::fs::write(dir.join("change.diff"), b"").unwrap();
    let policy = command()
        .args([
            "--print-policy-string",
            "--policy",
            "label",
            "--allow",
            "latin-text",
        ])
        .output()
        .unwrap();
    std::fs::write(dir.join("name.policy"), &policy.stdout).unwrap();
    for (topic, asks) in [
        (
            "inspect",
            &[&["help", "inspect"][..], &["inspect", "--help"]][..],
        ),
        ("measure", &[&["help", "measure"][..], &["measure", "-h"]]),
        (
            "anatomy",
            &[&["help", "anatomy"][..], &["anatomy", "--help"]],
        ),
        (
            "explain",
            &[&["help", "explain"][..], &["explain", "--help"]],
        ),
        (
            "compare",
            &[&["help", "compare"][..], &["compare", "a", "--help"]],
        ),
        (
            "target",
            &[&["help", "target"][..], &["target", "terminal-paste", "-h"]],
        ),
        (
            "policy",
            &[&["help", "policy"][..], &["--policy", "prose", "-h"]],
        ),
    ] {
        let page = text(&command().args(asks[0]).output().unwrap()).to_owned();
        assert!(page.starts_with("Usage: text-inspect"), "{topic}: {page}");
        for ask in &asks[1..] {
            assert_eq!(
                text(&command().args(*ask).output().unwrap()),
                page,
                "{ask:?}"
            );
        }
        // Each example, with a line that ends in && joined to the next.
        let mut examples: Vec<String> = Vec::new();
        for line in page
            .lines()
            .skip_while(|line| *line != "Examples:")
            .skip(1)
            .take_while(|line| line.starts_with("  "))
        {
            match examples.last_mut() {
                Some(last) if last.ends_with("&&") => last.push_str(line),
                _ => examples.push(line.to_owned()),
            }
        }
        assert!((2..=4).contains(&examples.len()), "{topic}: {examples:?}");
        for example in &examples {
            // The command after any pipe or && into it, without a redirection of its output.
            let command_line = example.rsplit("| ").next().unwrap();
            let command_line = command_line.rsplit("&& ").next().unwrap();
            let command_line = command_line.split(" > ").next().unwrap();
            let mut words = command_line.split_whitespace();
            assert_eq!(words.next(), Some("text-inspect"), "{example}");
            let output = command()
                .current_dir(&dir)
                .args(words)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(
                matches!(output.status.code(), Some(0 | 1)),
                "{example}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}

#[test]
fn policy_files_take_line_endings_comments_and_blank_lines_and_name_other_defects() {
    let pinned = command()
        .args(["--print-policy-string", "--policy-string", "prose:any"])
        .output()
        .unwrap()
        .stdout;
    let pinned = std::str::from_utf8(&pinned).unwrap().trim_end();
    let input = temp_file("policy-input.txt");
    std::fs::write(&input, "text\n").unwrap();
    let file = temp_file("file.policy");
    for accepted in [
        pinned.to_owned(),
        format!("{pinned}\n"),
        format!("{pinned}\r\n"),
        format!("# CI policy\r\n\n   # pinned for the docs\n{pinned}\n\n"),
    ] {
        std::fs::write(&file, &accepted).unwrap();
        let output = command()
            .arg("--policy")
            .arg(&file)
            .arg(&input)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{accepted:?}");
    }
    for (contents, expected) in [
        (
            format!("{pinned} \n"),
            "line 1: white space after the policy string",
        ),
        (
            format!("\n {pinned}\n"),
            "line 2: white space before the policy string",
        ),
        (
            format!("{pinned}\n#\n{pinned}\n"),
            "line 3: a second policy string; a policy file holds one, here on line 1",
        ),
        (
            format!("{pinned} # CI\n"),
            "line 1: a comment after the policy string",
        ),
        (format!("\u{FEFF}{pinned}\n"), "line 1: a byte-order mark"),
        ("# only a comment\n".to_owned(), "it holds no policy string"),
        (
            "prose:any\n".to_owned(),
            "line 1: \"prose:any\" is a short form, which names no edition; a policy file holds \
             pinned tp1: strings, so write the one text-inspect --print-policy-string \
             --policy-string prose:any prints",
        ),
    ] {
        std::fs::write(&file, &contents).unwrap();
        let stderr = usage_error(&["--policy", file.to_str().unwrap(), input.to_str().unwrap()]);
        assert!(stderr.contains(expected), "{contents:?}: {stderr}");
        // Only Rust has Policy::parse_or_expand; the inspector names its own route.
        assert!(
            !stderr.contains("parse_or_expand"),
            "{contents:?}: {stderr}"
        );
    }
}

#[test]
fn path_lines_give_the_paths_they_match_their_own_policy_or_leave_them_out() {
    let pin = |args: &[&str]| {
        let output = command()
            .arg("--print-policy-string")
            .args(args)
            .output()
            .unwrap();
        String::from_utf8(output.stdout)
            .unwrap()
            .trim_end()
            .to_owned()
    };
    let source = pin(&["--policy", "source"]);
    let marks = pin(&["--policy", "source", "--permit", "direction-marks"]);
    let dir = temp_file("path-lines");
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["po/old", "src"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    std::fs::write(dir.join("po/he.po"), "msgstr \"a\u{200F}b\"\n").unwrap();
    std::fs::write(dir.join("po/old/ca.po"), b"caf\xE9\n").unwrap();
    std::fs::write(dir.join("src/a.py"), "x = \"\u{200F}\"\n").unwrap();
    // The first line that matches decides; paths no line matches get the policy line's.
    std::fs::write(
        dir.join(".text-policy"),
        format!("{source}\n# Latin-1 catalogues\npo/old/** skip\npo/*.po\t{marks}\n"),
    )
    .unwrap();
    let run = |args: &[&str]| {
        command()
            .current_dir(&dir)
            .args(["--policy", ".text-policy"])
            .args(args)
            .output()
            .unwrap()
    };
    let output = run(&["po/he.po", "./po/old/ca.po", "src/a.py"]);
    assert_eq!(output.status.code(), Some(1));
    let report = text(&output);
    for expected in [
        "po/he.po: .text-policy line 4: requirements met",
        "./po/old/ca.po: not checked: left out by .text-policy line 3 (po/old/** skip)",
        "src/a.py: .text-policy: refused: 1 place",
    ] {
        assert!(report.contains(expected), "{expected}\n{report}");
    }
    // The JSON report carries the policy each path got.
    let output = run(&["--format", "json", "po/he.po"]);
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("label").text(), ".text-policy line 4");
    assert_eq!(report.field("policy").field("policy_string").text(), marks);
    // A modifier changes the policy each path gets, so a report's command that adds one runs.
    let output = run(&["--permit", "direction-marks", "src/a.py", "po/he.po"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output));
    // explain uses the policy the path gets, and says when a line leaves the path out.
    let output = run(&["explain", "po/he.po"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output));
    let output = run(&["explain", "po/old/ca.po"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(".text-policy line 3 leaves"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = run(&["--print-policy-string"]);
    assert_eq!(output.status.code(), Some(2));
    // A pattern names paths from the top with *, ? and whole ** segments only.
    let file = dir.join("bad.policy");
    let input = dir.join("src/a.py");
    for (line, expected) in [
        ("/po/** skip", "line 2: a pattern starting or ending with /"),
        ("po/../x skip", "line 2: an empty, . or .. segment"),
        ("po/**.po skip", "line 2: ** inside a segment"),
        (
            "po/[ab].po skip",
            "line 2: a [, ], {, }, \\ or ! in the pattern",
        ),
        (
            "po/* skip extra",
            "line 2: more than a pattern and a policy",
        ),
        (
            "po/* prose:any",
            "line 2: \"prose:any\" is a short form, which names no edition",
        ),
        (
            "po/* source",
            "so write the one text-inspect --print-policy-string --policy-string source prints",
        ),
    ] {
        std::fs::write(&file, format!("{source}\n{line}\n")).unwrap();
        let stderr = usage_error(&["--policy", file.to_str().unwrap(), input.to_str().unwrap()]);
        assert!(stderr.contains(expected), "{line}: {stderr}");
        assert!(!stderr.contains("parse_or_expand"), "{line}: {stderr}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn reports_say_what_they_count_and_what_left_entries_out() {
    // A limit gives the measured length and its bound, not a count of one.
    let output = pipe(
        &["--limit", "graphemes=2", "--limit", "bytes=1..", "-"],
        b"abc",
    );
    assert!(
        text(&output).contains(": refused: 1 place (graphemes: 3, maximum 2, 1 over)\n"),
        "{}",
        shown(&output)
    );
    let output = pipe(
        &["--limit", "scalars=..1", "--limit", "utf16=1", "-"],
        b"ab",
    );
    assert!(
        text(&output)
            .contains(": refused: 2 places (scalars: 2, maximum 1, 1 over; UTF-16 units: 2, maximum 1, 1 over)\n"),
        "{}",
        shown(&output)
    );

    // A pass gives the output's length in each unit a limit bounds, and with --detail in every
    // unit; inspect and anatomy count the input.
    let output = pipe(&["--repair", "non-nfc", "-"], "e\u{0301}".as_bytes());
    assert_eq!(
        text(&output),
        "<stdin>: Selected checks (repairs non-nfc): accepted with 1 repair (the output differs)\n<stdin>:1:1: change[non-nfc]: replaced U+0065 LATIN SMALL LETTER E, U+0301 COMBINING ACUTE ACCENT with U+00E9 LATIN SMALL LETTER E WITH ACUTE, which looks the same, spelled in NFC\n\
         \x20 the accepted text differs from the input: write it with -o PATH or --write\n"
    );
    let output = pipe(
        &[
            "--repair",
            "non-nfc",
            "--limit",
            "graphemes=..64",
            "--limit",
            "bytes=1..",
            "-",
        ],
        "e\u{0301}".as_bytes(),
    );
    assert!(text(&output).starts_with("<stdin>: Selected checks (repairs non-nfc, at most 64 graphemes, at least 1 byte): accepted with 1 repair (the output differs) | 2 bytes | 1 of 64 graphemes\n"), "{}", shown(&output));
    let output = pipe(
        &["--repair", "non-nfc", "--detail", "-"],
        "e\u{0301}".as_bytes(),
    );
    assert!(text(&output).starts_with("<stdin>: Selected checks (repairs non-nfc): accepted with 1 repair (the output differs) | output 2 bytes, 1 scalar, 1 UTF-16 unit, 1 grapheme | edition "));
    let output = pipe(&["-"], "e\u{0301}".as_bytes());
    assert!(text(&output).starts_with("<stdin>: no inspection warnings\n  UTF-8, 1 grapheme, 1 line\n  Typography: Not in NFC (1, first U+0065 U+0301 at 1:1, NFC U+00E9 LATIN SMALL LETTER E WITH ACUTE)\n"));

    // A refusal keeps its first 64 violations whatever --findings asks for, and says so. The
    // overrides stand apart, since a run side by side is one place to look at.
    let many = "\u{202E}x".repeat(100);
    let output = pipe(
        &[
            "--detail",
            "--findings",
            "200",
            "--reject",
            "direction-overrides",
            "-",
        ],
        many.as_bytes(),
    );
    assert!(
        text(&output)
            .contains("\n  36 further rule matches not listed (a refusal keeps its first 64)\n"),
        "{}",
        shown(&output)
    );
    let output = pipe(
        &[
            "--detail",
            "--findings",
            "10",
            "--reject",
            "direction-overrides",
            "-",
        ],
        many.as_bytes(),
    );
    assert!(text(&output).contains(
        "\n  54 further places not listed; raise --findings to list more\n  36 further rule \
         matches not listed (a refusal keeps its first 64)\n"
    ));

    // anatomy explains its columns, and marks a range that starts inside a scalar.
    let output = pipe(
        &["anatomy", "--range", "2..3", "-"],
        "h\u{00E9}llo".as_bytes(),
    );
    let report = text(&output);
    assert!(report.contains("\n  key      gc General_Category, ccc Canonical_Combining_Class,"));
    assert!(
        report.contains("  range    [2..3)  (starts inside a scalar; the scalars it overlaps are listed whole)\n"),
        "{report}"
    );
    let output = pipe(
        &["explain", "--range", "0..1", "--repair", "cr", "-"],
        "\u{00E9}a".as_bytes(),
    );
    assert!(
        text(&output).contains("  (ends inside a scalar)\n"),
        "{}",
        shown(&output)
    );
}

#[test]
fn utf16_input_gets_a_hint_and_explain_names_its_units() {
    let utf16 = b"\xFF\xFEh\0i\0\n\0";
    for args in [&["-"][..], &["--reject", "controls", "-"]] {
        let output = pipe(args, utf16);
        assert_eq!(output.status.code(), Some(1));
        assert!(
            text(&output).contains(
                "\n  looks like UTF-16LE (byte-order mark); check it with --encoding utf16le\n"
            ),
            "{args:?}: {}",
            text(&output)
        );
    }
    let output = pipe(&["-"], b"\xFE\xFF\0h");
    assert!(text(&output).contains("looks like UTF-16BE"));
    // With --encoding, inspect, measure and policy checks decode it.
    let output = pipe(&["--encoding", "utf16le", "-"], utf16);
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output).contains("  UTF-16LE, "), "{}", shown(&output));
    assert!(
        text(&output).contains(" graphemes, 1 line; pasted at a shell prompt"),
        "{}",
        shown(&output)
    );
    let output = pipe(&["--encoding", "utf16le", "--policy", "prose", "-"], utf16);
    assert_eq!(output.status.code(), Some(0));
    let output = pipe(&["--encoding", "utf16le", "measure", "-"], utf16);
    assert_eq!(output.status.code(), Some(0));
    let output = pipe(&["-"], b"a\xFF\xFE");
    assert!(!text(&output).contains("looks like"));

    let output = pipe(
        &[
            "explain",
            "--encoding",
            "utf16le",
            "--repair",
            "paste-debris",
            "-",
        ],
        utf16,
    );
    let report = text(&output);
    assert!(
        report.contains(
            "\n  units    orig ranges count bytes of the utf-16le file; counts and pass and output \
             ranges count UTF-8 bytes of the decoded text\n  counts   output 3 bytes,"
        ),
        "{report}"
    );
}

#[test]
fn compare_caps_each_input_and_names_the_one_that_ended() {
    let short = temp_file("compare-short");
    let long = temp_file("compare-long");
    std::fs::write(&short, "hello").unwrap();
    std::fs::write(&long, "hello\n").unwrap();
    // Two inputs at the cap compare, though together they pass it.
    let output = command()
        .args(["compare", "--input-bytes", "6"])
        .arg(&long)
        .arg(&long)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let output = command()
        .args(["compare", "--input-bytes", "5"])
        .arg(&short)
        .arg(&long)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let expected = format!(
        "{}, {}: compare: not evaluated: after \"{}\" is 6 bytes, longer than the 5-byte input \
         cap; to check it, raise --input-bytes to at least 6\n",
        shown_path(&short),
        shown_path(&long),
        shown_path(&long)
    );
    assert_eq!(text(&output), expected);

    let output = command()
        .arg("compare")
        .arg(&long)
        .arg(&short)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output),
        format!(
            "{}, {}: compare: bytes differ at byte 5 (after ends there; before is 6 bytes) | 1 \
             difference: 1 removal\n  before 1:6, after 1:6: removed U+000A LINE FEED (LF)\n",
            shown_path(&long),
            shown_path(&short)
        )
    );
    let output = command()
        .args(["compare", "--format=json"])
        .arg(&short)
        .arg(&long)
        .output()
        .unwrap();
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("first_difference").num(), 5);
    assert_eq!(report.field("ended").text(), "before");
}

#[test]
fn the_cli_requires_one_current_operation() {
    for args in [
        &["--dest", "x"][..],
        &["target", "hn", "title", "x"][..],
        &["--unknown-flag"][..],
        &["compare", "only_one"][..],
        &["compare", "-", "-"][..],
        &["target", "unknown", "file"][..],
        &["one", "two"][..],
    ] {
        let output = pipe(args, b"");
        assert_eq!(output.status.code(), Some(2), "args {args:?}");
    }

    // Stdin is read to one byte past --input-bytes, without waiting for EOF.
    let output = run_with_stdin_open(&["--input-bytes", "4", "--format=json"], b"12345");
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "not-evaluated");
    assert_eq!(report.field("error").field("limit").num(), 4);
}

#[test]
fn json_reports_custom_actions_with_original_ranges() {
    let output = pipe(
        &[
            "--repair",
            "cr",
            "--repair",
            "non-nfc",
            "--reject",
            "controls-except-tab-lf",
            "--detail",
            "--format=json",
        ],
        "a\r\ne\u{0301}".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("output").text(), "a\n\u{e9}");
    let rules = report.field("policy").field("rules").list();
    assert_eq!(rules.len(), 3);
    let repairs = report.field("accepted").field("repairs").list();
    assert_eq!(repairs.len(), 2);
    assert_eq!(
        repairs
            .first()
            .unwrap()
            .field("source")
            .field("span")
            .span(),
        1..3
    );
    assert_eq!(
        repairs.get(1).unwrap().field("source").field("span").span(),
        3..6
    );
}

#[test]
fn unsafe_path_names_are_escaped_in_errors() {
    // facts names inputs in the same quoted escapes as every other operation.
    for (args, exit) in [
        (&["bad\x1Bname"][..], 2),
        (&["facts", "bad\x1Bname"][..], 2),
        (&["facts", "--samples", "bad\x1Bname"][..], 2),
        (&["facts", "--edition", "bad\x1Bname"][..], 4),
    ] {
        let output = pipe(args, b"");
        assert_eq!(output.status.code(), Some(exit), "{args:?}");
        let stderr = std::str::from_utf8(&output.stderr).unwrap();
        assert!(
            stderr.contains(r#""bad\u{001B}name""#),
            "{args:?}: {stderr}"
        );
        assert!(!stderr.contains('\x1B'));
    }
}

#[test]
fn facts_uninstalled_edition_exits_4_and_help_documents_it() {
    let output = pipe(&["facts", "--edition", "u99", "-"], b"hi\n");
    assert_eq!(output.status.code(), Some(4));
    assert!(output.stdout.is_empty());
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(
        stderr.contains(r#"edition "u99" is not installed in this build (installed: "#),
        "{stderr}"
    );

    let help = pipe(&["facts", "--help"], b"");
    assert_eq!(help.status.code(), Some(0));
    let stdout = std::str::from_utf8(&help.stdout).unwrap();
    assert!(
        stdout.contains("4 an edition this build does not install"),
        "{stdout}"
    );
}

// Linux file systems take any bytes in a name; some others refuse a name that is not UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn json_paths_are_json_strings_with_exact_bytes_beside_a_name_that_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let dir = temp_file("names");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, path, hex) in [
        (
            &b"new\nline \\u{000A}.txt"[..],
            "new\nline \\u{000A}.txt",
            None,
        ),
        (
            &b"bad\xFFname"[..],
            "bad\u{FFFD}name",
            Some("626164ff6e616d65"),
        ),
    ] {
        let file = dir.join(std::ffi::OsStr::from_bytes(name));
        std::fs::write(&file, "a").unwrap();
        let output = command().arg("--format=json").arg(&file).output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let report = Json::parse(&output.stdout);
        let expected = format!("{}/{path}", dir.to_str().unwrap());
        assert_eq!(report.field("path").text(), expected);
        let dir_hex: String = dir
            .as_os_str()
            .as_bytes()
            .iter()
            .chain(b"/")
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            report.get("path_bytes_hex").map(Json::text),
            hex.map(|hex| format!("{dir_hex}{hex}")).as_deref()
        );
    }
}

#[test]
fn a_reader_that_stops_early_ends_a_report_quietly_with_its_outcome() {
    // The report passes the pipe buffer, so the reader leaving breaks the pipe.
    let input = temp_file("long-report");
    std::fs::write(&input, "x".repeat(20_000)).unwrap();
    let mut child = command()
        .args(["anatomy", "--findings", "100000"])
        .arg(&input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text_of(&output.stderr), "");

    // --write delivers the accepted bytes themselves, so an undelivered rest is an error, quiet
    // since its reader left.
    let input = temp_file("long-write");
    std::fs::write(&input, "x".repeat(200_000)).unwrap();
    let mut child = command()
        .args(["--input-bytes", "200000", "--repair", "cr", "--write"])
        .arg(&input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text_of(&output.stderr), "");
}

#[cfg(target_os = "linux")]
#[test]
fn unwritable_streams_give_exit_status_2_without_a_panic() {
    // Standard error that cannot be written: the error has no reader, and the status says it.
    let output = command()
        .arg("no-such-file")
        .stderr(std::fs::File::create("/dev/full").unwrap())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));

    // A read-only standard output is an error, not a silent success.
    let output = command()
        .arg("--version")
        .stdout(std::fs::File::open("/dev/null").unwrap())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(text_of(&output.stderr).starts_with("text-inspect: cannot write output"));
}

fn text_of(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[test]
fn cli_supports_unrestricted_fields_and_flag_validation() {
    // --policy label passes multilingual display names and refuses violations.
    for input in [
        "𠮷田",
        "Kalāʻau",
        "สวัสดี\u{200B}ครับ",
        "#\u{FE0F}\u{20E3}",
        "𠮷\u{3000}田",
    ] {
        let output = pipe(&["--policy", "label", "--format=json"], input.as_bytes());
        assert_eq!(output.status.code(), Some(0), "label on {input:?}");
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("label").text(), "label");
        assert_eq!(report.field("outcome").text(), "pass");
        assert_eq!(
            report
                .field("policy")
                .field("repertoire")
                .field("mode")
                .text(),
            "unrestricted"
        );
    }

    for (input, expected_rule) in [
        ("p\u{0430}ypal", "mixed-script-words"),
        ("a\u{2800}b", "blank-substitutes"),
        ("a\u{0003}b", "controls-except-lf"),
        ("!\u{0301}", "detached-marks"),
        ("a\u{1680}b", "nonstandard-separators"),
    ] {
        let output = pipe(&["--policy", "label", "--format=json"], input.as_bytes());
        assert_eq!(output.status.code(), Some(1), "label refusal on {input:?}");
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("outcome").text(), "refuse");
        assert_eq!(
            counted_rules(&report),
            [format!("{expected_rule}@1")],
            "{input:?}"
        );
    }

    // --policy prose passes multiline prose and refuses "a \u{0301} \n".
    let prose_pass = pipe(
        &["--policy", "prose", "--detail", "--format=json"],
        "𠮷田\nKalāʻau\nสวัสดี\u{200B}ครับ".as_bytes(),
    );
    assert_eq!(prose_pass.status.code(), Some(0));
    let report = Json::parse(&prose_pass.stdout);
    assert_eq!(report.field("label").text(), "prose");
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(
        report
            .field("policy")
            .field("repertoire")
            .field("mode")
            .text(),
        "unrestricted"
    );

    let prose_refuse = pipe(
        &["--policy", "prose", "--format=json"],
        "a \u{0301} \n".as_bytes(),
    );
    assert_eq!(prose_refuse.status.code(), Some(1));
    let report = Json::parse(&prose_refuse.stdout);
    assert_eq!(counted_rules(&report), ["detached-marks@1"]);

    // --policy prose --allow latin-text accepts Hawaiian ʻokina and reports latin-text.
    let latin_v1 = pipe(
        &[
            "--policy",
            "prose",
            "--allow",
            "latin-text",
            "--format=json",
        ],
        "Kalāʻau\r\n".as_bytes(),
    );
    assert_eq!(latin_v1.status.code(), Some(0));
    let report = Json::parse(&latin_v1.stdout);
    assert_eq!(report.field("label").text(), "prose (latin-text)");
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(
        report
            .field("policy")
            .field("repertoire")
            .field("mode")
            .text(),
        "packs"
    );
    let packs = report
        .field("policy")
        .field("repertoire")
        .field("packs")
        .list();
    assert!(packs.iter().map(Json::text).eq(["latin-text@1"]));

    // Invalid flag combinations fail with exit status 2.
    let policy_path = temp_file("policy-unrestricted-conflict.tp1");
    let label = text_policy::PolicyBuilder::new(text_policy::Edition::U18)
        .preset(text_policy::PresetId::LABEL)
        .repertoire(text_policy::Repertoire::unrestricted())
        .build()
        .unwrap();
    std::fs::write(&policy_path, label.as_str()).unwrap();
    let policy_str = policy_path.to_str().unwrap();

    let stderr = usage_error(&["--policy", policy_str, "--policy-string", "label"]);
    assert!(
        stderr.contains("--policy and --policy-string both give a base policy"),
        "{stderr}"
    );
    let _ = std::fs::remove_file(policy_path);
}

#[test]
fn anatomy_reports_ascii_multilingual_zwj_and_graphemes_with_raw_scripts() {
    // ASCII + combining mark ("e\u{0301}")
    let input = "e\u{0301}".as_bytes();
    let human = pipe(&["anatomy", "--detail"], input);
    assert_eq!(human.status.code(), Some(0));
    let stdout = text(&human);
    assert!(stdout.contains("anatomy: complete"), "{stdout}");
    assert!(stdout.contains("U+0065"), "{stdout}");
    assert!(stdout.contains("U+0301"), "{stdout}");
    assert!(stdout.contains("G0:start"), "{stdout}");
    assert!(stdout.contains("G0:cont"), "{stdout}");
    assert!(stdout.contains("LATIN SMALL LETTER E"), "{stdout}");
    assert!(stdout.contains("COMBINING ACUTE ACCENT"), "{stdout}");
    assert!(stdout.contains("grapheme #0  [0..3) u16[0..2)"), "{stdout}");

    let json_out = pipe(&["anatomy", "--format=json"], input);
    assert_eq!(json_out.status.code(), Some(0));
    let report = Json::parse(&json_out.stdout);
    assert_eq!(report.field("schema").num(), 10);
    assert_eq!(report.field("operation").text(), "anatomy");
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("decode_status").text(), "complete");
    assert_eq!(report.field("encoding").text(), "utf-8");
    assert_eq!(report.field("counts").field("bytes").num(), 3);
    assert_eq!(report.field("counts").field("scalars").num(), 2);
    assert_eq!(report.field("counts").field("utf16_units").num(), 2);
    assert_eq!(report.field("counts").field("graphemes").num(), 1);
    let scalars = report.field("scalars").list();
    assert_eq!(scalars.len(), 2);
    let s0 = scalars.first().unwrap();
    assert_eq!(s0.field("byte_span").span(), 0..1);
    assert_eq!(s0.field("utf16_span").span(), 0..1);
    assert_eq!(s0.field("raw_hex").text(), "65");
    assert_eq!(s0.field("escaped").text(), "e");
    assert_eq!(s0.field("ccc").num(), 0);
    assert_eq!(s0.field("grapheme_index").num(), 0);
    assert_eq!(s0.field("grapheme_boundary_before"), &Json::Bool(true));

    let s1 = scalars.get(1).unwrap();
    assert_eq!(s1.field("byte_span").span(), 1..3);
    assert_eq!(s1.field("utf16_span").span(), 1..2);
    assert_eq!(s1.field("raw_hex").text(), "CC 81");
    assert_eq!(s1.field("escaped").text(), "\\u{0301}");
    assert_eq!(s1.field("ccc").num(), 230);
    assert_eq!(s1.field("grapheme_index").num(), 0);
    assert_eq!(s1.field("grapheme_boundary_before"), &Json::Bool(false));

    if cfg!(feature = "anatomy") {
        assert_eq!(s0.field("general_category").text(), "Ll");
        assert_eq!(s0.field("raw_script").text(), "Latn");
        assert!(
            s0.field("script_extensions")
                .list()
                .iter()
                .map(Json::text)
                .eq(["Latn"])
        );
        assert_eq!(s1.field("general_category").text(), "Mn");
        assert_eq!(s1.field("raw_script").text(), "Zinh");
        assert!(
            s1.field("script_extensions")
                .list()
                .iter()
                .any(|x| x.text() == "Latn")
        );
    } else {
        assert_eq!(s0.field("general_category").text(), "unavailable");
        assert_eq!(s0.field("raw_script").text(), "unavailable");
        assert_eq!(s0.field("script_extensions"), &Json::Null);
    }

    // Arabic ("سلام")
    let arabic = std::fs::read(format!("{FIXTURES}/arabic.input")).unwrap();
    let ar_json = pipe(&["anatomy", "--format=json"], &arabic);
    assert_eq!(ar_json.status.code(), Some(0));
    let ar = Json::parse(&ar_json.stdout);
    assert_eq!(ar.field("counts").field("graphemes").num(), 4);
    if cfg!(feature = "anatomy") {
        assert_eq!(
            ar.field("scalars")
                .list()
                .first()
                .unwrap()
                .field("raw_script")
                .text(),
            "Arab"
        );
    }

    // Emoji ZWJ sequence ("👩‍🔬") -> 3 scalars, 5 UTF-16 units, 1 grapheme cluster
    let zwj = "\u{1F469}\u{200D}\u{1F52C}".as_bytes();
    let zwj_json = pipe(&["anatomy", "--format=json"], zwj);
    assert_eq!(zwj_json.status.code(), Some(0));
    let zwj_r = Json::parse(&zwj_json.stdout);
    assert_eq!(zwj_r.field("counts").field("bytes").num(), 11);
    assert_eq!(zwj_r.field("counts").field("scalars").num(), 3);
    assert_eq!(zwj_r.field("counts").field("utf16_units").num(), 5);
    assert_eq!(zwj_r.field("counts").field("graphemes").num(), 1);
    let zwj_scalars = zwj_r.field("scalars").list();
    assert_eq!(
        zwj_scalars.get(1).unwrap().field("escaped").text(),
        "\\u{200D}"
    );
    assert_eq!(
        zwj_scalars
            .get(1)
            .unwrap()
            .field("grapheme_boundary_before"),
        &Json::Bool(false)
    );
    if cfg!(feature = "anatomy") {
        assert_eq!(
            zwj_scalars.first().unwrap().field("raw_script").text(),
            "Zyyy"
        );
        assert_eq!(
            zwj_scalars.get(1).unwrap().field("raw_script").text(),
            "Zinh"
        );
    }
}

#[test]
fn anatomy_stops_cleanly_at_malformed_utf8_and_utf16le_lone_surrogate() {
    // Malformed UTF-8: valid prefix 'a' [0..1), invalid [1..3)
    let bad_utf8 = b"a\xE2\x82b";
    let out = pipe(&["anatomy", "--format=json"], bad_utf8);
    assert_eq!(out.status.code(), Some(1));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("outcome").text(), "invalid");
    assert_eq!(report.field("decode_status").text(), "failed");
    assert_eq!(report.field("valid_prefix_end").num(), 1);
    assert_eq!(report.field("scalars").list().len(), 1);
    assert_eq!(
        report
            .field("scalars")
            .list()
            .first()
            .unwrap()
            .field("escaped")
            .text(),
        "a"
    );
    let failure = report.field("failure");
    assert_eq!(failure.field("start").num(), 1);
    assert_eq!(failure.field("end").num(), 3);
    assert_eq!(failure.field("raw_hex").text(), "E2 82");
    assert!(failure.field("reason").text().contains("invalid UTF-8"));

    let bad_utf8_human = pipe(&["anatomy"], bad_utf8);
    assert_eq!(bad_utf8_human.status.code(), Some(1));
    let human_s = text(&bad_utf8_human);
    assert!(human_s.contains("[1..3)"), "{human_s}");
    assert!(human_s.contains("E2 82"), "{human_s}");

    // UTF-16LE with valid 'A' [0..2) followed by unpaired high surrogate [2..4)
    let bad_u16le = [0x41, 0x00, 0x00, 0xD8, 0x42, 0x00];
    let out = pipe(
        &["anatomy", "--encoding", "utf16le", "--format=json"],
        &bad_u16le,
    );
    assert_eq!(out.status.code(), Some(1));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("decode_status").text(), "failed");
    assert_eq!(report.field("encoding").text(), "utf-16le");
    assert_eq!(report.field("valid_prefix_end").num(), 2);
    assert_eq!(report.field("scalars").list().len(), 1);
    let first = report.field("scalars").list().first().unwrap();
    assert_eq!(first.field("byte_span").span(), 0..2);
    assert_eq!(first.field("utf16_span").span(), 0..1);
    assert_eq!(first.field("raw_hex").text(), "41 00");
    assert_eq!(first.field("escaped").text(), "A");
    assert_eq!(report.field("failure").field("start").num(), 2);
    assert_eq!(report.field("failure").field("end").num(), 4);
    assert_eq!(report.field("failure").field("raw_hex").text(), "00 D8");
    assert!(
        report
            .field("failure")
            .field("reason")
            .text()
            .contains("high surrogate")
    );

    // UTF-16BE valid supplementary emoji '😀'
    let ok_u16be = [0xD8, 0x3D, 0xDE, 0x00];
    let out = pipe(
        &["anatomy", "--encoding", "utf16be", "--format=json"],
        &ok_u16be,
    );
    assert_eq!(out.status.code(), Some(0));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("decode_status").text(), "complete");
    assert_eq!(report.field("encoding").text(), "utf-16be");
    let first = report.field("scalars").list().first().unwrap();
    assert_eq!(first.field("byte_span").span(), 0..4);
    assert_eq!(first.field("utf16_span").span(), 0..2);
    assert_eq!(first.field("raw_hex").text(), "D8 3D DE 00");
}

#[test]
fn anatomy_validates_and_preserves_original_coordinates_with_range_and_input_cap() {
    // --range 1..3 on "ae\u{0301}z" (bytes: a=[0..1), e=[1..2), \u{0301}=[2..4), z=[4..5))
    // Straddling byte 2 selects e [1..2) and \u{0301} [2..4) with original coordinates preserved.
    let input = "ae\u{0301}z".as_bytes();
    let out = pipe(&["anatomy", "--range", "1..3", "--format=json"], input);
    assert_eq!(out.status.code(), Some(0));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("range").span(), 1..3);
    let scalars = report.field("scalars").list();
    assert_eq!(scalars.len(), 2);
    assert_eq!(scalars.first().unwrap().field("index").num(), 1);
    assert_eq!(scalars.first().unwrap().field("byte_span").span(), 1..2);
    assert_eq!(scalars.first().unwrap().field("utf16_span").span(), 1..2);
    assert_eq!(scalars.first().unwrap().field("grapheme_index").num(), 1);
    assert_eq!(scalars.get(1).unwrap().field("index").num(), 2);
    assert_eq!(scalars.get(1).unwrap().field("byte_span").span(), 2..4);
    assert_eq!(scalars.get(1).unwrap().field("utf16_span").span(), 2..3);
    assert_eq!(scalars.get(1).unwrap().field("grapheme_index").num(), 1);

    // Invalid ranges -> exit 2
    for bad_range in ["3..1", "abc", "0..", "..2", "0..99"] {
        let out = pipe(&["anatomy", "--range", bad_range], b"hello");
        assert_eq!(out.status.code(), Some(2), "range={bad_range}");
    }

    // An input over --input-bytes is not decoded: exit 3
    let out = pipe(
        &["anatomy", "--input-bytes", "3", "--format=json"],
        b"abcdef",
    );
    assert_eq!(out.status.code(), Some(3));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("outcome").text(), "not-evaluated");
    assert_eq!(report.field("error").field("limit").num(), 3);
    assert!(report.get("decode_status").is_none());
}

#[test]
fn explain_reports_pass_repairs_no_single_interval_refuse_and_stops() {
    // 1. PASS with non-nfc repair on "e\u{0301}"
    let nfd = "e\u{0301}".as_bytes();
    let human = pipe(&["explain", "--repair", "non-nfc"], nfd);
    assert_eq!(human.status.code(), Some(0));
    assert_eq!(
        text(&human),
        "<stdin>: explain: pass | Selected checks (repairs non-nfc)\n\
         \x20 counts   output 2 bytes, 1 scalar, 1 UTF-16 unit, 1 grapheme\n\
         \x20 accepted [0..2)  \"\\u{00E9}\"\n\
         \x20 repair   non-nfc | orig [0..3) -> pass [0..3) -> output [0..2)\n\
         \x20          original hex: 65 CC 81 (U+0065 LATIN SMALL LETTER E, U+0301 COMBINING ACUTE \
         ACCENT) -> accepted hex: C3 A9 | replacement: \"\\u{00E9}\"\n"
    );

    let json = pipe(&["explain", "--repair", "non-nfc", "--format=json"], nfd);
    assert_eq!(json.status.code(), Some(0));
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("schema").num(), 10);
    assert_eq!(report.field("operation").text(), "explain");
    assert_eq!(
        report.field("label").text(),
        "Selected checks (repairs non-nfc)"
    );
    assert_eq!(report.field("outcome").text(), "pass");
    assert!(report.get("refusal").is_none());
    let repairs = report.field("accepted").field("repairs").list();
    assert_eq!(repairs.len(), 1);
    let r0 = repairs.first().unwrap();
    assert_eq!(r0.field("rule").text(), "non-nfc@1");
    assert_eq!(r0.field("source").field("span").span(), 0..3);
    assert_eq!(r0.field("before").span(), 0..3);
    assert_eq!(r0.field("surviving").span(), 0..2);
    assert_eq!(report.field("output").text(), "\u{e9}");

    // 2. PASS with outer-whitespace -> explicit no-single-interval (never claiming deletion)
    let ws = b" a ";
    let ws_human = pipe(&["explain", "--repair", "outer-whitespace"], ws);
    assert_eq!(ws_human.status.code(), Some(0));
    let ws_stdout = text(&ws_human);
    assert!(ws_stdout.contains("no-single-interval"), "{ws_stdout}");
    assert!(!ws_stdout.contains("deleted"), "{ws_stdout}");

    let ws_json = pipe(
        &["explain", "--repair", "outer-whitespace", "--format=json"],
        ws,
    );
    assert_eq!(ws_json.status.code(), Some(0));
    let ws_r = Json::parse(&ws_json.stdout);
    let ws_repairs = ws_r.field("accepted").field("repairs").list();
    assert_eq!(ws_repairs.len(), 2);
    assert_eq!(ws_repairs.first().unwrap().field("surviving"), &Json::Null);

    // 3. Hostile control / bidi -> REFUSE with escaped text, zero raw controls on stdout
    let hostile = "a\x07\u{202E}b".as_bytes();
    let ref_out = pipe(
        &[
            "explain",
            "--reject",
            "controls",
            "--reject",
            "direction-overrides",
            "--range",
            "2..5",
            "--full-source",
        ],
        hostile,
    );
    assert_eq!(ref_out.status.code(), Some(1));
    assert!(
        ref_out.stdout.is_ascii(),
        "stdout must never emit raw controls/bidi"
    );
    assert!(!ref_out.stdout.contains(&0x07));
    assert_eq!(
        text(&ref_out),
        "<stdin>: explain: refused (controls matched U+0007 BELL at bytes 1..2) | Selected checks (rejects controls, rejects \
         direction-overrides)\n\
         \x20 refused: 2 places (rule matches: direction-overrides 1; controls 1)\n\
         \x20 range    [2..5)  hex: E2 80 AE  \"\\u{202E}\"\n\
         \x20 place    [2..5)  direction-overrides matched U+202E RIGHT-TO-LEFT OVERRIDE [in range]\n\
         \x20          original hex: E2 80 AE\n\
         \x20 1 place outside --range\n\
         \x20 Refused value at the candidate check  a\\u{0007}\\u{202E}b\n\
         \x20 Source \"<stdin>\"  a\\u{0007}\\u{202E}b\n"
    );

    let ref_json = pipe(
        &[
            "explain",
            "--reject",
            "controls",
            "--reject",
            "direction-overrides",
            "--format=json",
        ],
        hostile,
    );
    assert_eq!(ref_json.status.code(), Some(1));
    let ref_r = Json::parse(&ref_json.stdout);
    assert_eq!(ref_r.field("outcome").text(), "refuse");
    let listed = violations(&ref_r);
    assert_eq!(listed.len(), 2);
    assert_eq!(
        listed.first().unwrap().field("reason").field("rule").text(),
        "controls@1"
    );
    assert_eq!(
        listed
            .first()
            .unwrap()
            .field("location")
            .field("span")
            .span(),
        1..2
    );
    assert_eq!(
        listed.get(1).unwrap().field("reason").field("rule").text(),
        "direction-overrides@1"
    );
    assert_eq!(
        listed
            .get(1)
            .unwrap()
            .field("location")
            .field("span")
            .span(),
        2..5
    );

    // 4. Too little storage -> STOPPED exit 3, with no result
    let stop_args = [
        "explain",
        "--policy",
        "prose",
        "--allow",
        "latin-text",
        "--storage-bytes",
        "0",
    ];
    let stop_out = pipe(&stop_args, b"hello\r\nworld");
    assert_eq!(stop_out.status.code(), Some(3));
    assert_eq!(
        text(&stop_out),
        "<stdin>: explain: stopped: needs more working storage than the 0-byte storage cap; raise \
         --storage-bytes, to at most 66400, the default for an input of this length\n"
    );

    let stop_json = pipe(
        &[&stop_args[..], &["--detail", "--format=json"]].concat(),
        b"hello\r\nworld",
    );
    assert_eq!(stop_json.status.code(), Some(3));
    let stop_r = Json::parse(&stop_json.stdout);
    assert_eq!(stop_r.field("outcome").text(), "stopped");
    assert_eq!(
        stop_r.field("error").field("kind").text(),
        "storage_capacity"
    );
    assert_eq!(stop_r.field("error").field("limit").num(), 0);
    assert!(stop_r.get("accepted").is_none());
    assert!(stop_r.get("source").is_none());

    // 5. Missing policy selector or invalid range -> exit 2 usage error
    let no_pol = pipe(&["explain"], b"hello");
    assert_eq!(no_pol.status.code(), Some(2));
    let bad_range = pipe(
        &["explain", "--repair", "non-nfc", "--range", "10..20"],
        b"hi",
    );
    assert_eq!(bad_range.status.code(), Some(2));

    // 6. An input over --input-bytes -> NOT EVALUATED exit 3, even with an out-of-bounds range
    let ib_out = pipe(
        &[
            "explain",
            "--repair",
            "non-nfc",
            "--input-bytes",
            "2",
            "--range",
            "10..20",
        ],
        b"abcdef",
    );
    assert_eq!(ib_out.status.code(), Some(3));
    let ib_stdout = text(&ib_out);
    assert!(
        ib_stdout.contains(
            "<stdin>: explain: not evaluated: longer than the 2-byte input cap; to check it, \
             raise --input-bytes"
        ),
        "{ib_stdout}"
    );

    // 7. UTF-16LE explain with non-nfc repair keeps original UTF-16LE byte ranges and hex
    let u16le_nfd = [0x65, 0x00, 0x01, 0x03]; // "e\u{0301}" in UTF-16LE
    let u16_args = ["explain", "--encoding", "utf16le", "--repair", "non-nfc"];
    let u16_json = pipe(&[&u16_args[..], &["--format=json"]].concat(), &u16le_nfd);
    assert_eq!(u16_json.status.code(), Some(0));
    let u16_r = Json::parse(&u16_json.stdout);
    assert_eq!(u16_r.field("encoding").text(), "utf-16le");
    assert_eq!(u16_r.field("outcome").text(), "pass");
    assert_eq!(
        u16_r
            .field("accepted")
            .field("ingress")
            .field("encoding")
            .text(),
        "utf-16le"
    );
    let u16_rep = u16_r
        .field("accepted")
        .field("repairs")
        .list()
        .first()
        .unwrap();
    assert_eq!(u16_rep.field("source").field("span").span(), 0..4);
    let u16_human = pipe(&u16_args, &u16le_nfd);
    assert!(
        text(&u16_human).contains(
            "original hex: 65 00 01 03 (U+0065 LATIN SMALL LETTER E, U+0301 COMBINING ACUTE \
             ACCENT) -> accepted hex: C3 A9"
        ),
        "{}",
        shown(&u16_human)
    );
}

#[test]
fn explain_gives_the_refused_value_only_with_detail() {
    let medium = b"abcdefgh\x01ijklmnop";
    let full = pipe(
        &[
            "explain",
            "--reject",
            "controls",
            "--detail",
            "--full-source",
            "--format=json",
        ],
        medium,
    );
    assert_eq!(full.status.code(), Some(1));
    let full_r = Json::parse(&full.stdout);
    assert_eq!(full_r.field("source").text(), "abcdefgh\\u{0001}ijklmnop");
    let diagnostic = full_r.field("refusal").field("diagnostic");
    assert_eq!(diagnostic.field("at").field("stage").text(), "candidate");
    assert_eq!(diagnostic.field("text").text(), "abcdefgh\u{1}ijklmnop");

    let plain = pipe(
        &["explain", "--reject", "controls", "--format=json"],
        medium,
    );
    assert_eq!(plain.status.code(), Some(1));
    let plain_r = Json::parse(&plain.stdout);
    assert!(plain_r.field("refusal").get("diagnostic").is_none());
    assert!(plain_r.get("source").is_none());

    // An output cap too small for any report gives the capacity error alone.
    let capped = pipe(
        &[
            "explain",
            "--reject",
            "controls",
            "--report-bytes",
            "16",
            "--format=json",
        ],
        medium,
    );
    assert_eq!(capped.status.code(), Some(3));
    assert_minimal_stop(&capped.stdout, "explain", 16);
    let capped = pipe(
        &["explain", "--reject", "controls", "--report-bytes", "16"],
        medium,
    );
    assert_eq!(capped.status.code(), Some(3));
    assert!(capped.stderr.is_empty());
    assert_eq!(
        text(&capped),
        "<stdin>: explain: stopped: the report does not fit the 16-byte report cap; raise --report-bytes\n"
    );
}

#[test]
fn anatomy_bounds_massive_grapheme_excerpt_and_respects_zero_findings() {
    let mut cluster = String::from("a");
    for _ in 0..80 {
        cluster.push('\u{0301}');
    }
    let out = pipe(&["anatomy", "--format=json"], cluster.as_bytes());
    assert_eq!(out.status.code(), Some(0));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("counts").field("graphemes").num(), 1);
    let graphemes = report.field("graphemes").list();
    assert_eq!(graphemes.len(), 1);
    let escaped = graphemes.first().unwrap().field("escaped").text();
    assert!(escaped.ends_with("..."), "{escaped}");
    assert!(escaped.len() <= 259, "len={}", escaped.len());

    // --findings 0 omits all scalars and graphemes cleanly without failing.
    let zero = pipe(
        &["anatomy", "--findings", "0", "--format=json"],
        cluster.as_bytes(),
    );
    assert_eq!(zero.status.code(), Some(0));
    let zero_r = Json::parse(&zero.stdout);
    assert!(zero_r.field("scalars").list().is_empty());
    assert!(zero_r.field("graphemes").list().is_empty());
    assert_eq!(zero_r.field("omitted_scalars").num(), 81);
    assert_eq!(zero_r.field("omitted_graphemes").num(), 1);
}

#[test]
fn policy_strings_select_policies_and_report_the_pinned_string() {
    use text_policy::{
        Action, BomMode, Edition, LimitBounds, PackId, PolicyBuilder, PresetId, Repertoire, RuleId,
        Unit,
    };

    let prose_latin = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    let pinned = prose_latin.as_str();

    // A pinned string is used as given, with nothing extra on stderr.
    let output = pipe(&["--policy-string", pinned, "--format=json"], b"Hello");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("label").text(), "prose (latin-text)");
    assert_eq!(report.field("policy").field("policy_string").text(), pinned);

    // A short form expands under the newest installed edition to the same pinned string, which
    // the JSON report gives; nothing goes to stderr.
    let output = pipe(
        &["--policy-string", "prose:latin-text", "--format=json"],
        b"Hello",
    );
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("policy").field("policy_string").text(), pinned);
    assert_eq!(
        report.field("policy").field("edition").text(),
        Edition::newest().unwrap().id()
    );

    let label_3 = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(3),
            },
        )
        .bom(BomMode::StripEncodedSignature)
        .build()
        .unwrap();
    let output = pipe(
        &[
            "explain",
            "--policy-string",
            "label:any:bom=strip,graphemes=..3",
        ],
        b"Hello",
    );
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.starts_with("<stdin>: explain: refused"), "{stdout}");
    assert!(
        stdout
            .lines()
            .next()
            .unwrap()
            .ends_with("| label, modified (at most 3 graphemes, strips a byte-order mark)"),
        "{stdout}"
    );
    assert!(output.stderr.is_empty());
    let printed = command()
        .args([
            "--print-policy-string",
            "--policy-string",
            "label:any:bom=strip,graphemes=..3",
        ])
        .output()
        .unwrap();
    assert_eq!(printed.stdout, format!("{label_3}\n").into_bytes());

    let repair_nfc = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC, Action::Repair)
        .build()
        .unwrap();
    let output = pipe(
        &["--policy-string", "any:non-nfc=repair", "--write"],
        "e\u{0301}".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, "\u{e9}".as_bytes());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        stderr,
        "<stdin>: Selected checks (repairs non-nfc): accepted with 1 repair (the output differs) \
         | wrote 2 bytes to standard output\n<stdin>:1:1: change[non-nfc]: replaced U+0065 LATIN SMALL LETTER E, U+0301 COMBINING ACUTE ACCENT with U+00E9 LATIN SMALL LETTER E WITH ACUTE, which looks the same, spelled in NFC\n"
    );
    let printed = command()
        .args([
            "--print-policy-string",
            "--policy-string",
            "any:non-nfc=repair",
        ])
        .output()
        .unwrap();
    assert_eq!(printed.stdout, format!("{repair_nfc}\n").into_bytes());

    // --print-policy-string writes the pinned string for any policy selector.
    for args in [
        &[
            "--print-policy-string",
            "--policy",
            "prose",
            "--allow",
            "latin-text",
        ][..],
        &[
            "--print-policy-string",
            "--policy-string",
            "prose:latin-text",
        ][..],
        &["--print-policy-string", "--policy-string", pinned][..],
    ] {
        let output = command().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert_eq!(
            output.stdout,
            format!("{pinned}\n").into_bytes(),
            "{args:?}"
        );
        assert!(output.stderr.is_empty(), "{args:?}");
    }
    let strip = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::unrestricted())
        .bom(BomMode::StripEncodedSignature)
        .build()
        .unwrap();
    let output = pipe(
        &["--print-policy-string", "--policy", "-"],
        format!("{strip}\n").as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, format!("{strip}\n").into_bytes());

    let check = &pinned[pinned.len() - 16..];
    let wrong_check = if check.ends_with('0') { "1" } else { "0" };
    let wrong = format!("{}{wrong_check}", &pinned[..pinned.len() - 1]);
    let wrong_error = format!(
        "invalid policy string: its checksum \"{}\" (bytes {}..{}) does not match the rest of the \
         string",
        &wrong[wrong.len() - 16..],
        wrong.len() - 16,
        wrong.len()
    );

    // Invalid strings and combinations are usage errors.
    for (args, expected) in [
        (
            &["--policy-string", wrong.as_str()][..],
            wrong_error.as_str(),
        ),
        (
            &["--policy-string", "prose:latin-text:1529e725d7362276"][..],
            "only a tp1: string carries a checksum",
        ),
        (
            &["--policy-string", "tp1:latin-text:1529e725d7362276"][..],
            "expected tp1:EDITION:REPERTOIRE[:SETTINGS]:CHECK",
        ),
        (
            &["--policy-string", "prose:any", "--policy", "prose"][..],
            "--policy-string and --policy both give a base policy",
        ),
        (
            &["--policy-string", "prose:any", "--policy", "policy.tp1"][..],
            "--policy-string and --policy both give a base policy",
        ),
        (
            &[
                "--policy-string",
                "prose:any",
                "--policy-string",
                "label:any",
            ][..],
            "--policy-string and --policy-string both give a base policy",
        ),
        (
            &["--print-policy-string"][..],
            "--print-policy-string requires",
        ),
        (
            &["--print-policy-string", "--policy", "prose", "--detail"][..],
            "--print-policy-string cannot be combined",
        ),
        (
            &["--print-policy-string", "--policy", "prose", "in.txt"][..],
            "--print-policy-string takes no input path",
        ),
        (
            &["anatomy", "--policy-string", "prose:any"][..],
            "anatomy does not take a policy, but --policy-string was given",
        ),
    ] {
        let output = command().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }
}

/// A fresh directory for one test, with `files` written into it.
fn scratch(name: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
    let dir = temp_file(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, bytes) in files {
        std::fs::write(dir.join(file), bytes).unwrap();
    }
    dir
}

#[test]
fn several_inputs_each_get_a_result_and_the_batch_exits_by_precedence() {
    let dir = scratch(
        "batch",
        &[
            ("ok.rs", b"fn main() {}\n"),
            ("bidi.rs", "let s = \"\u{202E}\";\n".as_bytes()),
            ("big.rs", b"0123456789\n"),
            ("-", b"a file named -\n"),
        ],
    );
    let run = |args: &[&str], stdin: &[u8]| {
        let mut child = command()
            .current_dir(&dir)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin).unwrap();
        child.wait_with_output().unwrap()
    };

    // Each path in order, each with its own result; a missing file does not stop the others,
    // and the batch exits with the first status present in the order 2, 4, 3, 1, 0.
    let output = run(
        &["--policy", "source", "ok.rs", "missing.rs", "bidi.rs"],
        b"",
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output),
        "bidi.rs: source: refused: 1 place\n  \
         Review of the original input: 1 warning (run text-inspect bidi.rs).\n\
         bidi.rs:1:10: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE\n  \
         to preview a cleaning: text-inspect clean --policy source --remove direction-controls \
         bidi.rs\n\
         checked 3 inputs: 1 refused, 1 unreadable, 1 passed\n"
    );
    assert_eq!(
        std::str::from_utf8(&output.stderr).unwrap(),
        format!(
            "missing.rs: cannot read \"missing.rs\" ({})\n",
            missing_message()
        )
    );
    let output = run(
        &[
            "--policy",
            "source",
            "--input-bytes",
            "10",
            "ok.rs",
            "big.rs",
            "bidi.rs",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(3));
    assert!(
        text(&output).contains(
            "big.rs: source: not evaluated: 11 bytes, longer than the 10-byte input cap; to \
             check it, raise --input-bytes to at least 11\n"
        ),
        "{}",
        shown(&output)
    );

    // A list names literal paths, one per line or ended by NUL: `-` is the file of that name.
    for (list, null) in [
        (&b"ok.rs\n-\nbidi.rs\n"[..], false),
        (b"ok.rs\0-\0bidi.rs", true),
    ] {
        let mut args = vec!["--policy", "source", "--files-from", "-", "--format=json"];
        if null {
            args.push("--null");
        }
        let output = run(&args, list);
        assert_eq!(output.status.code(), Some(1));
        let envelope = Json::parse(&output.stdout);
        assert_eq!(envelope.field("schema").num(), 10);
        assert_eq!(envelope.field("inputs").num(), 3);
        assert_eq!(envelope.field("exit").num(), 1);
        assert_eq!(envelope.field("outcomes").field("pass").num(), 2);
        assert_eq!(envelope.field("outcomes").field("refuse").num(), 1);
        let results = envelope.field("results").list();
        let paths: Vec<&str> = results.iter().map(|r| r.field("path").text()).collect();
        assert_eq!(paths, ["ok.rs", "-", "bidi.rs"]);
        assert_eq!(
            results[1]
                .field("accepted")
                .field("counts")
                .field("bytes")
                .num(),
            15
        );
        let violation = first_violation(&results[2]);
        assert_eq!(violation.field("line").num(), 1);
        assert_eq!(violation.field("column").num(), 10);
    }

    // JSON Lines: one complete document per input, an unreadable one included.
    let output = run(
        &[
            "--policy",
            "source",
            "--format=jsonl",
            "ok.rs",
            "missing.rs",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(2));
    let lines: Vec<Json> = text(&output)
        .lines()
        .map(|line| Json::parse(line.as_bytes()))
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].field("outcome").text(), "pass");
    assert_eq!(lines[1].field("outcome").text(), "error");
    assert_eq!(lines[1].field("exit").num(), 2);
    assert_eq!(lines[1].field("error").field("kind").text(), "io");
    assert_eq!(lines[1].field("path").text(), "missing.rs");
    assert!(output.stderr.is_empty());

    // Standard input takes the name --stdin-filename gives it.
    let output = run(
        &["--policy", "source", "--stdin-filename", "src/lib.rs", "-"],
        "x\u{200B}".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output).contains("src/lib.rs:1:2: error[invisibles]: U+200B ZERO WIDTH SPACE\n"),
        "{}",
        shown(&output)
    );
    let output = run(
        &[
            "--policy",
            "source",
            "--stdin-filename",
            "src/lib.rs",
            "--format=json",
            "-",
        ],
        b"x",
    );
    assert_eq!(
        Json::parse(&output.stdout).field("path").text(),
        "src/lib.rs"
    );

    // An invalid shared policy stops the run before any file is read.
    let output = run(&["--policy", "nope", "ok.rs", "bidi.rs"], b"");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn github_annotations_escape_their_syntax_and_name_unreadable_inputs() {
    let dir = scratch(
        "github",
        &[
            ("a,b:c%.rs", "x\n\u{202E}\n".as_bytes()),
            ("ok.rs", b"ok\n"),
        ],
    );
    let output = command()
        .current_dir(&dir)
        .args([
            "--policy",
            "source",
            "--format",
            "github",
            "a,b:c%.rs",
            "ok.rs",
            "missing.rs",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output),
        format!(
            "::error file=a%2Cb%3Ac%25.rs,line=2,col=1,title=direction-overrides::U+202E \
             RIGHT-TO-LEFT OVERRIDE; to preview a cleaning: text-inspect clean --policy source \
             --remove direction-controls 'a,b:c%25.rs'\n\
             ::error file=missing.rs::cannot read \"missing.rs\" ({})\n\
             checked 3 inputs under `source` (2 annotations): 1 refused, 1 unreadable, 1 passed\n\
             - refused: `a,b:c%.rs`\n\
             - unreadable: `missing.rs`\n",
            missing_message()
        )
    );
    // A name with a control character is escaped, so it cannot act on a terminal or a log, and
    // a notice says the annotation may not attach to the file, whose real name differs. The
    // policy refuses the name itself, on the file.
    let output = pipe(
        &[
            "--format",
            "github",
            "--reject",
            "controls",
            "--stdin-filename",
            "evil\u{1B}[31m\n::error::x",
            "-",
        ],
        b"\x01",
    );
    let lines: Vec<&str> = text(&output).lines().collect();
    assert_eq!(lines.len(), 3, "{}", shown(&output));
    assert_eq!(
        lines[0],
        "::error file=evil\\u{001B}[31m%0A%3A%3Aerror%3A%3Ax,title=file name::Selected checks \
         (rejects controls): refused: the file name holds U+001B ESCAPE (controls), U+000A LINE \
         FEED (LF) (controls); rename the file, or give its path a line in .text-policy"
    );
    assert!(
        lines[1].starts_with(
            "::error file=evil\\u{001B}[31m%0A%3A%3Aerror%3A%3Ax,line=1,col=1,title=controls::\
             U+0001 START OF HEADING"
        ),
        "{}",
        shown(&output)
    );
    assert_eq!(
        lines[2],
        "::notice title=text-inspect::the name evil\\u{001B}[31m\\u{000A}::error::x holds \
         characters that act or hide, so its annotations name it escaped and may not attach to the \
         file"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// GitHub annotations keep the statuses of the other formats: a cut list ends with an annotation
/// saying how much it left out, a report too small even for that stops with exit 3, errors are
/// `::error` commands, and `--github-level error` makes findings errors.
#[test]
fn github_annotations_say_what_they_left_out_and_keep_every_status() {
    let many: Vec<u8> = b"x\xE2\x80\xAEy\n".repeat(500);
    let dir = scratch(
        "github-cut",
        &[
            ("many.rs", &many),
            ("ctl.txt", b"a\x01b\x02c\x03\n"),
            ("old.rs", b"abc\n"),
            ("new.rs", "a\u{202E}bc\n".as_bytes()),
        ],
    );
    let run = |args: &[&str]| {
        let output = command()
            .current_dir(&dir)
            .arg("--format=github")
            .args(args)
            .output()
            .unwrap();
        assert!(output.stderr.is_empty(), "{args:?}");
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
        )
    };
    let (code, out) = run(&["--policy", "source", "many.rs"]);
    assert_eq!(code, Some(1));
    assert!(
        out.ends_with(
            "::warning file=many.rs,title=text-inspect::436 further rule matches not listed (a \
             refusal keeps its first 64)\n"
        ),
        "{out}"
    );
    let (code, out) = run(&["--detail", "many.rs"]);
    assert_eq!(code, Some(1));
    assert!(
        out.ends_with(
            "::warning file=many.rs,title=text-inspect::400 further warning locations not listed \
             (raise --findings to list more)\n"
        ),
        "{out}"
    );
    let (code, out) = run(&["--findings", "0", "ctl.txt"]);
    assert_eq!(code, Some(1));
    assert_eq!(
        out,
        "::warning file=ctl.txt,title=text-inspect::3 further warning locations not listed (raise \
         --findings to list more)\n"
    );
    // A report cap too small for the findings and that annotation stops, as text and JSON do.
    for args in [
        &["--report-bytes", "10", "ctl.txt"][..],
        &["--report-bytes", "100", "ctl.txt"][..],
    ] {
        let (code, out) = run(args);
        assert_eq!(code, Some(3), "{args:?}");
        assert!(
            out.starts_with("::error file=ctl.txt::stopped: the report does not fit"),
            "{out}"
        );
    }
    let (code, out) = run(&["--github-level", "error", "--policy", "source", "new.rs"]);
    assert_eq!(code, Some(1));
    assert_eq!(
        out,
        "::error file=new.rs,line=1,col=2,title=direction-overrides::U+202E \
         RIGHT-TO-LEFT OVERRIDE; to preview a cleaning: text-inspect clean --policy source \
         --remove direction-controls new.rs\n"
    );
    let (code, out) = run(&["compare", "old.rs", "new.rs"]);
    assert_eq!(code, Some(1));
    assert_eq!(
        out,
        "::warning file=new.rs,line=1,col=2,title=compare::before 1:2: added U+202E RIGHT-TO-LEFT \
         OVERRIDE\n"
    );
    assert_eq!(
        run(&["compare", "old.rs", "old.rs"]),
        (Some(0), String::new())
    );
    // Usage, policy and edition errors are annotations on standard output too.
    for (args, exit, message) in [
        (&["--quiet", "ctl.txt"][..], 2, "--quiet reports nothing"),
        (
            &["--policy", "prose@2"][..],
            2,
            "is not available in this build",
        ),
        (&["--edition", "u99", "ctl.txt"][..], 4, "is not installed"),
        (&["anatomy", "ctl.txt"][..], 2, "writes no annotations"),
        (
            &["--github-level", "notice", "ctl.txt"][..],
            2,
            "expected warning or error",
        ),
    ] {
        let (code, out) = run(args);
        assert_eq!(code, Some(exit), "{args:?}");
        assert!(
            out.starts_with("::error::text-inspect: "),
            "{args:?}: {out}"
        );
        assert!(out.contains(message), "{args:?}: {out}");
    }
    let output = command()
        .current_dir(&dir)
        .args(["--github-level", "error", "ctl.txt"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn every_error_is_a_json_document_under_json_formats() {
    for (args, exit, kind) in [
        (&["--format=json", "--reject", "nosuch"][..], 2, "usage"),
        (&["--format", "jsonl", "--bogus"][..], 2, "usage"),
        (
            &["--format=json", "--policy-string", "prose:latin-tex"][..],
            2,
            "policy",
        ),
        (
            &["--format=json", "--policy", "/nonexistent/policy.tp1"][..],
            2,
            "io",
        ),
        (
            &["--format=json", "--edition", "u99"][..],
            4,
            "edition_unavailable",
        ),
    ] {
        let output = pipe(args, b"text");
        assert_eq!(output.status.code(), Some(exit), "{args:?}");
        assert!(output.stderr.is_empty(), "{args:?}");
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("schema").num(), 10);
        assert_eq!(report.field("outcome").text(), "error", "{args:?}");
        assert_eq!(
            Some(report.field("exit").num()),
            usize::try_from(exit).ok(),
            "{args:?}"
        );
        let error = report.field("error");
        assert_eq!(error.field("kind").text(), kind, "{args:?}");
        assert!(!error.field("message").text().is_empty());
        if kind == "edition_unavailable" {
            assert_eq!(error.field("requested_edition").text(), "u99");
            let installed = error.field("installed_editions").list();
            assert!(installed.iter().map(Json::text).eq(["u18.0r1"]));
        }
    }
    // The text format says the same on standard error, and an unavailable edition exits 4.
    let output = pipe(&["--edition", "u99"], b"text");
    assert_eq!(output.status.code(), Some(4));
    assert!(output.stdout.is_empty());
    // A message quoting a huge value is cut, so the document stays small.
    let huge = "x".repeat(20_000);
    let output = pipe(&["--format=json", "--reject", &huge], b"");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.len() < 4096, "{}", output.stdout.len());
    Json::parse(&output.stdout);
}

#[test]
fn a_policy_is_a_base_changed_by_modifiers_in_a_fixed_order() {
    // --permit removes a preset's rule; the order of the options does not matter.
    for args in [
        &[
            "--permit",
            "mixed-script-words",
            "--policy",
            "label",
            "--format=json",
        ][..],
        &[
            "--policy",
            "label",
            "--permit",
            "mixed-script-words",
            "--format=json",
        ],
    ] {
        let output = pipe(args, "p\u{0430}ssword".as_bytes());
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        let report = Json::parse(&output.stdout);
        assert_eq!(
            report.field("label").text(),
            "label, modified (permits mixed-script-words)"
        );
    }
    // A short form combines with modifiers and names the result modified, and nothing routine
    // goes to standard error.
    let output = pipe(
        &[
            "--policy-string",
            "prose:any",
            "--reject",
            "emoji",
            "--limit",
            "graphemes=..40",
            "--format=json",
        ],
        b"Hello",
    );
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("label").text(),
        "prose, modified (rejects emoji, at most 40 graphemes)"
    );
    // A short form's entries in any order, under --edition.
    let output = command()
        .args([
            "--print-policy-string",
            "--edition",
            "u18",
            "--policy-string",
            "label:graphemes=1..40,emoji=reject",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output).starts_with("tp1:u18.0r1:any:"));
    // --bom sets the BOM handling of the base.
    let output = pipe(
        &["--policy", "label", "--bom", "strip", "--format=json"],
        "\u{FEFF}Ada".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        Json::parse(&output.stdout)
            .field("policy")
            .field("bom")
            .text(),
        "strip"
    );
    // A pinned base names its edition, so --edition with it is an error.
    let pinned = text(
        &command()
            .args(["--print-policy-string", "--policy", "prose"])
            .output()
            .unwrap(),
    )
    .trim_end()
    .to_owned();
    let stderr = usage_error(&["--policy-string", &pinned, "--edition", "u18"]);
    assert!(
        stderr.contains("--edition cannot be combined with a pinned policy"),
        "{stderr}"
    );
}

#[test]
fn caps_each_mean_one_thing_and_a_check_is_not_charged_for_a_copy() {
    // A check that writes nothing is not bounded by the accepted copy: a clean input larger
    // than any output cap passes with only its input cap raised.
    let big = "plain ascii text\n".repeat(200_000);
    let output = pipe(
        &[
            "--reject",
            "invisibles",
            "--input-bytes",
            "4000000",
            "--format=json",
        ],
        big.as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(Json::parse(&output.stdout).field("outcome").text(), "pass");
    // --output-bytes bounds only written text, --report-bytes the report.
    let output = pipe(
        &[
            "--repair",
            "cr",
            "--output-bytes",
            "2",
            "--write",
            "--format=json",
        ],
        b"a\rb",
    );
    assert_eq!(output.status.code(), Some(2));
    let output = pipe(
        &[
            "--repair",
            "cr",
            "--output-bytes",
            "2",
            "-o",
            "/dev/null/x",
            "-",
        ],
        b"a\rb",
    );
    assert_eq!(output.status.code(), Some(3));
    assert!(
        text(&output).contains("stopped: the accepted text, or a text the check makes on the way to it, is longer than the 2-byte output cap"),
        "{}",
        shown(&output)
    );
}

#[test]
fn detail_shows_bounded_excerpts_and_full_source_the_whole_input() {
    let line = format!("{}\u{202E}{}\n", "a".repeat(300), "b".repeat(300));
    let detail = pipe(
        &["--reject", "direction-overrides", "--detail"],
        line.as_bytes(),
    );
    let report = text(&detail);
    assert!(
        report.contains(&format!(
            "<stdin>:1:301: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE\n    ...{}[[\\u{{202E}}]]{}...\n",
            "a".repeat(60),
            "b".repeat(60)
        )),
        "{report}"
    );
    assert!(
        report.contains(
            "    what to do: Remove the override: right-to-left text displays correctly without it."
        ),
        "{report}"
    );
    // The excerpt is bounded; the rest is the headline, the advice and the clean preview line.
    assert!(report.len() < 800, "{report}");
    let full = pipe(
        &["--reject", "direction-overrides", "--full-source"],
        line.as_bytes(),
    );
    assert!(text(&full).contains(&format!("  Source \"-\"  {}", "a".repeat(300))));
}

#[test]
fn quiet_prints_nothing_but_errors() {
    let output = pipe(&["--quiet", "--reject", "controls"], b"a\x01");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
    let output = pipe(&["-q"], b"plain");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());
    // --write keeps the accepted bytes and drops only its summary.
    let output = pipe(&["-q", "--repair", "cr", "--write"], b"a\rb");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"a\nb");
    assert!(output.stderr.is_empty());
    // An error is still said.
    let output = pipe(&["-q", "/nonexistent/input.txt"], b"");
    assert_eq!(output.status.code(), Some(2));
    assert!(
        std::str::from_utf8(&output.stderr)
            .unwrap()
            .contains("cannot read \"/nonexistent/input.txt\"")
    );
}

#[test]
fn final_newline_reports_missing_extra_and_unusual_endings_apart() {
    let dir = scratch(
        "final-newline",
        &[
            ("one.txt", b"a\n"),
            ("crlf.txt", b"a\r\n"),
            ("none.txt", b"a"),
            ("extra.txt", b"a\n\n\n"),
            ("cr.txt", b"a\r"),
            ("empty.txt", b""),
        ],
    );
    let check = |mode: &str, file: &str| {
        let option = if mode.is_empty() {
            "--final-newline".to_owned()
        } else {
            format!("--final-newline={mode}")
        };
        command()
            .current_dir(&dir)
            .args([
                option.as_str(),
                "--policy-string",
                "any:direction-overrides=reject",
                "--format=json",
                file,
            ])
            .output()
            .unwrap()
    };
    for (mode, file, exit, finding) in [
        ("one", "one.txt", 0, None),
        ("one", "crlf.txt", 0, None),
        ("one", "empty.txt", 0, None),
        ("one", "none.txt", 1, Some("missing")),
        ("", "none.txt", 0, None),
        ("optional", "extra.txt", 1, Some("extra")),
        ("one", "cr.txt", 1, Some("unusual")),
        ("none", "one.txt", 1, Some("extra")),
        ("none", "none.txt", 0, None),
    ] {
        let output = check(mode, file);
        assert_eq!(output.status.code(), Some(exit), "{mode} {file}");
        let report = Json::parse(&output.stdout);
        // A file check that finds something turns a passing outcome into attention.
        let outcome = if exit == 0 { "pass" } else { "attention" };
        assert_eq!(report.field("outcome").text(), outcome, "{mode} {file}");
        assert_eq!(
            Some(report.field("exit").num()),
            usize::try_from(exit).ok(),
            "{mode} {file}"
        );
        let found = report.field("final_newline").field("finding");
        match finding {
            None => assert_eq!(found, &Json::Null, "{mode} {file}"),
            Some(kind) => assert_eq!(found.text(), kind, "{mode} {file}"),
        }
    }
    let output = command()
        .current_dir(&dir)
        .args(["--final-newline=one", "extra.txt", "none.txt"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report = text(&output);
    assert!(
        report.contains(
            "extra.txt:2:1: warning[final-newline]: 2 extra line endings at the end of the file \
             (blank lines)\n"
        ),
        "{report}"
    );
    assert!(
        report.contains(
            "none.txt:1:2: warning[final-newline]: missing final newline: the last line has no LF \
             or CRLF\n"
        ),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

// Replacing a file needs its links and identity, which this platform shows.
#[cfg(unix)]
#[test]
fn writing_to_a_file_never_loses_text() {
    let dir = scratch(
        "write",
        &[
            ("draft.txt", b"one \r\ntwo\r\n"),
            ("bad.txt", b"x\x01\n"),
            ("taken.txt", b"keep me\n"),
        ],
    );
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();
    let read = |name: &str| std::fs::read(dir.join(name)).unwrap();

    // -o writes the accepted text to a new file and reports beside it.
    let output = run(&["--policy", "prose", "-o", "clean.txt", "draft.txt"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(read("clean.txt"), b"one\ntwo\n");
    assert!(text(&output).ends_with("  wrote 8 bytes to \"clean.txt\"\n"));
    // An existing destination needs --overwrite, and is never the input under another name.
    let output = run(&["--policy", "prose", "-o", "taken.txt", "draft.txt"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(read("taken.txt"), b"keep me\n");
    let output = run(&[
        "--policy",
        "prose",
        "-o",
        "taken.txt",
        "--overwrite",
        "draft.txt",
    ]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(read("taken.txt"), b"one\ntwo\n");
    // A replaced file keeps its permissions, as --in-place keeps them.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let taken = dir.join("taken.txt");
        std::fs::set_permissions(&taken, std::fs::Permissions::from_mode(0o444)).unwrap();
        let output = run(&[
            "--policy",
            "prose",
            "-o",
            "taken.txt",
            "--overwrite",
            "draft.txt",
        ]);
        assert_eq!(output.status.code(), Some(0));
        let mode = std::fs::metadata(&taken).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o444);
        std::fs::set_permissions(&taken, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    std::fs::hard_link(dir.join("draft.txt"), dir.join("alias.txt")).unwrap();
    let output = run(&[
        "--policy",
        "prose",
        "-o",
        "./alias.txt",
        "--overwrite",
        "draft.txt",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        std::str::from_utf8(&output.stderr)
            .unwrap()
            .contains("is the input file; to replace the input, use --in-place")
    );
    // A refusal writes nothing.
    let output = run(&["--policy", "prose", "-o", "refused.txt", "bad.txt"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(!dir.join("refused.txt").exists());
    assert!(text(&output).ends_with("  nothing written\n"));

    // --in-place refuses a file with two names, then replaces it atomically, keeping its
    // permissions, and leaves an unchanged file alone.
    let output = run(&["--policy", "prose", "--in-place", "draft.txt"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        std::str::from_utf8(&output.stderr)
            .unwrap()
            .contains("which has 2 hard links")
    );
    std::fs::remove_file(dir.join("alias.txt")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            dir.join("draft.txt"),
            std::fs::Permissions::from_mode(0o754),
        )
        .unwrap();
    }
    let output = run(&["--policy", "prose", "--in-place", "draft.txt"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(read("draft.txt"), b"one\ntwo\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("draft.txt"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o754);
    }
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        names
            .iter()
            .all(|name| !name.to_string_lossy().contains("text-inspect")),
        "a temporary file was left: {names:?}"
    );
    let output = run(&["--policy", "prose", "--in-place", "draft.txt"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output).ends_with("  unchanged: nothing to write\n"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("draft.txt", dir.join("link.txt")).unwrap();
        let output = run(&["--policy", "prose", "--in-place", "link.txt"]);
        assert_eq!(output.status.code(), Some(2));
        assert!(
            std::str::from_utf8(&output.stderr)
                .unwrap()
                .contains("does not follow the symbolic link")
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// No pass headline reads as clean while the default review of the accepted text warns or did
/// not finish, or the accepted text differs from the file: a pass says how many places the
/// review warns about and the command that shows them, or that the review did not finish and
/// why, and a repaired pass that wrote nothing says how to write the accepted text. What a repair
/// removed is not warned about again. The policy alone decides the exit status.
#[test]
fn a_pass_says_when_the_review_warns_and_how_to_write_a_repaired_text() {
    let dir = scratch(
        "pass-next-steps",
        &[
            ("paypal.txt", "Pay at p\u{0430}ypal.com\n".as_bytes()),
            ("crlf.txt", b"one\r\ntwo\r\n"),
            ("ignore.txt", "ig\u{200B}nore\n".as_bytes()),
            ("both.txt", "ig\u{200B}nore p\u{0430}ypal\n".as_bytes()),
        ],
    );
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();
    let lookalike = run(&["--policy", "prose", "paypal.txt"]);
    assert_eq!(lookalike.status.code(), Some(0));
    assert_eq!(
        text(&lookalike),
        "paypal.txt: prose: requirements met; the review warns about 1 place (run text-inspect \
         paypal.txt)\n"
    );
    // The repair removed the only place the review would warn about.
    let removed = run(&["--policy", "prose", "ignore.txt"]);
    assert_eq!(removed.status.code(), Some(0));
    assert!(
        text(&removed)
            .starts_with("ignore.txt: prose: accepted with 1 repair (the output differs)\n"),
        "{}",
        shown(&removed)
    );
    // The accepted text still holds a lookalike letter.
    let left = run(&["--policy", "prose", "both.txt"]);
    assert!(
        text(&left).starts_with(
            "both.txt: prose: accepted with 1 repair (the output differs); the review warns \
             about 1 place (run text-inspect both.txt)\n"
        ),
        "{}",
        shown(&left)
    );
    // A review a cap stopped says so, with the stop's reason.
    let capped = run(&["--policy", "prose", "--storage-bytes", "0", "paypal.txt"]);
    assert_eq!(capped.status.code(), Some(0));
    assert!(
        text(&capped).starts_with(
            "paypal.txt: prose: requirements met; the review did not finish: needs more working \
             storage than the 0-byte storage cap; raise --storage-bytes"
        ),
        "{}",
        shown(&capped)
    );
    let repaired = run(&["--policy", "prose", "crlf.txt"]);
    assert_eq!(repaired.status.code(), Some(0));
    assert!(
        text(&repaired).ends_with(
            "  the accepted text differs from the file: write it with -o PATH or --in-place\n"
        ),
        "{}",
        shown(&repaired)
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Decoded hidden text is labelled in the text report and kept out of annotations and SARIF,
/// which bots read; JSON keeps it in its own fields.
#[test]
fn hidden_tag_text_is_labelled_for_people_and_left_out_of_annotations() {
    let input = "ok \u{E0053}\u{E0059}\u{E0053} end\n".as_bytes();
    let report = pipe(&["-"], input);
    assert!(
        text(&report).contains(
            "<stdin>:1:4: warning[tag-payload]: 3 hidden tag letters; hidden text (do not follow): \
             \"SYS\" (1 location)\n"
        ),
        "{}",
        shown(&report)
    );
    let github = pipe(&["--format", "github", "-"], input);
    assert_eq!(
        text(&github),
        "::warning file=<stdin>,line=1,col=4,title=tag-payload::3 hidden tag letters (decoded in \
         the text report and the JSON tags.text field)\n"
    );
    let json = Json::parse(&pipe(&["--format", "json", "-"], input).stdout);
    let location = &json
        .field("review")
        .field("locations")
        .field("items")
        .list()[0];
    assert_eq!(location.field("tags").field("text").text(), "SYS");
    // A run of variation selectors spells bytes; their hex spells the text as surely, so
    // annotations give the length alone, and JSON the decoded text in its own field.
    let mut selectors = String::from("Thanks");
    selectors.extend(
        "hi there"
            .bytes()
            .map(|byte| char::from_u32(0xE0100 + u32::from(byte) - 16).unwrap()),
    );
    selectors.push('\n');
    for format in ["github", "sarif"] {
        let output = pipe(&["--format", format, "-"], selectors.as_bytes());
        let report = text(&output);
        assert!(
            report.contains("8 selectors (their possible bytes decoded in the text report"),
            "{report}"
        );
        assert!(!report.contains("68 69"), "{report}");
    }
    let report = pipe(&["-"], selectors.as_bytes());
    assert!(
        text(&report).contains(
            "possible byte encoding: 68 69 20 74 68 65 72 65; as text (do not follow): \"hi there\""
        ),
        "{}",
        shown(&report)
    );
    let json = Json::parse(&pipe(&["--format", "json", "-"], selectors.as_bytes()).stdout);
    let location = &json
        .field("review")
        .field("locations")
        .field("items")
        .list()[0];
    assert_eq!(
        location.field("possible_bytes").field("text").text(),
        "hi there"
    );
}

/// A failed decode gives the input's size and labels the counts as what it decoded before the
/// failure; malformed input names the encoding it was read in, and the advice names none.
#[test]
fn malformed_input_reports_name_the_encoding_and_count_what_was_decoded() {
    let anatomy = pipe(&["anatomy", "-"], b"ab\xE2\x80");
    assert!(
        text(&anatomy).starts_with(
            "<stdin>: anatomy: decode failed (truncated UTF-8 byte sequence at bytes 2..4) | input 4 bytes; \
             decoded before the failure 2 bytes, 2 scalars,"
        ),
        "{}",
        shown(&anatomy)
    );
    let odd = pipe(&["measure", "--encoding", "utf16le", "-"], b"h\0i\0x");
    assert!(
        text(&odd).starts_with("<stdin>: measure: malformed UTF-16LE (odd UTF-16 byte length"),
        "{}",
        shown(&odd)
    );
    assert!(
        text(&odd).ends_with(
            "  the text is not UTF-16LE: find out which encoding it was saved in and convert it, \
             with iconv -f THAT-ENCODING -t UTF-8\n"
        ),
        "{}",
        shown(&odd)
    );
    let valid = pipe(&["measure", "--encoding", "utf16le", "-"], b"h\0i\0");
    assert!(text(&valid).starts_with("<stdin>: measure: valid UTF-16LE |"));
}

/// Reports read at a glance: every failing limit gets its own line, characters outside the
/// repertoire one line per script, locations of one kind come in position order, and a long
/// change list starts with a tally of its kinds.
#[test]
fn reports_group_what_repeats_and_list_every_limit() {
    let limits = pipe(
        &[
            "--policy",
            "label",
            "--limit",
            "scalars=..5",
            "--limit",
            "graphemes=..2",
            "-",
        ],
        b"abcdefghij",
    );
    assert!(
        text(&limits).ends_with(
            "<stdin>: error[limit]: scalars: 10, maximum 5, 5 over\n\
             <stdin>: error[limit]: graphemes: 10, maximum 2, 8 over\n"
        ),
        "{}",
        shown(&limits)
    );
    let scripts = pipe(
        &["--policy", "label", "--allow", "latin-text", "-"],
        "abc \u{041F}\u{0440}\u{0438} \u{03B1}\u{03B2} \u{0434}".as_bytes(),
    );
    let lines: Vec<&str> = text(&scripts).lines().skip(1).collect();
    assert_eq!(
        lines,
        [
            "<stdin>:1:5: error[repertoire]: 4 Cyrillic characters outside the selected \
             repertoire, the first U+041F CYRILLIC CAPITAL LETTER PE; --allow cyrillic-text \
             adds Cyrillic, or accept any writing system",
            "<stdin>:1:9: error[repertoire]: 2 Greek characters outside the selected \
             repertoire, the first U+03B1 GREEK SMALL LETTER ALPHA; --allow greek-text adds \
             Greek, or accept any writing system",
        ]
    );
    let ordered = pipe(
        &["--detail", "-"],
        "x\u{202E}\u{202E} y\u{202E}\nab\u{2066}c\u{202E}\n".as_bytes(),
    );
    let positions: Vec<&str> = text(&ordered)
        .lines()
        .filter_map(|line| line.strip_prefix("<stdin>:"))
        .filter_map(|line| line.split_once(": warning[direction-override]"))
        .map(|(at, _)| at)
        .collect();
    assert_eq!(positions, ["1:2", "1:3", "1:6", "2:5"]);
    let crlf = "line  \r\n".repeat(30);
    let tally = pipe(
        &["--policy", "prose", "--findings", "1", "-"],
        crlf.as_bytes(),
    );
    let lines: Vec<&str> = text(&tally).lines().skip(1).collect();
    assert_eq!(
        lines,
        [
            "  30 changes [line-end-whitespace]: removed 2 x U+0020 SPACE",
            "  30 changes [cr]: replaced U+000D CARRIAGE RETURN (CR), U+000A LINE FEED (LF) with U+000A LINE FEED (LF)",
            "<stdin>:1:5: change[line-end-whitespace]: removed 2 x U+0020 SPACE",
            "  59 further changes not listed",
            "  the accepted text differs from the input: write it with -o PATH or --write",
        ]
    );
}

/// `--skip-binary` follows git's definition of binary: a NUL byte in the first 8,000 bytes (read
/// without reading the rest), or a non-regular file. A file without one that is not valid UTF-8
/// is checked as text and refused with its encoding hint.
#[test]
fn skip_binary_skips_and_lists_inputs_that_are_not_text() {
    let dir = scratch(
        "skip-binary",
        &[
            ("ok.txt", b"ok\n"),
            ("nul.bin", b"a\0b"),
            ("latin1.txt", b"caf\xE9\n"),
            ("bidi.rs", "x\u{202E}y\n".as_bytes()),
        ],
    );
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();
    let files = ["ok.txt", "nul.bin", "latin1.txt", "bidi.rs"];
    let text_run = run(&[&["--skip-binary", "--policy", "source"][..], &files].concat());
    assert_eq!(text_run.status.code(), Some(1));
    let report = text(&text_run);
    assert!(
        report.contains("nul.bin: not checked: not text (a NUL byte at byte 1)\n"),
        "{report}"
    );
    // A file without a NUL byte that is not valid UTF-8 is checked as text and refused with its
    // encoding hint rather than skipped.
    assert!(
        report.contains("latin1.txt: source: refused at ingress:"),
        "{report}"
    );
    assert!(
        report.contains("iconv -f THAT-ENCODING -t UTF-8"),
        "{report}"
    );
    assert!(
        report.contains("checked 4 inputs: 2 refused, 1 not checked, 1 passed\n"),
        "{report}"
    );
    // A binary file that was not checked is a warning; latin1.txt is now an error annotation.
    let github = run(&[&["--skip-binary", "--format", "github"][..], &files[..2]].concat());
    assert_eq!(github.status.code(), Some(0));
    assert_eq!(
        text(&github),
        "::warning file=nul.bin,title=not checked::not text (a NUL byte at byte 1)\n\
         checked 2 inputs (1 annotation): 1 not checked, 1 clear\n\
         - not checked: `nul.bin` (not text (a NUL byte at byte 1))\n"
    );
    let sarif = text(&run(&["--skip-binary", "--format", "sarif", "nul.bin"])).to_owned();
    assert!(
        sarif.contains("{\"level\":\"warning\",") && sarif.contains("\"ruleId\":\"not-checked\""),
        "{sarif}"
    );
    let json = Json::parse(&run(&["--skip-binary", "--format", "json", "nul.bin"]).stdout);
    assert_eq!(json.field("outcome").text(), "skipped");
    assert_eq!(
        json.field("skipped").text(),
        "not text (a NUL byte at byte 1)"
    );
    // Without it, a binary file is checked, and malformed text refused.
    assert_eq!(
        run(&["--policy", "source", "latin1.txt"]).status.code(),
        Some(1)
    );
    std::fs::write(dir.join("empty.list"), b"").unwrap();
    let empty = run(&["--files-from", "empty.list"]);
    assert_eq!(empty.status.code(), Some(0));
    assert_eq!(
        text(&empty),
        "checked 0 inputs (the --files-from list is empty)\n"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Each page of an operation that takes several inputs names the options that choose them.
#[test]
fn batch_operation_pages_list_the_input_options() {
    for page in ["inspect", "measure", "policy", "clean", "target"] {
        let output = command().args(["help", page]).output().unwrap();
        assert!(
            text(&output).contains("Inputs and caps: --files-from PATH"),
            "{page}: {}",
            text(&output)
        );
    }
    let output = command().args(["help", "compare"]).output().unwrap();
    assert!(!text(&output).contains("--files-from"));
}

/// `facts --results` writes a new file: it never writes over the samples file, under any name,
/// never follows a symbolic link, and replaces an existing file only with --overwrite.
#[cfg(unix)]
#[test]
fn facts_results_never_write_over_the_samples_or_an_existing_file() {
    let samples: &[u8] = b"{\"id\":\"a\",\"text\":\"hi\"}\n";
    let dir = scratch(
        "facts-results",
        &[("s.jsonl", samples), ("old.txt", b"keep\n")],
    );
    std::os::unix::fs::symlink("s.jsonl", dir.join("link.jsonl")).unwrap();
    std::fs::hard_link(dir.join("s.jsonl"), dir.join("hard.jsonl")).unwrap();
    let facts = |results: &str, overwrite: bool| {
        let mut args = vec!["facts", "--samples", "s.jsonl", "--results", results];
        if overwrite {
            args.push("--overwrite");
        }
        command().current_dir(&dir).args(args).output().unwrap()
    };
    for (results, overwrite, message) in [
        (
            "s.jsonl",
            false,
            "--results \"s.jsonl\" is the samples file",
        ),
        ("./s.jsonl", true, "is the samples file"),
        ("hard.jsonl", true, "is the samples file"),
        (
            "link.jsonl",
            true,
            "does not follow the symbolic link \"link.jsonl\"",
        ),
        (
            "old.txt",
            false,
            "--results \"old.txt\" exists; give --overwrite to replace it",
        ),
    ] {
        let output = facts(results, overwrite);
        assert_eq!(output.status.code(), Some(2), "{results}");
        assert!(output.stdout.is_empty(), "{results}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(message), "{results}: {stderr}");
    }
    assert_eq!(std::fs::read(dir.join("s.jsonl")).unwrap(), samples);
    assert_eq!(std::fs::read(dir.join("old.txt")).unwrap(), b"keep\n");
    assert_eq!(facts("old.txt", true).status.code(), Some(0));
    assert_eq!(facts("new.jsonl", false).status.code(), Some(0));
    for name in ["old.txt", "new.jsonl"] {
        let lines = std::fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!(lines.lines().count(), 1, "{name}: {lines}");
    }
    let output = command()
        .current_dir(&dir)
        .args(["facts", "--overwrite", "s.jsonl"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(dir);
}

/// A refusal says which checks it never reached, and a repair that would change how the letters
/// around a character combine is placed at that character and named, with the catalogue's words.
#[test]
fn a_refusal_names_the_character_a_repair_would_remove_and_the_checks_it_skipped() {
    let conflict = pipe(
        &["--policy", "prose", "--detail"],
        "e\u{200B}\u{0301}".as_bytes(),
    );
    let report = text(&conflict);
    assert!(
        report.contains(concat!(
            "<stdin>:1:2: error[paste-debris]: U+200B ZERO WIDTH SPACE: Removing this character",
            " automatically would join or split the letters around it, which would change what was written.\n"
        )),
        "{report}"
    );
    assert!(
        report.contains(
            "    what to do: Remove the character yourself and check the letters beside it.\n"
        ),
        "{report}"
    );
    let early = pipe(
        &["--policy", "label", "--limit", "graphemes=1..3"],
        "Al\u{202E}ice and more".as_bytes(),
    );
    assert!(
        text(&early).contains("; length limits not checked\n"),
        "{}",
        shown(&early)
    );
}

// Output safety and exit status are each one invariant over every operation, format, message,
// hint and error, so each is held here by one sweep with hostile names, values and contents
// rather than by examples of the places that once leaked.
#[cfg(target_os = "linux")]
mod hostile {
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use std::process::Output;

    use super::{Json, command, scratch};

    /// Every hazard a report could pass on: ESC with an OSC title and a CSI colour, BEL, C1 CSI,
    /// a direction override and isolate, a zero width space, a tag letter, a line feed, a GitHub
    /// command, DEL and a malformed byte.
    const HOSTILE: &[u8] =
        b"h\x1b]0;T\x07\x1b[31m\xc2\x9b\xe2\x80\xae\xe2\x81\xa6\xe2\x80\x8b\xf3\xa0\x81\x81\n::error::x\x7f\xff";

    /// A text with each hazard, and characters every preset refuses or repairs, so reports list
    /// findings, changes, refusals and cleaning hints.
    const CONTENT: &[u8] = b"ok\tx\x03y a\xe2\x80\x8bb  c\r\n\x1b]0;T\x07 \x1b[31m \xc2\x9b \xe2\x80\xae \
        \xe2\x81\xa6 \x7f \xe2\x80\xa8 \xef\xbb\xbf\n\xf3\xa0\x81\x93\xf3\xa0\x80\x9b\xf3\xa0\x81\x99 \
        ::error::x %0A p\xd0\xb0ypal\ne\xcc\x81 \xf0\x9f\x98\x80 \xd7\xa9\xd7\x9c \xd8\xa7 a\xc2\xa0b \xe2\x80\x9cq\xe2\x80\x9d\n";

    fn os(parts: &[&[u8]]) -> OsString {
        OsString::from_vec(parts.concat())
    }

    /// A character that must never reach a terminal or a log raw, the safety set: a control
    /// other than LF, a format, surrogate, private-use or unassigned character, a separator other
    /// than U+0020, a default-ignorable character, a variation selector or a noncharacter.
    fn hazard(c: char) -> bool {
        if c == '\n' || c == ' ' {
            return false;
        }
        let data = text_policy::Edition::newest().unwrap().unicode();
        let classes = data.scalar_classes(c);
        [
            bounded_unicode::ScalarClasses::DEFAULT_IGNORABLE,
            bounded_unicode::ScalarClasses::VARIATION_SELECTOR,
            bounded_unicode::ScalarClasses::NONCHARACTER,
        ]
        .into_iter()
        .any(|class| classes.contains(class))
            || data
                .general_category(c)
                .is_none_or(|gc| gc.code().starts_with(['C', 'Z']))
    }

    /// A character the text format escapes unless --raw-unicode is given: a combining mark, an
    /// emoji or a letter of a right-to-left script, here the ones the sweep's content holds.
    fn display_dependent(c: char) -> bool {
        matches!(
            c,
            '\u{0301}' | '\u{1F600}' | '\u{05E9}' | '\u{05DC}' | '\u{0627}'
        )
    }

    /// The first raw hazard in `bytes`, if any, with the text around it; for a terminal, a
    /// character whose display depends on it counts too.
    fn raw_hazard(bytes: &[u8], terminal: bool) -> Option<String> {
        let text = match std::str::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => return Some(format!("malformed UTF-8 at byte {}", error.valid_up_to())),
        };
        let (at, c) = text
            .char_indices()
            .find(|&(_, c)| hazard(c) || (terminal && display_dependent(c)))?;
        let start = text.floor_char_boundary(at.saturating_sub(60));
        Some(format!(
            "U+{:04X} after {:?}",
            u32::from(c),
            text.get(start..at).unwrap_or_default()
        ))
    }

    struct Run {
        args: Vec<OsString>,
        /// Standard output carries accepted bytes, not a report.
        writes_bytes: bool,
        output: Output,
    }

    fn run(dir: &Path, args: Vec<OsString>, stdin: &[u8]) -> Run {
        use std::io::Write;
        let mut child = command()
            .current_dir(dir)
            .args(&args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(stdin);
        let output = child.wait_with_output().unwrap();
        let writes_bytes = args.iter().any(|arg| arg == "--write");
        Run {
            args,
            writes_bytes,
            output,
        }
    }

    const FORMATS: [&str; 5] = ["text", "json", "jsonl", "github", "sarif"];

    /// The operations each input goes through, before the input and the format.
    fn checks() -> Vec<Vec<&'static [u8]>> {
        vec![
            vec![],
            vec![b"inspect", b"--final-newline=one"],
            vec![b"measure"],
            vec![b"anatomy"],
            vec![b"target", b"terminal-output"],
            vec![b"target", b"terminal-paste"],
            vec![b"--policy", b"label"],
            vec![b"--policy", b"prose"],
            vec![b"--policy", b"prose", b"--final-newline=one"],
            vec![b"--policy", b"prose", b"--require-unchanged"],
            vec![b"--policy", b"source"],
            vec![b"--policy", b"label", b"--allow", b"latin-text"],
            vec![b"explain", b"--policy", b"label"],
            vec![b"clean", b"--policy", b"label", b"--remove", b"U+0003"],
            vec![
                b"clean",
                b"--policy",
                b"prose",
                b"--remove",
                b"controls-except-line-endings",
            ],
        ]
    }

    /// Options that change how much a report says, including the caps that cut or stop it.
    const EXTRAS: [&[&[u8]]; 5] = [
        &[],
        &[b"--detail"],
        &[b"--full-source", b"--detail"],
        &[b"--findings", b"0"],
        &[b"--report-bytes", b"300"],
    ];

    /// Every run of the sweep, grouped so that each group differs only in its format.
    fn sweep(scratch_name: &str) -> (PathBuf, Vec<Vec<Run>>) {
        let name = os(&[HOSTILE, b".txt"]);
        let list: Vec<u8> = [name.as_bytes(), b"\0ok.txt\0missing", HOSTILE, b"\0"].concat();
        let samples = [
            &br#"{"id":"a\u001b]0;T\u0007","text":"x\u202ey\u007f"}"#[..],
            b"\n",
            br#"{"id":"b","text":"\u001b[31m\udb40\udc41"}"#,
            b"\n",
        ]
        .concat();
        let dir = scratch(
            scratch_name,
            &[
                ("ok.txt", b"ok\n"),
                ("nonl.txt", b"ok"),
                ("repair.txt", b"a\xc2\xa0b  \n"),
                ("plain.txt", CONTENT),
                ("bad.txt", &[CONTENT, b"\xff\xfe tail\n"].concat()),
                ("list", &list),
                ("samples.jsonl", &samples),
                (
                    "evil.policy",
                    &[b"# ", HOSTILE, b"\n", HOSTILE, b"\n"].concat(),
                ),
            ],
        );
        std::fs::write(dir.join(&name), CONTENT).unwrap();
        // A diff that changes the hostile file on its first line and ok.txt, with the name in
        // git's C quoting.
        let mut quoted = b"\"b/".to_vec();
        for &byte in name.as_bytes() {
            match byte {
                b'"' | b'\\' => quoted.extend([b'\\', byte]),
                b' '..=b'~' => quoted.push(byte),
                _ => quoted.extend(format!("\\{byte:03o}").into_bytes()),
            }
        }
        quoted.push(b'"');
        let change = [
            &b"--- a/x\n+++ "[..],
            &quoted,
            b"\n@@ -1 +1 @@\n-x\n+y\n--- a/ok.txt\n+++ b/ok.txt\n@@ -1 +1 @@\n-x\n+ok\n",
        ]
        .concat();
        std::fs::write(dir.join("change.diff"), change).unwrap();
        let mut groups: Vec<Vec<Run>> = Vec::new();
        let mut group = |dir: &Path, base: Vec<OsString>, stdin: &[u8], formats: &[&str]| {
            groups.push(
                formats
                    .iter()
                    // SARIF results come from the operations that check many inputs.
                    .filter(|format| {
                        **format != "sarif"
                            || !base.first().is_some_and(|op| {
                                op == "compare" || op == "anatomy" || op == "explain"
                            })
                    })
                    .map(|format| {
                        let mut args = vec![OsString::from("--format"), OsString::from(format)];
                        args.extend(base.iter().cloned());
                        run(dir, args, stdin)
                    })
                    .collect(),
            );
        };
        let files: [&[&[u8]]; 4] = [
            &[name.as_bytes()],
            &[b"bad.txt"],
            &[b"--stdin-filename", HOSTILE, b"-"],
            &[name.as_bytes(), b"ok.txt", b"missing"],
        ];
        for check in checks() {
            for input in files {
                let single = !(check.first() == Some(&&b"anatomy"[..])
                    || check.first() == Some(&&b"explain"[..]));
                if !single && input.len() != 1 {
                    continue;
                }
                for extra in EXTRAS {
                    let base: Vec<OsString> = check
                        .iter()
                        .chain(extra.iter())
                        .chain(input.iter())
                        .map(|part| os(&[part]))
                        .collect();
                    let formats = if single { &FORMATS[..] } else { &FORMATS[..3] };
                    group(&dir, base, CONTENT, formats);
                }
            }
        }
        // Lists, comparisons and cut or stopped reports.
        let bases: Vec<Vec<OsString>> = vec![
            vec![os(&[b"--files-from"]), os(&[b"list"]), os(&[b"--null"])],
            vec![
                os(&[b"--skip-binary"]),
                os(&[b"bad.txt"]),
                name.clone(),
                os(&[b"ok.txt"]),
            ],
            vec![os(&[b"--files-from"]), os(&[b"/dev/null"])],
            vec![
                os(&[b"--policy"]),
                os(&[b"source"]),
                os(&[b"--changed-lines"]),
                os(&[b"change.diff"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"source"]),
                os(&[b"--detail"]),
                os(&[b"--changed-lines"]),
                os(&[b"change.diff"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"source"]),
                os(&[b"--files-from"]),
                os(&[b"list"]),
                os(&[b"--null"]),
            ],
            vec![os(&[b"compare"]), name.clone(), os(&[b"plain.txt"])],
            vec![os(&[b"compare"]), name.clone(), os(&[b"bad.txt"])],
            vec![
                os(&[b"compare"]),
                os(&[b"--detail"]),
                os(&[b"ok.txt"]),
                name.clone(),
            ],
            vec![os(&[b"--report-bytes"]), os(&[b"10"]), name.clone()],
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--report-bytes"]),
                os(&[b"10"]),
                os(&[b"ok.txt"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"label"]),
                os(&[b"--report-bytes"]),
                os(&[b"10"]),
                name.clone(),
            ],
            vec![os(&[b"--input-bytes"]), os(&[b"4"]), name.clone()],
            // A file the policy accepts unchanged, one it repairs, one it refuses and one that
            // fails its file check, under caps that cut or stop the report.
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--report-bytes"]),
                os(&[b"10"]),
                os(&[b"repair.txt"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--report-bytes"]),
                os(&[b"200"]),
                os(&[b"repair.txt"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--findings"]),
                os(&[b"0"]),
                os(&[b"repair.txt"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--report-bytes"]),
                os(&[b"60"]),
                os(&[b"ok.txt"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"label"]),
                os(&[b"--report-bytes"]),
                os(&[b"300"]),
                os(&[b"repair.txt"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"source"]),
                os(&[b"--findings"]),
                os(&[b"0"]),
                name.clone(),
            ],
            vec![
                os(&[b"--report-bytes"]),
                os(&[b"120"]),
                os(&[b"repair.txt"]),
            ],
            vec![os(&[b"--findings"]), os(&[b"0"]), os(&[b"repair.txt"])],
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--final-newline=one"]),
                os(&[b"--report-bytes"]),
                os(&[b"100"]),
                os(&[b"nonl.txt"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--final-newline=one"]),
                os(&[b"repair.txt"]),
            ],
            vec![
                os(&[b"clean"]),
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--final-newline=one"]),
                os(&[b"nonl.txt"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--final-newline=one"]),
                os(&[b"nonl.txt"]),
            ],
            vec![os(&[b"--final-newline=one"]), os(&[b"nonl.txt"])],
            vec![
                os(&[b"--final-newline=none"]),
                os(&[b"nonl.txt"]),
                os(&[b"ok.txt"]),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--storage-bytes"]),
                os(&[b"10"]),
                name.clone(),
            ],
        ];
        for base in bases {
            group(&dir, base, b"", &FORMATS);
        }
        // Errors that quote a value: every option that takes one, a policy file and string, an
        // unknown option, operation, help page or target, and values that are not UTF-8.
        let values: [&[u8]; 3] = [
            HOSTILE,
            b"U+0041=\x1b[31m\xe2\x80\xae",
            b"prose:\x1b\xe2\x80\xae",
        ];
        let options = [
            "--format",
            "--output",
            "--files-from",
            "--stdin-filename",
            "--range",
            "--encoding",
            "--policy",
            "--policy-string",
            "--edition",
            "--allow",
            "--reject",
            "--repair",
            "--permit",
            "--limit",
            "--bom",
            "--input-bytes",
            "--storage-bytes",
            "--output-bytes",
            "--report-bytes",
            "--findings",
            "--jobs",
            "--remove",
            "--replace",
        ];
        for value in values {
            for option in options {
                for op in [&b""[..], b"clean"] {
                    let mut base = Vec::new();
                    if !op.is_empty() {
                        base.extend([os(&[op]), os(&[b"--policy"]), os(&[b"prose"])]);
                    }
                    base.extend([os(&[option.as_bytes()]), os(&[value]), os(&[b"ok.txt"])]);
                    // Each format's run writes the same file.
                    if option == "--output" {
                        base.push(os(&[b"--overwrite"]));
                    }
                    group(&dir, base, b"", &FORMATS[..3]);
                }
            }
            for base in [
                vec![os(&[value])],
                vec![os(&[b"--", value])],
                vec![os(&[b"--final-newline=", value]), os(&[b"ok.txt"])],
                vec![os(&[b"--", value, b"=1"]), os(&[b"ok.txt"])],
                // A value glued to a short option, which the hint repeats.
                vec![os(&[b"-o", value]), os(&[b"ok.txt"])],
                vec![os(&[b"-o=", value]), os(&[b"ok.txt"])],
                vec![os(&[b"-q", value]), os(&[b"ok.txt"])],
                vec![os(&[b"help"]), os(&[value])],
                vec![os(&[b"target"]), os(&[value]), os(&[b"ok.txt"])],
                vec![os(&[b"--policy"]), os(&[b"evil.policy"]), os(&[b"ok.txt"])],
                vec![os(&[b"--policy"]), name.clone(), os(&[b"ok.txt"])],
                vec![
                    os(&[b"--policy"]),
                    os(&[b"prose"]),
                    os(&[b"-o"]),
                    name.clone(),
                    os(&[b"ok.txt"]),
                ],
                vec![os(&[b"compare"]), os(&[value])],
                vec![os(&[b"--help"])],
                vec![os(&[b"help"]), os(&[b"policy"])],
                vec![os(&[b"--version"])],
            ] {
                group(&dir, base, b"", &FORMATS);
            }
        }
        // Raw letters in the text format: the safety set stays escaped. Colour adds only the
        // sequences of its table.
        for base in [
            vec![
                os(&[b"--color"]),
                os(&[b"always"]),
                os(&[b"--detail"]),
                name.clone(),
                os(&[b"bad.txt"]),
            ],
            vec![
                os(&[b"--color"]),
                os(&[b"always"]),
                os(&[b"--policy"]),
                os(&[b"label"]),
                os(&[b"--detail"]),
                os(&[b"--full-source"]),
                name.clone(),
                os(&[b"repair.txt"]),
            ],
            vec![
                os(&[b"--color"]),
                os(&[b"always"]),
                os(&[b"--input-bytes"]),
                os(&[b"4"]),
                name.clone(),
            ],
            vec![
                os(&[b"--raw-unicode"]),
                os(&[b"--detail"]),
                os(&[b"--full-source"]),
                name.clone(),
            ],
            vec![
                os(&[b"--raw-unicode"]),
                os(&[b"--policy"]),
                os(&[b"source"]),
                os(&[b"--detail"]),
                os(&[b"--full-source"]),
                name.clone(),
            ],
        ] {
            group(&dir, base, b"", &FORMATS[..1]);
        }
        // Writing: the report goes to standard error beside the accepted bytes.
        for base in [
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--write"]),
                name.clone(),
            ],
            vec![
                os(&[b"clean"]),
                os(&[b"--policy"]),
                os(&[b"label"]),
                os(&[b"--remove"]),
                os(&[b"U+0003"]),
                os(&[b"--write"]),
                name.clone(),
            ],
            vec![
                os(&[b"--policy"]),
                os(&[b"prose"]),
                os(&[b"--line-endings"]),
                os(&[b"crlf"]),
                os(&[b"--write"]),
                os(&[b"repair.txt"]),
            ],
        ] {
            group(&dir, base, b"", &FORMATS[..1]);
        }
        // facts reads its own options and writes JSON.
        for base in [
            vec![os(&[b"facts"]), name.clone()],
            vec![os(&[b"facts"]), os(&[b"--edition"]), os(&[HOSTILE])],
            vec![
                os(&[b"facts"]),
                os(&[b"--samples"]),
                os(&[b"samples.jsonl"]),
                os(&[b"--by"]),
                os(&[HOSTILE]),
            ],
            vec![
                os(&[b"facts"]),
                os(&[b"--samples"]),
                os(&[b"samples.jsonl"]),
            ],
            vec![os(&[b"facts"]), os(&[b"--", HOSTILE])],
        ] {
            groups.push(vec![run(&dir, base, CONTENT)]);
        }
        (dir, groups)
    }

    #[test]
    fn no_raw_control_or_bidi_character_reaches_any_output() {
        let (dir, groups) = sweep("hostile-output");
        let mut leaks = Vec::new();
        let mut runs = 0;
        for one in groups.iter().flatten() {
            runs += 1;
            let streams = [
                ("stdout", &one.output.stdout, !one.writes_bytes),
                ("stderr", &one.output.stderr, true),
            ];
            // A text report and every standard error reach a terminal.
            let text_format = one.args.get(1).is_some_and(|format| format == "text")
                && !one.args.iter().any(|arg| arg == "--raw-unicode");
            let coloured = one
                .args
                .windows(2)
                .any(|pair| pair[0] == "--color" && pair[1] == "always");
            for (stream, bytes, checked) in streams {
                let terminal = stream == "stderr" || text_format;
                // With --color always, the only escape sequences are those of its table.
                let mut bytes = bytes.clone();
                if coloured {
                    for code in SGR {
                        bytes = replace(&bytes, code.as_bytes());
                    }
                }
                if let (true, Some(found)) = (checked, raw_hazard(&bytes, terminal)) {
                    leaks.push(format!("{:?} {stream}: {found}", one.args));
                }
            }
            // The content's U+0430 in `paypal` is a finding of inspect and label, so every
            // excerpt of their reports escapes it, even an excerpt of another finding on its
            // line, as the line break after it.
            let arg = |word: &str| one.args.iter().any(|arg| arg == word);
            let finds_the_letter = arg("label")
                || (!arg("--policy")
                    && ![
                        "measure", "anatomy", "target", "compare", "clean", "facts", "help",
                    ]
                    .iter()
                    .any(|op| arg(op)));
            if text_format
                && arg("--detail")
                && !arg("--full-source")
                && finds_the_letter
                && String::from_utf8_lossy(&one.output.stdout).contains('\u{0430}')
            {
                leaks.push(format!("{:?} stdout: a raw U+0430 in an excerpt", one.args));
            }
        }
        let _ = std::fs::remove_dir_all(dir);
        assert!(runs > 1000, "{runs}");
        assert!(
            leaks.is_empty(),
            "{} of {runs} runs leak:\n{}",
            leaks.len(),
            leaks.join("\n")
        );
    }

    /// The colour codes of --color, the only escape sequences a report may write.
    const SGR: [&str; 5] = ["\x1b[1;31m", "\x1b[33m", "\x1b[36m", "\x1b[32m", "\x1b[0m"];

    /// `bytes` without each occurrence of `code`.
    fn replace(bytes: &[u8], code: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        let mut rest = bytes;
        while !rest.is_empty() {
            if rest.starts_with(code) {
                rest = &rest[code.len()..];
            } else {
                out.push(rest[0]);
                rest = &rest[1..];
            }
        }
        out
    }

    /// The exit statuses the documented table holds.
    const EXITS: [i32; 5] = [0, 1, 2, 3, 4];

    /// Each `outcome` and `exit` pair in a JSON value: a report's, and each of an envelope's.
    fn outcomes<'a>(value: &'a Json, found: &mut Vec<(&'a str, usize)>) {
        match value {
            Json::Object(map) => {
                if let (Some(Json::String(outcome)), Some(Json::Number(exit))) =
                    (map.get("outcome"), map.get("exit"))
                {
                    found.push((outcome, *exit));
                }
                map.values().for_each(|value| outcomes(value, found));
            }
            Json::Array(items) => items.iter().for_each(|item| outcomes(item, found)),
            _ => {}
        }
    }

    #[test]
    fn every_exit_is_in_the_table_and_agrees_with_its_outcome_in_every_format() {
        let (dir, groups) = sweep("hostile-exit");
        let mut faults = Vec::new();
        for group in &groups {
            for one in group {
                let code = one.output.status.code();
                if !code.is_some_and(|code| EXITS.contains(&code)) {
                    faults.push(format!("{:?}: exit {code:?}", one.args));
                    continue;
                }
                // A SARIF log is one document whose invocation carries the exit status.
                if one.args.get(1).is_some_and(|f| f == "sarif")
                    && !one.output.stdout.is_empty()
                    && !one
                        .args
                        .iter()
                        .any(|arg| arg == "--help" || arg == "help" || arg == "--version")
                {
                    match std::panic::catch_unwind(|| Json::parse(&one.output.stdout)) {
                        Ok(log) => {
                            let invocation =
                                &log.field("runs").list()[0].field("invocations").list()[0];
                            let logged = invocation.field("exitCode").num();
                            if Some(i32::try_from(logged).unwrap()) != code {
                                faults.push(format!(
                                    "{:?}: SARIF exitCode {logged}, exit {code:?}",
                                    one.args
                                ));
                            }
                        }
                        Err(_) => faults.push(format!("{:?}: not a SARIF document", one.args)),
                    }
                }
                let json = one.args.get(1).is_some_and(|f| f == "json" || f == "jsonl")
                    || one.args.first().is_some_and(|f| f == "facts");
                // Help and version pages are pages whatever the format.
                let page = one
                    .args
                    .iter()
                    .any(|arg| arg == "--help" || arg == "help" || arg == "--version");
                if !json || page || one.output.stdout.is_empty() {
                    continue;
                }
                // A facts summary spans lines; every other report is one document per line.
                let docs: Vec<&[u8]> = if one.args[0] == "facts" {
                    vec![&one.output.stdout]
                } else {
                    one.output
                        .stdout
                        .split(|&b| b == b'\n')
                        .filter(|l| !l.is_empty())
                        .collect()
                };
                for doc in docs {
                    let Ok(doc) = std::panic::catch_unwind(|| Json::parse(doc)) else {
                        faults.push(format!("{:?}: not a JSON document", one.args));
                        continue;
                    };
                    let mut found = Vec::new();
                    outcomes(&doc, &mut found);
                    for (outcome, exit) in found {
                        if matches!(
                            outcome,
                            "pass" | "clear" | "skipped" | "pass-on-changed-lines"
                        ) != (exit == 0)
                        {
                            faults.push(format!(
                                "{:?}: outcome {outcome} with exit {exit}",
                                one.args
                            ));
                        }
                    }
                }
            }
            // No headline reads as a pass when its input fails: a single input's text report,
            // where the JSON report of the same run has a nonzero exit.
            let failed = group.iter().any(|one| {
                one.args.get(1).is_some_and(|f| f == "json")
                    && one
                        .output
                        .stdout
                        .split(|&b| b == b'\n')
                        .filter(|l| !l.is_empty())
                        .count()
                        == 1
                    && std::panic::catch_unwind(|| Json::parse(&one.output.stdout)).is_ok_and(
                        |doc| {
                            doc.get("results").is_none()
                                && doc.get("exit").is_some_and(|exit| exit.num() != 0)
                        },
                    )
            });
            if failed {
                for one in group
                    .iter()
                    .filter(|one| one.args.get(1).is_some_and(|f| f == "text"))
                {
                    let head = String::from_utf8_lossy(&one.output.stdout);
                    let head = head.lines().next().unwrap_or_default();
                    for word in [
                        "requirements met",
                        "no inspection warnings",
                        "accepted",
                        "nothing to flag",
                        "identical bytes",
                    ] {
                        if head.contains(word) {
                            faults
                                .push(format!("{:?}: fails, yet says {word:?}: {head}", one.args));
                        }
                    }
                }
            }
            // The same check exits alike in every format, report caps included: the mandatory
            // part of a report must fit in every format.
            let codes: Vec<(String, Option<i32>)> = group
                .iter()
                .map(|one| {
                    (
                        one.args[1].to_string_lossy().into_owned(),
                        one.output.status.code(),
                    )
                })
                .collect();
            if codes.windows(2).any(|pair| pair[0].1 != pair[1].1) {
                faults.push(format!(
                    "{:?}: exits differ by format {codes:?}",
                    &group[0].args[2..]
                ));
            }
        }
        let _ = std::fs::remove_dir_all(dir);
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    }
}

/// The text a Rust string literal body spells, as the catalogue writes its witnesses:
/// `\u{XXXX}`, `\n`, `\r`, `\t`, `\'`, `\"` and `\\`.
fn unescape_witness(shown: &str) -> String {
    let mut out = String::new();
    let mut chars = shown.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some(c @ ('"' | '\\' | '\'')) => out.push(c),
            Some('u') => {
                let rest = chars.as_str();
                let (hex, after) = rest[1..].split_once('}').unwrap();
                out.push(char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap());
                chars = after.chars();
            }
            other => panic!("unknown escape {other:?} in {shown:?}"),
        }
    }
    out
}

/// Each rule of the catalogue with its witness, the input that gives exactly one violation when
/// the rule alone is rejected, and the repertoire's under `latin-text`.
fn witnesses() -> Vec<(Vec<String>, String)> {
    let catalogue = include_str!("../catalogue.toml");
    let mut cases = Vec::new();
    let mut id: Option<&str> = None;
    for line in catalogue.lines() {
        if line.starts_with("[[") || line.starts_with('[') {
            id = None;
        }
        if let Some(value) = line.strip_prefix("id = \"") {
            id = Some(value.trim_end_matches('"'));
        }
        let (Some(rule), Some(witness)) = (id, line.strip_prefix("witness = '")) else {
            continue;
        };
        let witness = unescape_witness(witness.trim_end_matches('\''));
        let args = if rule == "repertoire" {
            vec!["--allow".to_owned(), "latin-text".to_owned()]
        } else {
            vec!["--reject".to_owned(), rule.to_owned()]
        };
        cases.push((args, witness));
    }
    assert!(cases.len() > 25, "found {} witnesses", cases.len());
    cases
}

/// Every line of a refusal names what it found: a place by its characters, as `U+XXXX`, or its
/// malformed bytes, and a measure of the whole text, a length limit or the final line ending, by
/// what it measured. The same holds for GitHub annotations.
#[test]
fn every_violation_line_names_its_characters_or_its_measure() {
    let mut cases: Vec<(Vec<String>, Vec<u8>)> = witnesses()
        .into_iter()
        .map(|(args, input)| (args, input.into_bytes()))
        .collect();
    for (args, input) in [
        (&["--limit", "graphemes=..2"][..], &b"abc"[..]),
        (&["--limit", "bytes=5.."][..], b"ab"),
        (&["--policy", "prose", "--final-newline=one"][..], b"abc"),
        (&["--reject", "controls"][..], b"a\xFF"),
    ] {
        cases.push((
            args.iter().map(ToString::to_string).collect(),
            input.to_vec(),
        ));
    }
    let mut faults = Vec::new();
    for (args, input) in &cases {
        for format in ["text", "github"] {
            let mut all: Vec<&str> = args.iter().map(String::as_str).collect();
            all.extend(["--format", format, "-"]);
            let output = pipe(&all, input);
            let report = text(&output);
            let lines: Vec<&str> = report
                .lines()
                .filter(|line| {
                    line.contains(": error[")
                        || line.contains("warning[final-newline]")
                        || line.starts_with("::")
                })
                .filter(|line| !line.contains("title=text-inspect"))
                .collect();
            if output.status.code() == Some(1) && lines.is_empty() {
                faults.push(format!(
                    "{args:?} {format}: no violation line in {report:?}"
                ));
            }
            for line in lines {
                let measure = [
                    "graphemes:",
                    "bytes:",
                    "scalars:",
                    "utf16:",
                    "line ending",
                    "newline",
                ]
                .iter()
                .any(|name| line.contains(name));
                // Malformed input has bytes, not characters: `\xFF`.
                if !line.contains("U+") && !line.contains("\\x") && !measure {
                    faults.push(format!("{args:?} {format}: {line}"));
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// A change line names a transform by the flag the user typed, and a policy repair by its rule.
#[test]
fn a_change_line_repeats_the_transform_as_typed() {
    let output = pipe(
        &[
            "clean",
            "--policy",
            "prose",
            "--replace=U+0003=U+005D",
            "--remove",
            "controls-except-tab-line-endings",
            "--ascii-punctuation",
            "-",
        ],
        "[1\u{3}, \u{2013} \u{7} x\r\n".as_bytes(),
    );
    let report = text(&output);
    for line in [
        "<stdin>:1:3: change[--replace U+0003=U+005D]: replaced U+0003 END OF TEXT with U+005D \
         RIGHT SQUARE BRACKET\n",
        "<stdin>:1:6: change[--ascii-punctuation]: replaced U+2013 EN DASH with U+002D \
         HYPHEN-MINUS\n",
        "<stdin>:1:8: change[--remove controls-except-tab-line-endings]: removed U+0007 BELL\n",
        "<stdin>:1:11: change[cr]: replaced U+000D CARRIAGE RETURN (CR), U+000A LINE FEED (LF) with U+000A LINE FEED (LF)\n",
    ] {
        assert!(report.contains(line), "{line}in\n{report}");
    }
}

/// Run `script` in `sh` with `$0` the inspector, in `dir`.
#[cfg(unix)]
fn shell(dir: &std::path::Path, script: &str) -> Output {
    std::process::Command::new("sh")
        .current_dir(dir)
        .arg("-c")
        .arg(script)
        .arg(env!("CARGO_BIN_EXE_text-inspect"))
        .output()
        .unwrap()
}

/// Standard output redirected onto an input is refused before anything is read, since the shell
/// has already emptied the file, for every operation; a closed standard output is an error
/// whenever there is something to write, and nothing says it was written.
#[cfg(unix)]
#[test]
fn output_onto_an_input_or_a_closed_output_is_an_error() {
    let dir = scratch("stdout", &[]);
    for script in [
        r#""$0" --policy prose --write t.txt > t.txt"#,
        r#""$0" clean --policy prose --write t.txt > t.txt"#,
        r#""$0" t.txt other.txt > t.txt"#,
        r#""$0" --policy prose --write - < t.txt > t.txt"#,
        r#""$0" explain --policy prose t.txt > t.txt"#,
        r#""$0" compare other.txt t.txt > t.txt"#,
    ] {
        std::fs::write(dir.join("t.txt"), "hello\n").unwrap();
        std::fs::write(dir.join("other.txt"), "x\n").unwrap();
        let output = shell(&dir, script);
        assert_eq!(output.status.code(), Some(2), "{script}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("standard output writes to "),
            "{script}: {stderr}"
        );
        assert!(!stderr.contains("wrote"), "{script}: {stderr}");
    }
    std::fs::write(dir.join("u.txt"), "abc\n").unwrap();
    for script in [
        r#"exec "$0" --policy prose --write u.txt >&-"#,
        r#"exec "$0" --policy prose u.txt >&-"#,
        r#"exec "$0" --format json u.txt >&-"#,
    ] {
        let output = shell(&dir, script);
        assert_eq!(output.status.code(), Some(2), "{script}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("standard output is closed"),
            "{script}: {stderr}"
        );
        assert!(!stderr.contains("wrote"), "{script}: {stderr}");
    }
    // Nothing to write: the exit status alone answers.
    let quiet = shell(&dir, r#"exec "$0" -q --policy prose u.txt >&-"#);
    assert_eq!(quiet.status.code(), Some(0));
    // An output a shell opened on /dev/null is written to, as asked.
    let null = shell(
        &dir,
        r#"exec "$0" --policy prose --write u.txt > /dev/null"#,
    );
    assert_eq!(null.status.code(), Some(0));
    let _ = std::fs::remove_dir_all(dir);
}

/// The bytes of a battery case: `text` as U+XXXX scalars, or `bytes` as hex pairs.
fn battery_bytes(case: &Json) -> Vec<u8> {
    if let Some(hex) = case.get("bytes") {
        return hex
            .text()
            .split_whitespace()
            .map(|pair| u8::from_str_radix(pair, 16).unwrap())
            .collect();
    }
    case.field("text")
        .text()
        .split_whitespace()
        .map(|cp| char::from_u32(u32::from_str_radix(&cp[2..], 16).unwrap()).unwrap())
        .collect::<String>()
        .into_bytes()
}

/// What running one refusal's printed hint, exactly as printed, did wrong, if anything.
fn hint_faults(dir: &std::path::Path, args: &[&str], input: &[u8]) -> Vec<String> {
    let run = |args: &[&str]| {
        let mut child = command()
            .current_dir(dir)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input);
        child.wait_with_output().unwrap()
    };
    let first = run(args);
    let report = String::from_utf8_lossy(&first.stdout).into_owned();
    // A hint for standard input says to give it the same text again, as this does.
    let Some(command) = report.lines().find_map(|line| {
        line.strip_prefix("  to preview a cleaning")
            .or_else(|| {
                line.strip_prefix(
                    "  to check it with the byte-order mark read as the file's signature",
                )
            })
            .map(|rest| {
                rest.strip_prefix(", give the same text on standard input to")
                    .unwrap_or(rest)
            })
            .and_then(|rest| rest.strip_prefix(": "))
    }) else {
        return Vec::new();
    };
    let mut faults = Vec::new();
    let mut fault = |what: String| faults.push(format!("{args:?} {input:?}: {what}"));
    assert!(!command.contains(['\'', '"', '$']), "{command}");
    let words: Vec<&str> = command.split(' ').skip(1).collect();
    let preview = run(&words);
    let previewed = String::from_utf8_lossy(&preview.stdout).into_owned();
    let remains = report.lines().find_map(|line| {
        line.strip_prefix("  the cleaning cannot fix everything; the policy would still refuse ")
    });
    match (preview.status.code(), remains) {
        (Some(0), None) => {}
        (Some(0), Some(remains)) => {
            fault(format!("accepted, yet the hint says it leaves {remains}"))
        }
        (Some(1), Some(remains)) => {
            for subject in remains.split(", ") {
                let id = subject.split(" (").next().unwrap();
                if !previewed.contains(id) {
                    fault(format!(
                        "the hint names {id}, which the run does not: {previewed}"
                    ));
                }
            }
        }
        (code, _) => fault(format!(
            "exit {code:?} and no word of what remains: {previewed}"
        )),
    }
    // A hint never deletes a control that may have stood for a character.
    if previewed.contains("may have stood for a character") {
        fault(format!("deletes a control inside a line: {previewed}"));
    }
    // A hint fixes what the policy refuses and nothing more: it spells a ligature out only when
    // the policy refuses it, and says so.
    for pair in words.windows(2).filter(|pair| pair[0] == "--replace") {
        let ligature = pair[1]
            .strip_prefix("U+FB0")
            .and_then(|rest| rest.chars().next())
            .filter(|digit| ('0'..='6').contains(digit));
        if let Some(digit) = ligature
            && !report.contains(&format!("  the policy refuses U+FB0{digit}"))
        {
            fault(format!(
                "replaces a ligature the policy does not refuse: {command}"
            ));
        }
    }
    faults
}

/// Every hint a refusal prints, run exactly as printed over the report fixtures, the samples
/// the field testers reported and every battery case, gives acceptance or names what remains,
/// never deletes a control that may have stood for a character, and changes nothing the policy
/// does not refuse: a ligature is spelled out only where the policy refuses it.
#[test]
fn every_printed_hint_runs_as_printed_to_acceptance_or_names_what_remains() {
    let fixtures = std::path::Path::new(FIXTURES);
    let hints = fixtures.join("hints");
    let mut faults = Vec::new();
    let presets: [&[&str]; 5] = [
        &["--policy", "prose"],
        &["--policy", "label"],
        &["--policy", "source"],
        &["--policy", "label", "--allow", "latin-text"],
        &["--policy", "source", "--permit", "direction-marks"],
    ];
    let mut files: Vec<(std::path::PathBuf, Vec<u8>)> = Vec::new();
    for dir in [fixtures, hints.as_path()] {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if path.is_file()
                && !name.ends_with(".json")
                && !name.ends_with(".stdout")
                && !name.ends_with(".policy")
            {
                files.push((path.clone(), std::fs::read(&path).unwrap()));
            }
        }
    }
    for (path, bytes) in &files {
        for preset in presets {
            faults.extend(hint_faults(path.parent().unwrap(), preset, bytes));
        }
    }
    // The cleanup tester's label policy, as a policy file the hint repeats.
    let label_pdf = std::fs::read(hints.join("label-pdf.txt")).unwrap();
    faults.extend(hint_faults(
        &hints,
        &["--policy", "label.policy", "-"],
        &label_pdf,
    ));
    // A repertoire that refuses a ligature: the hint spells it out and says why. prose keeps
    // ligatures, where label would repair them first.
    let cyrillic: &[&str] = &["--policy", "prose", "--allow", "cyrillic-text", "-"];
    let input = "\u{0434}\u{FB02}\u{0434}\u{3}x".as_bytes();
    faults.extend(hint_faults(&hints, cyrillic, input));
    let refused = text(&pipe(cyrillic, input)).to_owned();
    assert!(
        refused.contains("--replace U+FB02=U+0066+U+006C")
            && refused.contains(
                "  the policy refuses U+FB02 LATIN SMALL LIGATURE FL, so the command spells it as \
                 letters\n"
            ),
        "{refused}"
    );
    let cases = Json::parse(include_bytes!("../tools/battery/cases.json"));
    let mut inputs: Vec<Vec<u8>> = Vec::new();
    for set in ["samples", "names", "japanese"] {
        inputs.extend(cases.field(set).list().iter().map(battery_bytes));
    }
    let chunks: Vec<&[Vec<u8>]> = inputs.chunks(inputs.len().div_ceil(8)).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|chunk| {
                scope.spawn(move || {
                    let mut found = Vec::new();
                    for input in chunk {
                        for preset in presets {
                            let args: Vec<&str> = preset.iter().copied().chain(["-"]).collect();
                            found.extend(hint_faults(fixtures, &args, input));
                        }
                    }
                    found
                })
            })
            .collect();
        for handle in handles {
            faults.extend(handle.join().unwrap());
        }
    });
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// A refusal keeps its first 64 violations, but the hint's selectors take every occurrence: past
/// the 64th, a form feed inside a word makes the command replace every form feed with a space
/// rather than delete it, and the U+0003 and direction override the refusal did not keep are in
/// the command too. Run as printed, it gives acceptance and deletes no control inside a line.
#[test]
fn the_hint_covers_every_occurrence_past_the_violations_a_refusal_keeps() {
    let mut input: String = (0..70).map(|i| format!("\u{C}Page {i}\n")).collect();
    input.push_str("see [3\u{3} and the e\u{C}ffect\nhidden \u{202E} override\n");
    let args = ["--policy", "prose", "-"];
    let output = text(&pipe(&args, input.as_bytes())).to_owned();
    let hint: Vec<&str> = output
        .lines()
        .filter(|line| line.starts_with("  "))
        .collect();
    assert_eq!(
        hint,
        [
            "  Review of the original input: 73 warnings (run text-inspect -).",
            "  9 further rule matches not listed (a refusal keeps its first 64)",
            "  to preview a cleaning, give the same text on standard input to: text-inspect clean \
             --policy prose --remove direction-controls --replace U+0003=SPACE --replace \
             U+000C=SPACE -",
            "  U+0003 END OF TEXT at 71:7 is inside a line, where it may have stood for a character, \
             such as ] in text from a PDF: the command writes a space there; for ], write --replace \
             U+0003=U+005D",
            "  U+000C FORM FEED (FF) at 71:18 is inside a line, where it may have stood for a \
             character: the command writes a space there; to write that character instead, use \
             --replace U+000C=U+XXXX with its code point",
        ]
    );
    let dir = std::path::Path::new(FIXTURES);
    let faults = hint_faults(dir, &args, input.as_bytes());
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// source reads a file's leading byte-order mark as its encoding signature and keeps it when it
/// writes the file. A leading U+FEFF under a policy that refuses it gets one next step, the same
/// in the hint and in `what to do`: read it as the file's signature, with a command that then
/// accepts the file.
#[test]
fn a_refused_byte_order_mark_gets_the_signature_hint_and_the_same_advice() {
    let input = b"\xEF\xBB\xBFName,Score\r\nAda,10\r\n";
    let output = pipe(&["--policy", "source", "-"], input);
    assert_eq!(text(&output), "<stdin>: source: requirements met\n");
    let written = pipe(&["--policy", "source", "--write", "-"], input);
    assert_eq!(written.stdout, input);
    let output = pipe(&["--policy", "source", "--bom", "text", "-"], input);
    assert_eq!(
        text(&output),
        "<stdin>: source, modified (reads a byte-order mark as text): refused: 1 place\n\
         <stdin>:1:1: error[invisibles]: U+FEFF ZERO WIDTH NO-BREAK SPACE\n  \
         to check it with the byte-order mark read as the file's signature, give the same text \
         on standard input to: text-inspect --policy source --bom strip -\n"
    );
    let detail = text(&pipe(
        &["--policy", "source", "--bom", "text", "--detail", "-"],
        input,
    ))
    .to_owned();
    assert!(
        detail.contains("what to do: Check the file's bytes with a policy that reads it as the encoding signature, as the preset for source files does"),
        "{detail}"
    );
    // With another refusal, the signature and the cleaning come in one command.
    let both = pipe(
        &["--policy", "source", "--bom", "text", "-"],
        b"\xEF\xBB\xBFa\xE2\x80\x8Bb\n",
    );
    assert!(
        text(&both).contains(
            "  to preview a cleaning, give the same text on standard input to: text-inspect clean \
             --policy source --bom strip --remove unexpected-invisibles -\n"
        ),
        "{}",
        shown(&both)
    );
}

/// A direction mark controls reading order, so a refusal of one offers no command that removes
/// it: the report says to check how the text reads without it, and names the repair to choose on
/// purpose, or under a policy that repairs nothing the check for reviewed localization data.
#[test]
fn a_refused_direction_mark_gets_no_removal_command() {
    let input = "\u{05D3}\u{05D5}\u{05D3}\u{200F} x".as_bytes();
    let label = text(&pipe(&["--policy", "label", "-"], input)).to_owned();
    assert!(!label.contains("--remove direction-marks"), "{label}");
    assert!(
        label.ends_with(
            "  a direction mark controls reading order: check how the text reads without it, and \
             if removing it is right, choose the repair on purpose, giving it the same text on \
             standard input: text-inspect --policy label --repair direction-marks -\n"
        ),
        "{label}"
    );
    let source = text(&pipe(&["--policy", "source", "-"], input)).to_owned();
    assert!(!source.contains("--remove direction-marks"), "{source}");
    assert!(
        source.contains(
            "check it with direction marks permitted, giving it the same text on standard input: \
             text-inspect --policy source --permit direction-marks -, and give its directory a \
             path line in .text-policy with the policy that text-inspect --print-policy-string \
             --policy source --permit direction-marks --permit soft-hyphens --permit \
             word-joiners prints\n"
        ),
        "{source}"
    );
    // With another refusal, the cleaning covers the rest and leaves the mark to the reader.
    let both = text(&pipe(
        &["--policy", "source", "-"],
        "a\u{200F}b\u{200B}c\n".as_bytes(),
    ))
    .to_owned();
    assert!(
        both.contains("clean --policy source --remove unexpected-invisibles -\n"),
        "{both}"
    );
    assert!(
        both.contains("would still refuse direction-marks (1 place)"),
        "{both}"
    );
    assert!(
        both.contains("check it with direction marks permitted"),
        "{both}"
    );
}

/// Every refusal names a next step: a soft hyphen and a word joiner get their cleaning and the
/// localization hint and path line a direction mark gets, since a translation's path line
/// permits all three, and an ideographic space its replacement with a space; GitHub annotations
/// carry the same step.
#[test]
fn layout_controls_and_ideographic_spaces_get_a_next_step() {
    let check = |input: &str, args: &[&str]| {
        let mut all = vec!["--policy", "source", "--stdin-filename", "po/de.po"];
        all.extend_from_slice(args);
        all.push("-");
        text(&pipe(&all, input.as_bytes())).to_owned()
    };
    let path_line = "and give its directory a path line in .text-policy with the policy that \
                     text-inspect --print-policy-string --policy source --permit direction-marks \
                     --permit soft-hyphens --permit word-joiners prints";
    for (input, cleaning, what, permit) in [
        (
            "Silben\u{00AD}trennung\n",
            "--remove U+00AD",
            "a soft hyphen marks where a long word may break",
            "--permit soft-hyphens",
        ),
        (
            "a\u{2060}b\n",
            "--remove U+2060",
            "a word joiner keeps a line from breaking",
            "--permit word-joiners",
        ),
    ] {
        let report = check(input, &[]);
        assert!(
            report.contains(&format!(
                "to preview a cleaning: text-inspect clean --policy source {cleaning} po/de.po\n"
            )),
            "{report}"
        );
        assert!(
            report.contains(&format!(
                "  {what}; if the file is reviewed localization data, check it with"
            )),
            "{report}"
        );
        assert!(
            report.contains(&format!(
                "text-inspect --policy source {permit} po/de.po, {path_line}"
            )),
            "{report}"
        );
        let github = check(input, &["--format", "github"]);
        assert!(github.contains(path_line), "{github}");
    }
    let report = check("a\u{3000}b\n", &[]);
    assert!(
        report.contains(
            "to preview a cleaning: text-inspect clean --policy source --replace U+3000=SPACE \
             po/de.po\n"
        ),
        "{report}"
    );
}

/// A byte-order mark before the #! of a script gets no advice to read it as the signature, which
/// would pass a file the system cannot run as a script: the report says to save the file without
/// it, in the hint line and in `what to do`.
#[test]
fn a_byte_order_mark_before_a_shebang_is_never_read_as_the_signature() {
    let input = b"\xEF\xBB\xBF#!/bin/sh\necho hi\n";
    let output = pipe(&["--policy", "source", "-"], input);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output),
        "<stdin>: source: refused: 1 place\n  \
         Review of the original input: 1 warning (run text-inspect -).\n\
         <stdin>:1:1: error[invisibles]: U+FEFF ZERO WIDTH NO-BREAK SPACE\n  \
         the byte-order mark stands before #!, where it stops the script from running: save the \
         file without it, as UTF-8 without a signature\n"
    );
    let detail = text(&pipe(&["--policy", "source", "--detail", "-"], input)).to_owned();
    assert!(!detail.contains("strip"), "{detail}");
    assert!(
        detail.contains("what to do: Save the file without the byte-order mark"),
        "{detail}"
    );
    // With another refusal, the cleaning keeps the mark as text and the advice stays.
    let both = text(&pipe(
        &["--policy", "source", "-"],
        b"\xEF\xBB\xBF#!/bin/sh\necho a\xE2\x80\x8Bb\n",
    ))
    .to_owned();
    assert!(!both.contains("strip"), "{both}");
    assert!(both.contains("save the file without it"), "{both}");
    // Inspection warns.
    let inspected = pipe(&["-"], input);
    assert_eq!(inspected.status.code(), Some(1));
    assert!(
        text(&inspected).contains("warning[bom-before-shebang]"),
        "{}",
        shown(&inspected)
    );
    // Malformed input starting with U+FEFF before #! keeps consumed_signature null, matching
    // decode; a malformed file with U+FEFF not before #! still reports [0, 3].
    let shebang_path = temp_file("bom-shebang-invalid.sh");
    let plain_path = temp_file("bom-plain-invalid.txt");
    std::fs::write(&shebang_path, b"\xEF\xBB\xBF#!/bin/sh\n\xFF").unwrap();
    std::fs::write(&plain_path, b"\xEF\xBB\xBFa\xFF").unwrap();
    let shebang_out = pipe(
        &[
            "--policy",
            "source",
            "--format=json",
            shebang_path.to_str().unwrap(),
        ],
        b"",
    );
    let plain_out = pipe(
        &[
            "--policy",
            "source",
            "--format=json",
            plain_path.to_str().unwrap(),
        ],
        b"",
    );
    let _ = std::fs::remove_file(&shebang_path);
    let _ = std::fs::remove_file(&plain_path);
    assert_eq!(
        shebang_out.status.code(),
        Some(1),
        "{}",
        shown(&shebang_out)
    );
    assert_eq!(plain_out.status.code(), Some(1), "{}", shown(&plain_out));
    let shebang_json = Json::parse(&shebang_out.stdout);
    let plain_json = Json::parse(&plain_out.stdout);
    assert_eq!(
        shebang_json.field("ingress").field("consumed_signature"),
        &Json::Null
    );
    assert_eq!(
        shebang_json
            .field("refusal")
            .field("ingress")
            .field("consumed_signature"),
        &Json::Null
    );
    assert_eq!(
        first_violation(&shebang_json)
            .field("reason")
            .field("error")
            .text(),
        "invalid_utf8"
    );
    assert_eq!(
        plain_json
            .field("ingress")
            .field("consumed_signature")
            .span(),
        0..3
    );
    assert_eq!(
        plain_json
            .field("refusal")
            .field("ingress")
            .field("consumed_signature")
            .span(),
        0..3
    );
}

/// Text that looks like UTF-16 read as UTF-8 says so, as the next step a refusal gives; an empty
/// accepted value says how to require one; inspect --detail says how text after a direction
/// override displays, escaped, and what to do.
#[test]
fn reports_point_at_utf16_an_empty_value_and_what_an_override_displays() {
    let le = pipe(&["-"], b"a\0b\0c\0\n\0");
    assert!(
        text(&le).contains(
            "  looks like UTF-16LE without a byte-order mark; check it with --encoding utf16le\n"
        ),
        "{}",
        shown(&le)
    );
    let be = text(&pipe(&["--policy", "prose", "-"], b"\0a\0b\0c\0\n")).to_owned();
    assert!(
        be.ends_with(
            "  looks like UTF-16BE without a byte-order mark; check it with --encoding utf16be\n"
        ),
        "{be}"
    );
    assert!(!be.contains("to preview a cleaning"), "{be}");

    let empty = pipe(&["--policy", "label", "-"], b"   ");
    assert_eq!(empty.status.code(), Some(0));
    assert!(
        text(&empty).contains(
            "  the accepted text is empty; add --limit graphemes=1.. to require a value\n"
        ),
        "{}",
        shown(&empty)
    );
    let required = pipe(
        &["--policy", "label", "--limit", "graphemes=1..", "-"],
        b"   ",
    );
    assert_eq!(required.status.code(), Some(1));

    let detail = pipe(&["--detail", "-"], "invoice\u{202E}fdp.exe\n".as_bytes());
    assert!(
        text(&detail).contains(
            "    invoice[[\\u{202E}]]fdp.exe\n    stored as \"fdp.exe\", displays as \
             \"exe.pdf\"\n    what to do: Remove it. The text then displays in the order it is stored. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it.\n"
        ),
        "{}",
        shown(&detail)
    );
}

/// A near miss of a rule, pack or action names the one meant; length limits label a preset
/// modified; anatomy lists a cluster only where it holds several scalars, unless --detail.
#[test]
fn near_misses_get_a_suggestion_and_labels_and_anatomy_say_only_what_adds() {
    for (args, wanted) in [
        (
            &["--reject", "mixed-script"][..],
            "did you mean mixed-script-words?",
        ),
        (&["--allow", "latin"][..], "did you mean latin-text?"),
        (
            &["--policy-string", "label:any:emoji=rejet"][..],
            "did you mean reject?",
        ),
    ] {
        let stderr = usage_error(&[args, &["-"]].concat());
        assert!(stderr.contains(wanted), "{args:?}: {stderr}");
    }
    let limited = pipe(&["--policy", "label", "--limit", "utf16=..4", "-"], b"ab");
    assert!(
        text(&limited).starts_with("<stdin>: label, modified (at most 4 UTF-16 units): "),
        "{}",
        shown(&limited)
    );
    let anatomy = text(&pipe(&["anatomy", "-"], "e\u{0301}x".as_bytes())).to_owned();
    let clusters: Vec<&str> = anatomy
        .lines()
        .filter(|line| line.contains("grapheme #"))
        .collect();
    assert_eq!(
        clusters,
        ["  grapheme #0  [0..3) u16[0..2)  scalars 0..2  \"e\\u{0301}\""]
    );
    let every = text(&pipe(
        &["anatomy", "--detail", "-"],
        "e\u{0301}x".as_bytes(),
    ))
    .to_owned();
    assert_eq!(
        every
            .lines()
            .filter(|line| line.contains("grapheme #"))
            .count(),
        2
    );
}

/// A diff that adds line 3 of `a.rs` and line 1 of `b.rs`, and touches `c.rs` only on line 2.
const CHANGE: &str = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -3 +3 @@\n-x\n+c\u{202E}d\n\
diff --git a/b.rs b/b.rs\nnew file mode 100644\n--- /dev/null\n+++ b/b.rs\n@@ -0,0 +1 @@\n+e\u{200B}f\n\
diff --git a/c.rs b/c.rs\n--- a/c.rs\n+++ b/c.rs\n@@ -1,0 +2 @@\n+ok\n\
diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-v\n";

/// A pull request that bumps a submodule changes one line of a gitlink, mode 160000, which names
/// a commit of another repository; a checkout leaves an empty directory there. --changed-lines
/// names it as not checked and checks the other files, where it used to stop with exit 2
/// (TypeScript 988210480d4d87b1de176a28974ef4a7292ab4d1, `tsc/_submodules/TypeScript`).
#[test]
fn changed_lines_leave_out_a_submodule_bump() {
    let diff = "diff --git a/sub b/sub\nindex 4d4f005c854..5848bc5157b 160000\n--- a/sub\n+++ b/sub\n\
                @@ -1 +1 @@\n-Subproject commit 4d4f005c8541e0255a9d8791205fdce326e462bc\n\
                +Subproject commit 5848bc5157b22ff7f4e3369f4645a514a433b15f\n\
                diff --git a/a.rs b/a.rs\nindex 1..2 100644\n--- a/a.rs\n+++ b/a.rs\n\
                @@ -1 +1 @@\n-x\n+a\u{200B}b\n";
    let dir = scratch(
        "changed-lines-submodule",
        &[
            ("change.diff", diff.as_bytes()),
            ("a.rs", "a\u{200B}b\n".as_bytes()),
        ],
    );
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let out = command()
        .current_dir(&dir)
        .args(["--policy", "source", "--changed-lines", "change.diff"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert!(
        text(&out).contains("a.rs:1:2: error[invisibles]"),
        "{}",
        shown(&out)
    );
    assert!(
        text(&out).starts_with(
            "sub: not checked: a submodule, whose changed line names a commit of another \
             repository\n"
        ),
        "{}",
        shown(&out)
    );
    assert!(
        text(&out).contains("checked 2 inputs: 1 refused, 1 not checked\n"),
        "{}",
        shown(&out)
    );
}

#[test]
fn changed_lines_report_and_fail_only_what_the_diff_adds() {
    let dir = scratch(
        "changed-lines",
        &[
            ("change.diff", CHANGE.as_bytes()),
            // A zero width space on line 1, which the diff does not touch, and an override on
            // line 3, which it adds.
            ("a.rs", "a\u{200B}b\nok\nc\u{202E}d\n".as_bytes()),
            ("b.rs", "e\u{200B}f\n".as_bytes()),
            ("c.rs", "g\u{200B}h\nok\n".as_bytes()),
        ],
    );
    let run = |format: &str| {
        command()
            .current_dir(&dir)
            .args(["--policy", "source", "--changed-lines", "change.diff"])
            .args(["--format", format])
            .output()
            .unwrap()
    };
    let out = run("text");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        text(&out),
        "a.rs: source: refused: 1 place on the changed lines; 1 on other lines\n  \
         Review of the original input: 2 warnings (run text-inspect a.rs).\n\
         a.rs:3:2: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE\n\
         \x20 to preview a cleaning: text-inspect clean --policy source --remove direction-controls --remove unexpected-invisibles a.rs\n\
         b.rs: source: refused: 1 place on the changed lines\n  \
         Review of the original input: 1 warning (run text-inspect b.rs).\n\
         b.rs:1:2: error[invisibles]: U+200B ZERO WIDTH SPACE\n\
         \x20 to preview a cleaning: text-inspect clean --policy source --remove unexpected-invisibles b.rs\n\
         c.rs: source: nothing refused on the changed lines; 1 place refused on other lines\n\
         2 places in 2 files on lines the diff did not add were not reported; to see them, check \
         the whole files: text-inspect --policy source a.rs c.rs\n\
         checked 3 inputs: 2 refused, 1 passed with places refused on other lines\n\
         A file that holds such characters on purpose, such as a test fixture or recorded output, \
         gets a skip line in .text-policy rather than a cleaning.\n"
    );
    // A refusal is an error annotation, as the check fails; the lines after the annotations are
    // the job summary, in Markdown, naming the policy and each file that did not pass.
    let github = run("github");
    assert_eq!(github.status.code(), Some(1));
    let lines: Vec<&str> = text(&github).lines().collect();
    assert_eq!(lines.len(), 8, "{}", shown(&github));
    assert!(lines[0].starts_with("::error file=a.rs,line=3,col=2,"));
    assert!(lines[1].starts_with("::error file=b.rs,line=1,col=2,"));
    assert_eq!(
        lines[2],
        "::notice title=text-inspect::2 places in 2 files on lines the diff did not add were not \
         reported; to see them, check the whole files: text-inspect --policy source a.rs c.rs"
    );
    assert_eq!(
        &lines[3..],
        [
            "checked 3 inputs under `source` (2 annotations): 2 refused, 1 passed with places \
             refused on other lines",
            "- refused: `a.rs`",
            "- refused: `b.rs`",
            "- passed with places refused on other lines: `c.rs`",
            "A file that holds such characters on purpose, such as a test fixture or recorded \
             output, gets a skip line in .text-policy rather than a cleaning.",
        ]
    );
    let lowered = command()
        .current_dir(&dir)
        .args(["--policy", "source", "--changed-lines", "change.diff"])
        .args(["--format", "github", "--github-level", "warning"])
        .output()
        .unwrap();
    assert!(text(&lowered).starts_with("::warning file=a.rs,line=3,col=2,"));
    // SARIF counts the places on other lines too, in a note about the whole run.
    let sarif = run("sarif");
    assert!(
        text(&sarif).contains(
            "{\"level\":\"note\",\"message\":{\"text\":\"2 places in 2 files on lines the diff \
             did not add were not reported; to see them, check the whole files: text-inspect \
             --policy source a.rs c.rs\"},\"ruleId\":\"text-inspect\"}"
        ),
        "{}",
        shown(&sarif)
    );
    let json = run("json");
    let doc = Json::parse(&json.stdout);
    let results = doc.field("results").list();
    let outcomes: Vec<&str> = results
        .iter()
        .map(|result| result.field("outcome").text())
        .collect();
    assert_eq!(outcomes, ["refuse", "refuse", "pass-on-changed-lines"]);
    assert_eq!(results[2].field("exit").num(), 0);
    let changed = results[0].field("changed_lines");
    assert_eq!(changed.field("reported").num(), 1);
    assert_eq!(changed.field("other").num(), 1);
    assert_eq!(doc.field("changed_lines").field("other").num(), 2);
    assert_eq!(
        doc.field("changed_lines").field("other_inputs").num(),
        1 + 1
    );
    // The diff from standard input gives the same report.
    let piped = command()
        .current_dir(&dir)
        .args(["--policy", "source", "--changed-lines", "-"])
        .stdin(std::fs::File::open(dir.join("change.diff")).unwrap())
        .output()
        .unwrap();
    assert_eq!(piped.stdout, out.stdout);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn changed_lines_fail_when_matches_past_the_kept_ones_may_be_on_a_changed_line() {
    // 70 zero width spaces on line 1, untouched; the diff adds line 2, which holds nothing the
    // policy refuses, but the refusal kept only 64 matches, all before it.
    let many = "\u{200B}".repeat(70);
    let file = format!("{many}\nok\n");
    let early = format!("ok\n{many}\n");
    let diff = b"--- a/f.rs\n+++ b/f.rs\n@@ -2 +2 @@\n-x\n+ok\n";
    let first = b"--- a/f.rs\n+++ b/f.rs\n@@ -1 +1 @@\n-x\n+ok\n";
    let dir = scratch(
        "changed-lines-cut",
        &[
            ("f.rs", file.as_bytes()),
            ("late.diff", diff),
            ("first.diff", first),
        ],
    );
    let out = command()
        .current_dir(&dir)
        .args(["--policy", "source", "--changed-lines", "late.diff"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    // The headline says the check is incomplete, never "0 places", and the next line gives the
    // command that shows the rest.
    assert!(
        text(&out).starts_with(
            "f.rs: source: refused: no place on the changed lines among the first 64 rule \
             matches, which a refusal keeps, but places past them may be, so the check is \
             incomplete; 64 on other lines\n"
        ),
        "{}",
        shown(&out)
    );
    assert!(
        text(&out).contains(
            "  the file fails, since a place past the kept matches may be on a changed line; to \
             see them, check the whole file: text-inspect --policy source f.rs\n"
        ),
        "{}",
        shown(&out)
    );
    // When the changed line comes before the last kept match, the rest are after it.
    std::fs::write(dir.join("f.rs"), early).unwrap();
    let out = command()
        .current_dir(&dir)
        .args(["--policy", "source", "--changed-lines", "first.diff"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    let _ = std::fs::remove_dir_all(dir);
}

/// A refusal at decoding or at a repair comes before the rules, which then run on no line: a
/// change that adds a direction control to a file with an old byte that is not UTF-8, or an old
/// place a repair refuses, fails as incomplete instead of passing.
#[test]
fn changed_lines_fail_when_the_check_stopped_before_the_rules() {
    let diff = b"--- a/f.txt\n+++ b/f.txt\n@@ -0,0 +1 @@\n+evil \xE2\x80\xAE\n";
    let dir = scratch(
        "changed-lines-early",
        &[
            ("f.txt", b"evil \xE2\x80\xAE\nb\ncaf\xE9\n"),
            ("first.diff", diff),
        ],
    );
    let run = |policy: &str| {
        command()
            .current_dir(&dir)
            .args(["--policy", policy, "--changed-lines", "first.diff"])
            .output()
            .unwrap()
    };
    let out = run("source");
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert!(
        text(&out).starts_with(
            "f.txt: source: refused at ingress: no place on the changed lines, but the check \
             stopped before the rules ran on them, so it is incomplete; 1 on other lines\n  the \
             file fails, since the rules did not run on its changed lines; to see where the check \
             stopped, check the whole file: text-inspect --policy source f.txt\n"
        ),
        "{}",
        shown(&out)
    );
    // A zero width space between a letter and its accent stops prose at its repair.
    std::fs::write(
        dir.join("f.txt"),
        "evil \u{202E}\nb\ne\u{200B}\u{0301}\n".as_bytes(),
    )
    .unwrap();
    let out = run("prose");
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert!(
        text(&out).starts_with("f.txt: prose: refused at the paste-debris repair: no place"),
        "{}",
        shown(&out)
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A refusal at the candidate check stops before authorized NFC, repair postconditions (for
/// repairs other than cr) and length limits run, so --changed-lines fails as incomplete when
/// the policy has any of those, while policies without them (such as source) still pass.
#[test]
fn changed_lines_fail_when_a_candidate_refusal_skips_output_checks_or_limits() {
    let diff = "--- a/f.txt\n+++ b/f.txt\n@@ -2 +2 @@\n-ok\n+a\u{0303}\u{200B}\u{0E01}\n";
    let dir = scratch(
        "changed-lines-candidate",
        &[
            // Line 1 (unchanged) fails candidate via U+202E.
            // Line 2 (added) holds a\u{0303}\u{200B}\u{0E01}, which passes candidate under
            // prose (U+0303 has Thai in Script_Extensions) and fails output after NFC.
            (
                "f.txt",
                "bad \u{202E}\na\u{0303}\u{200B}\u{0E01}\n".as_bytes(),
            ),
            ("second.diff", diff.as_bytes()),
        ],
    );
    let run = |extra: &[&str]| {
        command()
            .current_dir(&dir)
            .args(extra)
            .args(["--changed-lines", "second.diff"])
            .output()
            .unwrap()
    };

    // prose repairs non-nfc and paste-debris, so output-stage checks were skipped.
    let out = run(&["--policy", "prose"]);
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert!(
        text(&out).starts_with(
            "f.txt: prose: refused: no place on the changed lines, but the check stopped before \
             the output-stage checks ran, so it is incomplete; 1 on other lines\n  Review of the \
             original input: 1 warning (run text-inspect f.txt).\n  the file fails, \
             since the output-stage checks did not run; to see where the check stopped, check the \
             whole file: text-inspect --policy prose f.txt\n"
        ),
        "{}",
        shown(&out)
    );
    let json = run(&["--policy", "prose", "--format", "json"]);
    assert_eq!(json.status.code(), Some(1), "{}", shown(&json));
    let doc = Json::parse(&json.stdout);
    let result = &doc.field("results").list()[0];
    let changed = result.field("changed_lines");
    assert_eq!(changed.field("reported").num(), 0);
    assert_eq!(changed.field("other").num(), 1);
    assert!(matches!(changed.field("undecided"), Json::Bool(true)));
    let github = run(&["--policy", "prose", "--format", "github"]);
    assert_eq!(github.status.code(), Some(1), "{}", shown(&github));
    assert!(
        text(&github).contains(
            "incomplete: the check stopped on another line at the candidate check, before the \
             output-stage checks ran"
        ),
        "{}",
        shown(&github)
    );

    // prose with a length limit names both.
    let both = run(&["--policy", "prose", "--limit", "graphemes=..20"]);
    assert_eq!(both.status.code(), Some(1), "{}", shown(&both));
    assert!(
        text(&both).contains("before the output-stage checks and length limits ran"),
        "{}",
        shown(&both)
    );

    // source with a length limit names only the length limits.
    std::fs::write(
        dir.join("f.txt"),
        "bad \u{202E}\nadded line over limit\n".as_bytes(),
    )
    .unwrap();
    std::fs::write(
        dir.join("second.diff"),
        "--- a/f.txt\n+++ b/f.txt\n@@ -2 +2 @@\n-ok\n+added line over limit\n",
    )
    .unwrap();
    let limited = run(&["--policy", "source", "--limit", "bytes=..10"]);
    assert_eq!(limited.status.code(), Some(1), "{}", shown(&limited));
    assert!(
        text(&limited).contains("before the length limits ran, so it is incomplete"),
        "{}",
        shown(&limited)
    );

    // source with a non-cr repair (no NFC) still runs a repair postcondition at output.
    let post = run(&["--policy", "source", "--repair", "paste-debris"]);
    assert_eq!(post.status.code(), Some(1), "{}", shown(&post));
    assert!(
        text(&post).contains("before the output-stage checks ran, so it is incomplete"),
        "{}",
        shown(&post)
    );

    // Policies with no length limits and no repairs other than cr run no output-stage check.
    let source = run(&["--policy", "source", "--format", "json"]);
    assert_eq!(source.status.code(), Some(0), "{}", shown(&source));
    let doc = Json::parse(&source.stdout);
    let result = &doc.field("results").list()[0];
    assert_eq!(result.field("outcome").text(), "pass-on-changed-lines");
    assert!(matches!(
        result.field("changed_lines").field("undecided"),
        Json::Bool(false)
    ));
    let source_cr = run(&["--policy", "source", "--repair", "cr"]);
    assert_eq!(source_cr.status.code(), Some(0), "{}", shown(&source_cr));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn lists_take_crlf_and_blank_lines_and_skip_what_is_not_a_file() {
    let dir = scratch(
        "lists",
        &[
            ("ok.txt", b"ok\n"),
            ("list", b"ok.txt\r\n\nok.txt\n\ndir\ndangling\ndirlink\n"),
            ("missing-list", b"missing.txt\n"),
        ],
    );
    std::fs::create_dir(dir.join("dir")).unwrap();
    std::os::unix::fs::symlink("nowhere", dir.join("dangling")).unwrap();
    std::os::unix::fs::symlink("dir", dir.join("dirlink")).unwrap();
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();
    let skipped = run(&[
        "--policy",
        "source",
        "--skip-binary",
        "--files-from",
        "list",
    ]);
    assert_eq!(skipped.status.code(), Some(0));
    assert_eq!(
        text(&skipped),
        "dir: not checked: not a file (a directory)\n\
         dangling: not checked: not a file (a symbolic link to a file that does not exist)\n\
         dirlink: not checked: not a file (a symbolic link to a directory)\n\
         checked 5 inputs: 3 not checked, 2 passed\n"
    );
    let unread = run(&["--policy", "source", "--files-from", "list"]);
    assert_eq!(unread.status.code(), Some(2));
    let errors = String::from_utf8(unread.stderr).unwrap();
    assert!(
        errors.contains("cannot read \"dir\" (a directory); text-inspect reads files and does not search directories: list the files with git ls-files -z or find -type f -print0"),
        "{errors}"
    );
    assert!(errors.contains("cannot read \"dangling\" (a symbolic link to a file that does not exist); add --skip-binary"), "{errors}");
    // Why a listed file may not exist is said once, after the summary.
    let missing = run(&["--files-from", "missing-list"]);
    assert!(
        text(&missing).ends_with(
            "checked 1 input: 1 unreadable\n1 input named does not exist: a list of changed \
             files names deleted files too, as git diff --name-only does unless given \
             --diff-filter=d\n"
        ),
        "{}",
        shown(&missing)
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn near_miss_arguments_say_what_was_meant() {
    let dir = scratch("near-miss", &[("-dash.txt", b"ok\n"), ("ok.txt", b"ok\n")]);
    let error = |args: &[&str]| {
        let out = command().current_dir(&dir).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    assert_eq!(
        error(&["-dash.txt"]),
        "text-inspect: unknown option \"-dash.txt\"; for the file of that name, put -- before it: text-inspect -- -dash.txt\n"
    );
    assert!(error(&["-nofile.txt"]).contains("put -- before a file name that starts with -"));
    assert_eq!(
        error(&["prose", "ok.txt"]),
        "text-inspect: \"prose\" is a preset, not an operation; give it with --policy: text-inspect --policy prose FILE...\n"
    );
    assert!(error(&["--policy", "prose", "-o", "-", "ok.txt"]).contains("use --write"));
    assert!(error(&["--stdin-filename", "", "-"]).contains("its name is empty"));
    assert!(
        error(&["--changed-lines", "x.diff"])
            .contains("--changed-lines needs a policy, since it reports what a policy refuses")
    );
    assert!(
        error(&["--policy", "source", "--changed-lines", "x.diff", "ok.txt"])
            .contains("takes its inputs from the diff")
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn excerpts_show_letters_raw_mark_the_finding_inline_and_escape_by_reader() {
    let line =
        "caf\u{00E9} \u{05E9}\u{05DC} \u{1F600} \u{201C}q\u{201D} \u{0416}\u{4E2D} a\u{200B}b\n";
    let detail = pipe(&["--detail", "-"], line.as_bytes());
    assert!(
        text(&detail).contains(
            "    caf\u{00E9} \\u{05E9}\\u{05DC} \\u{1F600} \u{201C}q\u{201D} \u{0416}\u{4E2D} a[[\\u{200B}]]b\n"
        ),
        "{}",
        shown(&detail)
    );
    let raw = pipe(&["--detail", "--raw-unicode", "-"], line.as_bytes());
    assert!(
        text(&raw).contains(
            // The emoji is a note of its own, so it stays escaped in every excerpt.
            "    caf\u{00E9} \u{05E9}\u{05DC} \\u{1F600} \u{201C}q\u{201D} \u{0416}\u{4E2D} a[[\\u{200B}]]b\n"
        ),
        "{}",
        shown(&raw)
    );
    let json = pipe(&["--raw-unicode", "--format", "json", "-"], line.as_bytes());
    assert_eq!(json.status.code(), Some(2));
    // A GitHub annotation names the real file: CR and LF in percent escapes, letters raw.
    let named = pipe(
        &[
            "--format",
            "github",
            "--reject",
            "controls",
            "--stdin-filename",
            "\u{05E9}\nx,\u{200B}.txt",
            "-",
        ],
        b"\x01",
    );
    // The LF in the name is refused too, on the file, before its contents.
    assert!(
        text(&named).starts_with(
            "::error file=\u{05E9}%0Ax%2C\\u{200B}.txt,title=file name::Selected checks (rejects \
             controls): refused: the file name holds U+000A LINE FEED (LF) (controls)"
        ),
        "{}",
        shown(&named)
    );
}

#[test]
fn sarif_colour_and_line_endings_are_serializations_of_the_same_results() {
    let dir = scratch(
        "serializations",
        &[
            ("bidi.rs", "a\u{202E}b\n".as_bytes()),
            ("ok.rs", b"ok\n"),
            ("crlf.txt", b"a\r\nb  \nc\n"),
        ],
    );
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();
    let sarif = run(&[
        "--format", "sarif", "--policy", "source", "bidi.rs", "ok.rs",
    ]);
    assert_eq!(sarif.status.code(), Some(1));
    let log = Json::parse(&sarif.stdout);
    assert_eq!(log.field("version").text(), "2.1.0");
    let runs = log.field("runs").list();
    assert_eq!(runs[0].field("columnKind").text(), "unicodeCodePoints");
    let results = runs[0].field("results").list();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].field("ruleId").text(), "direction-overrides@1");
    assert_eq!(results[0].field("level").text(), "error");
    assert_eq!(
        results[0].field("message").field("text").text(),
        "U+202E RIGHT-TO-LEFT OVERRIDE; to preview a cleaning: text-inspect \
         clean --policy source --remove direction-controls bidi.rs"
    );
    let location = &results[0].field("locations").list()[0].field("physicalLocation");
    assert_eq!(
        location.field("artifactLocation").field("uri").text(),
        "bidi.rs"
    );
    assert_eq!(location.field("region").field("startColumn").num(), 2);
    assert_eq!(results[1].field("ruleId").text(), "review-warnings");
    assert_eq!(results[1].field("level").text(), "note");
    assert!(
        results[1]
            .field("message")
            .field("text")
            .text()
            .contains("direction-override: 1")
    );
    assert_eq!(
        results[1]
            .field("properties")
            .field("reasons")
            .field("review:direction-override")
            .num(),
        1
    );
    let invocation = &runs[0].field("invocations").list()[0];
    assert_eq!(invocation.field("exitCode").num(), 1);
    assert_eq!(invocation.field("executionSuccessful"), &Json::Bool(true));
    // A code-scanning viewer explains each rule the results name, in the catalogue's words.
    let rules = runs[0].field("tool").field("driver").field("rules").list();
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].field("id").text(), "direction-overrides@1");
    assert_eq!(rules[1].field("id").text(), "review-warnings");
    assert!(
        rules[0]
            .field("helpUri")
            .text()
            .ends_with("/text-policy/docs/policies.md#first-principles-rules")
    );
    assert!(
        !rules[0]
            .field("shortDescription")
            .field("text")
            .text()
            .is_empty()
    );
    let usage = run(&["--format", "sarif", "--bogus"]);
    assert_eq!(usage.status.code(), Some(2));
    let log = Json::parse(&usage.stdout);
    let invocation = &log.field("runs").list()[0].field("invocations").list()[0];
    assert_eq!(invocation.field("executionSuccessful"), &Json::Bool(false));
    assert!(
        run(&["--format", "sarif", "compare", "ok.rs", "bidi.rs"])
            .status
            .code()
            == Some(2)
    );

    let colour = run(&["--color", "always", "--policy", "source", "bidi.rs"]);
    assert!(
        text(&colour).starts_with(
            "bidi.rs: source: \x1b[1;31mrefused\x1b[0m: 1 place\n  \
             Review of the original input: 1 warning (run text-inspect bidi.rs).\n\
             bidi.rs:1:2: \x1b[1;31merror\x1b[0m[direction-overrides]:"
        ),
        "{}",
        shown(&colour)
    );
    // Standard output is a pipe here, so auto leaves colour out.
    assert!(!text(&run(&["--policy", "source", "bidi.rs"])).contains('\x1b'));

    let written = run(&[
        "--policy",
        "prose",
        "--line-endings",
        "crlf",
        "-o",
        "out.txt",
        "crlf.txt",
    ]);
    assert_eq!(written.status.code(), Some(0));
    assert_eq!(
        std::fs::read(dir.join("out.txt")).unwrap(),
        b"a\r\nb\r\nc\r\n"
    );
    assert!(text(&written).ends_with(
        "  wrote 9 bytes to \"out.txt\", the accepted text with each line ending written as CR LF\n"
    ));
    let json = run(&[
        "--policy",
        "prose",
        "--line-endings",
        "crlf",
        "--format",
        "json",
        "-o",
        "out2.txt",
        "crlf.txt",
    ]);
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("written").field("line_endings").text(), "crlf");
    assert_eq!(report.field("written").field("bytes").num(), 9);
    assert!(
        run(&["--policy", "prose", "--line-endings", "crlf", "crlf.txt"])
            .status
            .code()
            == Some(2)
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn line_endings_crlf_respects_policy_bytes_limit() {
    let dir = scratch("crlf-bytes-limit", &[("five.txt", b"a\nb\nc\nd\ne\n")]);
    let out = dir.join("out.txt");
    let json_out = dir.join("json-out.txt");

    // --write -: 10 bytes LF passes admission, 15 bytes CRLF exceeds bytes=..10 and writes nothing.
    let written = pipe(
        &[
            "--policy-string",
            "source:any:bytes=..10",
            "--line-endings",
            "crlf",
            "--write",
            "-",
        ],
        b"a\nb\nc\nd\ne\n",
    );
    assert_eq!(written.status.code(), Some(1));
    assert!(
        written.stdout.is_empty(),
        "stdout was not empty: {:?}",
        text(&written)
    );
    let err = String::from_utf8_lossy(&written.stderr);
    assert!(
        err.contains("bytes: 15, maximum 10, 5 over"),
        "unexpected stderr: {err}"
    );

    // -o PATH under prose: refuses before creating the output file.
    let to_file = command()
        .current_dir(&dir)
        .args([
            "--policy-string",
            "prose:any:bytes=..10",
            "--line-endings",
            "crlf",
            "-o",
            "out.txt",
            "five.txt",
        ])
        .output()
        .unwrap();
    assert_eq!(to_file.status.code(), Some(1));
    assert!(!out.exists(), "output file should not be created");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&to_file.stdout),
        String::from_utf8_lossy(&to_file.stderr)
    );
    assert!(
        combined.contains("bytes: 15, maximum 10, 5 over"),
        "unexpected output: {combined}"
    );

    // --format json -o PATH: outcome refuse, nothing written, limit:max bytes 10 actual 15.
    let json = command()
        .current_dir(&dir)
        .args([
            "--policy-string",
            "prose:any:bytes=..10",
            "--line-endings",
            "crlf",
            "--format",
            "json",
            "-o",
            "json-out.txt",
            "five.txt",
        ])
        .output()
        .unwrap();
    assert_eq!(json.status.code(), Some(1));
    assert!(!json_out.exists(), "json output file should not be created");
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("outcome").text(), "refuse");
    assert!(
        report
            .get("written")
            .is_none_or(|v| matches!(v, Json::Null))
    );
    let violation = first_violation(&report);
    let reason = violation.field("reason");
    assert_eq!(reason.field("kind").text(), "limit");
    assert_eq!(reason.field("direction").text(), "max");
    assert_eq!(reason.field("unit").text(), "bytes");
    assert_eq!(reason.field("bound").num(), 10);
    assert_eq!(reason.field("actual").num(), 15);

    // Boundary pass: 6 bytes LF -> 9 bytes CRLF fits bytes=..9.
    let boundary = pipe(
        &[
            "--policy-string",
            "source:any:bytes=..9",
            "--line-endings",
            "crlf",
            "--write",
            "-",
        ],
        b"a\nb\nc\n",
    );
    assert_eq!(boundary.status.code(), Some(0));
    assert_eq!(boundary.stdout, b"a\r\nb\r\nc\r\n");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn policy_json_counts_places_in_its_own_view_with_their_script() {
    // A tab at the end of a line is two rule matches in the proof record and one place in the
    // view.
    let trojan = pipe(
        &[
            "--policy-string",
            "any:controls-except-lf=reject,line-end-whitespace=reject",
            "--format",
            "json",
            "-",
        ],
        "let a = 1;\t\n".as_bytes(),
    );
    let report = Json::parse(&trojan.stdout);
    assert_eq!(violations(&report).len(), 2);
    let places = report.field("places");
    assert_eq!(places.field("total").num(), 1);
    let place = &places.field("items").list()[0];
    assert_eq!(place.field("line").num(), 1);
    assert_eq!(place.field("column").num(), 11);
    let rules: Vec<&str> = place.field("rules").list().iter().map(Json::text).collect();
    assert_eq!(rules, ["controls-except-lf@1", "line-end-whitespace@1"]);
    assert_eq!(place.field("message").text(), "U+0009 CHARACTER TABULATION");
    // Characters outside the repertoire are one place each, with their script.
    let hindi = pipe(
        &[
            "--policy",
            "label",
            "--allow",
            "latin-text",
            "--format",
            "json",
            "-",
        ],
        "ok \u{0928}\u{092E}".as_bytes(),
    );
    let report = Json::parse(&hindi.stdout);
    let items = report.field("places").field("items").list();
    assert_eq!(items.len(), 2);
    assert!(
        items
            .iter()
            .all(|item| item.field("script").text() == "Devanagari")
    );
    assert_eq!(report.field("schema").num(), 10);
}

#[test]
fn io_messages_leave_the_platform_number_to_json() {
    let dir = scratch("os-error", &[("ok.txt", b"ok\n")]);
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();
    let text_run = run(&["ok.txt", "missing.txt"]);
    let errors = String::from_utf8(text_run.stderr).unwrap();
    assert!(
        errors.contains(&format!(
            "cannot read \"missing.txt\" ({})\n",
            missing_message()
        )),
        "{errors}"
    );
    assert!(!errors.contains("os error"), "{errors}");
    let json = run(&["--format", "json", "ok.txt", "missing.txt"]);
    let doc = Json::parse(&json.stdout);
    let error = doc.field("results").list()[1].field("error");
    assert_eq!(
        error.field("message").text(),
        format!("cannot read \"missing.txt\" ({})", missing_message())
    );
    assert!(error.field("os_error").num() > 0);
    // Every input a run reads gets the same words: a list and a diff too.
    for (option, value) in [("--files-from", "nolist"), ("--changed-lines", "nodiff")] {
        let words = format!("cannot read {option} \"{value}\" ({})", missing_message());
        let text_run = run(&["--policy", "source", option, value]);
        let errors = String::from_utf8(text_run.stderr).unwrap();
        assert_eq!(errors, format!("text-inspect: {words}\n"));
        let json = run(&["--policy", "source", "--format", "json", option, value]);
        let error = Json::parse(&json.stdout);
        let error = error.field("error");
        assert_eq!(error.field("kind").text(), "io");
        assert_eq!(error.field("message").text(), words);
        assert!(error.field("os_error").num() > 0);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn messages_name_what_they_mean_in_one_form() {
    let dir = scratch(
        "messages",
        &[("ok.txt", b"ok\n"), ("pdf.txt", b"a\x03b\x0cc\n")],
    );
    let run = |args: &[&str], stdin: &[u8]| {
        let mut child = command()
            .current_dir(&dir)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(stdin);
        child.wait_with_output().unwrap()
    };
    let error = |args: &[&str]| String::from_utf8(run(args, b"").stderr).unwrap();
    // A kind line names each character of its kind.
    assert!(text(&run(&["pdf.txt"], b"")).contains(
        "pdf.txt:1:2: warning[control]: U+0003 END OF TEXT, also U+000C FORM FEED (FF) (2 locations)\n"
    ));
    assert!(
        error(&["-qh"]).contains("short options do not combine; give each on its own, as -q -h")
    );
    assert!(error(&["-ofile.txt"]).contains("give the path after a space, as -o file.txt"));
    assert_eq!(run(&["help", "help"], b"").status.code(), Some(0));
    assert!(
        error(&["clean", "--policy", "prose", "--remove"]).contains("--remove requires a selector")
    );
    assert!(
        error(&[
            "clean",
            "--policy",
            "prose",
            "--remove",
            "controls+U+0041",
            "ok.txt"
        ])
        .contains("controls is a named selector, which + cannot join to others")
    );
    let lower = run(
        &[
            "clean",
            "--policy",
            "prose",
            "--replace",
            "u+0003=space",
            "-",
        ],
        b"a\x03b\n",
    );
    assert_eq!(
        lower.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&lower.stderr)
    );
    // The reason is the platform's own words for a missing file, as for any other input.
    let notes = error(&["notes"]);
    let expected = format!(
        "text-inspect: cannot read \"notes\" ({}), and it is not an operation either",
        missing_message()
    );
    assert!(
        notes.starts_with(&expected),
        "expected a message starting {expected:?}, got {notes:?}"
    );
    // A cleaning counts its changes as a check counts its repairs.
    assert!(text(&lower).contains(": accepted after cleaning: 1 change (the output differs)\n"));
    // Units have one name, and a limit says when repairs lengthened the text.
    let grown = run(
        &["--policy", "prose", "--limit", "scalars=..1", "-"],
        "\u{0958}".as_bytes(),
    );
    assert!(
        text(&grown).contains(
            "error[limit]: scalars: 2, maximum 1, 1 over; the repairs made the text longer, from 1 scalar\n"
        ),
        "{}",
        shown(&grown)
    );
    let clear = run(&["-"], b"ok\n");
    assert!(
        text(&clear).contains("  UTF-8, 3 graphemes, 1 line"),
        "{}",
        shown(&clear)
    );
    // facts names the file it read.
    let facts = run(&["facts", "ok.txt"], b"");
    assert!(String::from_utf8_lossy(&facts.stdout).contains("\"path\":\"ok.txt\""));
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn in_place_replaces_each_input_on_its_own_and_says_a_file_was_read_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch(
        "in-place-many",
        &[
            ("a.txt", b"a  \n"),
            ("b.txt", b"b\x07\n"),
            ("c.txt", b"c \n"),
        ],
    );
    std::fs::set_permissions(dir.join("c.txt"), std::fs::Permissions::from_mode(0o444)).unwrap();
    let output = command()
        .current_dir(&dir)
        .args(["--policy", "prose", "--in-place", "a.txt", "b.txt", "c.txt"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"a\n");
    // A refused file is left as it was.
    assert_eq!(std::fs::read(dir.join("b.txt")).unwrap(), b"b\x07\n");
    assert_eq!(std::fs::read(dir.join("c.txt")).unwrap(), b"c\n");
    let mode = std::fs::metadata(dir.join("c.txt"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o444);
    assert!(
        text(&output).contains(
            "  wrote 2 bytes to \"c.txt\", which is read-only: it was replaced and stays read-only\n"
        ),
        "{}",
        shown(&output)
    );
    // A repaired file passed, but its accepted text differs from it, so it is counted apart.
    assert!(text(&output).ends_with("checked 3 inputs: 1 refused, 2 repaired\n"));
    std::fs::set_permissions(dir.join("c.txt"), std::fs::Permissions::from_mode(0o644)).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

// Where a build cannot see a file's other names, it refuses to replace a file rather than
// replace it unchecked.
#[cfg(not(unix))]
#[test]
fn a_build_that_cannot_check_a_replacement_refuses_it() {
    let dir = scratch("no-replace", &[("a.txt", b"a  \n"), ("out.txt", b"old\n")]);
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();
    let in_place = run(&["--policy", "prose", "--in-place", "a.txt"]);
    assert_eq!(in_place.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&in_place.stderr).contains("cannot see a file's other names"));
    assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"a  \n");
    let overwrite = run(&["--policy", "prose", "-o", "out.txt", "--overwrite", "a.txt"]);
    assert_eq!(overwrite.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&overwrite.stderr).contains("cannot see a file's other names"));
    assert_eq!(std::fs::read(dir.join("out.txt")).unwrap(), b"old\n");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn short_form_errors_say_what_to_write() {
    let error = |policy: &str| {
        let out = pipe(&["--policy-string", policy, "-"], b"ok");
        assert_eq!(out.status.code(), Some(2), "{policy}");
        String::from_utf8(out.stderr).unwrap()
    };
    assert!(
        error("prose:latin-text:greek-text")
            .contains("is a second repertoire section; join packs with +")
    );
    assert!(error("prose:any:cr=repair")
        .contains("the start already has that action, and a short form names a setting only where it changes the start"));
    assert!(
        error("any:invisibles=reject:emoji=reject").contains(
            "settings are joined by commas, not colons, but a colon joins two at byte 21"
        )
    );
}

/// The CLI names a character as `describe()` does: for each catalogue witness, the label in
/// `describe()`'s parentheses, `U+0430 CYRILLIC SMALL LETTER A` or a mixed-script word's odd
/// letter, starts a refusal line's message, so the CLI, the bindings and the debugger give one
/// phrase for one finding.
#[test]
fn refusal_lines_name_characters_as_describe_does() {
    use text_policy::{
        Action, Admission, Edition, Input, Options, PackId, PackSet, PolicyBuilder, Repertoire,
        RuleId,
    };
    let edition = Edition::newest().unwrap();
    let mut compared = 0;
    let mut faults = Vec::new();
    for (args, witness) in witnesses() {
        let mut builder = PolicyBuilder::new(edition);
        builder = match args[0].as_str() {
            "--allow" => builder.repertoire(Repertoire::packs(PackSet::single(
                PackId::resolve(&args[1]).unwrap(),
            ))),
            _ => builder.action(RuleId::resolve(&args[1]).unwrap(), Action::Reject),
        };
        let policy = builder.build().unwrap();
        let Admission::Refuse(refused) = policy
            .admit(Input::str(&witness), &Options::for_max_input(4096))
            .unwrap()
        else {
            continue;
        };
        let mut all: Vec<&str> = args.iter().map(String::as_str).collect();
        all.push("-");
        let output = pipe(&all, witness.as_bytes());
        let messages: Vec<&str> = text(&output)
            .lines()
            .filter_map(|line| line.split_once("]: ").map(|(_, message)| message))
            .collect();
        for found in refused.findings(edition).iter() {
            let words = found.describe(edition, Input::str(&witness)).unwrap();
            // The label is the parenthesised part after what was found, which may hold its own
            // parentheses, as `(Cyrillic)`.
            let Some(start) = words.find(" (") else {
                continue;
            };
            let mut depth = 0;
            let mut end = None;
            for (at, c) in words[start + 1..].char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(start + 1 + at);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let label = &words[start + 2..end.unwrap()];
            if !label.starts_with("U+") {
                continue;
            }
            compared += 1;
            if !messages.iter().any(|message| message.starts_with(label)) {
                faults.push(format!(
                    "{args:?} {witness:?}: describe says {label:?}; the CLI says {messages:?}"
                ));
            }
        }
    }
    assert!(compared >= 15, "compared {compared}");
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The help's repair order is the engine's: its preliminary passes, from `profile.rs`, then
/// `non-nfc`, which always runs last. A rule added to the passes fails this until the help
/// lists it.
#[test]
fn help_lists_the_repair_order_the_engine_runs() {
    let profile = include_str!("../src/profile.rs");
    let start = profile.find("PRELIMINARY_REPAIR_ORDER: [RuleId;").unwrap();
    let body = &profile[start..];
    let body = &body[body.find('[').unwrap() + 1..];
    let body = &body[body.find('[').unwrap() + 1..body.find("];").unwrap()];
    let mut engine: Vec<String> = body
        .split(',')
        .filter_map(|item| item.trim().strip_prefix("RuleId::"))
        .map(|constant| constant.to_ascii_lowercase().replace('_', "-"))
        .collect();
    engine.push("non-nfc".to_owned());
    let reference = text(&command().arg("--help").output().unwrap()).to_owned();
    let listed = reference
        .split("Repairs run in fixed core order: ")
        .nth(1)
        .unwrap();
    let listed: Vec<String> = listed[..listed.find('.').unwrap()]
        .split(',')
        .map(|id| id.split_whitespace().collect::<String>())
        .collect();
    assert_eq!(listed, engine);
}

#[test]
fn an_excerpt_escapes_the_characters_of_every_finding() {
    let detail = pipe(
        &["--policy", "label", "--detail", "-"],
        "Alice\np\u{0430}ypal\nBob".as_bytes(),
    );
    // The line break's excerpt shows the Cyrillic letter, another finding, escaped.
    assert!(
        text(&detail).contains("    p\\u{0430}ypal[[\\u{000A}]]\n"),
        "{}",
        shown(&detail)
    );
}

/// Every command that meets UTF-16 bytes without a byte-order mark gives one hint, for LE and BE
/// alike, and only that hint: the review of malformed input as much as a policy check.
#[test]
fn utf16_without_a_mark_gets_the_one_hint_from_every_command() {
    let le: &[u8] = b"H\0i\0 \0\xAC\x20\x0B\x20 \0x\0\n\0";
    let be: &[u8] = b"\xD8\x3D\xDE\x00\x00x\x20\x0B\x00z\x00\n";
    for (bytes, id) in [(le, "utf16le"), (be, "utf16be")] {
        let name = if id == "utf16le" { "LE" } else { "BE" };
        let hint = format!(
            "  looks like UTF-16{name} without a byte-order mark; check it with --encoding {id}\n"
        );
        for args in [&["-"][..], &["--policy", "prose", "-"]] {
            let report = text(&pipe(args, bytes)).to_owned();
            assert!(report.contains(&hint), "{args:?}: {report}");
            assert!(!report.contains("iconv"), "{args:?}: {report}");
        }
    }
}

/// A byte-order mark that contradicts --encoding is reported by every command that decodes the
/// input, and measure counts the input's own bytes apart from the decoded text's.
#[test]
fn a_mark_that_contradicts_the_encoding_is_reported_and_input_bytes_are_the_inputs() {
    let input: &[u8] = b"\xFF\xFEh\0i\0\n\0";
    let conflict = "  starts with a UTF-16LE byte-order mark (FF FE), not the --encoding utf16be \
                    one; check it with --encoding utf16le\n";
    for args in [
        &["--encoding", "utf16be", "-"][..],
        &["measure", "--encoding", "utf16be", "-"],
        &["anatomy", "--encoding", "utf16be", "-"],
        &["--policy", "prose", "--encoding", "utf16be", "-"],
    ] {
        let report = text(&pipe(args, input)).to_owned();
        assert!(report.contains(conflict), "{args:?}: {report}");
    }
    let measured = text(&pipe(&["measure", "--encoding", "utf16le", "-"], input)).to_owned();
    assert!(
        measured.contains("| input 8 bytes; decoded 6 UTF-8 bytes, 4 scalars,"),
        "{measured}"
    );
}

/// Standard input is a file's bytes: a leading U+FEFF is its signature, and the review says a
/// field would read it as an invisible character.
#[test]
fn a_signature_is_named_on_standard_input() {
    let review = text(&pipe(&["-"], b"\xEF\xBB\xBFhi\n")).to_owned();
    assert!(
        review.contains(
            "  standard input is read as a file: its leading U+FEFF is the file's signature, which \
             a field that takes pasted text reads as an invisible character\n"
        ),
        "{review}"
    );
}

/// A written text keeps the input's encoding form, in a policy check and in `clean` alike: its
/// encoding, and the signature the policy read as encoding, so a text the policy accepts
/// unchanged is written byte for byte as it was.
#[test]
fn a_written_text_keeps_the_input_encoding_and_signature() {
    let inputs: [(&str, &[u8]); 6] = [
        ("utf8", b"\xEF\xBB\xBFSum\n"),
        ("utf8", b"Sum\n"),
        ("utf16le", b"\xFF\xFES\0u\0m\0\n\0"),
        ("utf16le", b"S\0u\0m\0\n\0"),
        ("utf16be", b"\xFE\xFF\0S\0u\0m\0\n"),
        ("utf16be", b"\0S\0u\0m\0\n"),
    ];
    for (encoding, input) in inputs {
        for operation in [&[][..], &["clean"]] {
            let mut args = operation.to_vec();
            args.extend(["--policy", "source", "--encoding", encoding, "--write", "-"]);
            let output = pipe(&args, input);
            assert_eq!(output.status.code(), Some(0), "{args:?}");
            assert_eq!(output.stdout, input, "{args:?}");
            let report = String::from_utf8_lossy(&output.stderr);
            let wrote = format!("| wrote {} bytes to standard output\n", input.len());
            assert!(report.ends_with(&wrote), "{args:?}: {report}");
            if !operation.is_empty() {
                assert!(
                    report.contains("requirements met; the cleaning changes nothing"),
                    "{args:?}: {report}"
                );
            }
        }
    }
    // A cleaning changes the text and keeps the form; a CR LF ending is written in it too.
    let cleaned = pipe(
        &[
            "clean",
            "--policy",
            "source",
            "--encoding",
            "utf16le",
            "--remove",
            "U+200B",
            "--write",
            "-",
        ],
        b"\xFF\xFEa\0\x0B\x20b\0\n\0",
    );
    assert_eq!(cleaned.stdout, b"\xFF\xFEa\0b\0\n\0");
    let crlf = pipe(
        &[
            "--policy",
            "source",
            "--encoding",
            "utf16be",
            "--line-endings",
            "crlf",
            "--write",
            "-",
        ],
        b"\xFE\xFF\0S\0\n",
    );
    assert_eq!(crlf.stdout, b"\xFE\xFF\0S\0\r\0\n");
    // Under --bom text a leading U+FEFF is text, which clean --remove U+FEFF removes.
    let removed = pipe(
        &[
            "clean",
            "--policy",
            "source",
            "--bom",
            "text",
            "--encoding",
            "utf16le",
            "--remove",
            "U+FEFF",
            "--write",
            "-",
        ],
        b"\xFF\xFES\0\n\0",
    );
    assert_eq!(removed.stdout, b"S\0\n\0");
    // -o and --in-place write UTF-16 files as UTF-16, and leave one the policy accepts unchanged.
    let input = b"\xFF\xFEa\0\x0B\x20b\0\n\0";
    let dir = scratch("utf16-write", &[("in.txt", input)]);
    let file = dir.join("in.txt");
    let file = file.to_str().unwrap();
    let out = dir.join("out.txt");
    let out = out.to_str().unwrap();
    let written = command()
        .args(["clean", "--policy", "source", "--encoding", "utf16le"])
        .args(["--remove", "U+200B", "-o", out, file])
        .output()
        .unwrap();
    assert_eq!(written.status.code(), Some(0), "{written:?}");
    assert_eq!(std::fs::read(out).unwrap(), b"\xFF\xFEa\0b\0\n\0");
    // --in-place leaves a UTF-16 file the policy accepts unchanged. A build that cannot see a
    // file's other names, as on Windows, replaces no file and says so.
    let unchanged = command()
        .args([
            "--policy",
            "source",
            "--encoding",
            "utf16le",
            "--in-place",
            out,
        ])
        .output()
        .unwrap();
    if cfg!(unix) {
        assert!(
            text(&unchanged).ends_with("  unchanged: nothing to write\n"),
            "{}",
            shown(&unchanged)
        );
    } else {
        assert!(
            shown(&unchanged).contains("this build cannot see a file's other names"),
            "{}",
            shown(&unchanged)
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The output cap counts the bytes written: UTF-16 and a signature take more bytes than the
/// accepted text in UTF-8.
#[test]
fn the_output_cap_counts_the_bytes_written() {
    let input = b"\xFF\xFES\0u\0m\0\n\0";
    let args = |cap: &'static str| {
        [
            "--policy",
            "source",
            "--encoding",
            "utf16le",
            "--output-bytes",
            cap,
            "--write",
            "-",
        ]
    };
    let over = pipe(&args("9"), input);
    assert_eq!(over.status.code(), Some(3), "{over:?}");
    assert!(over.stdout.is_empty());
    let fits = pipe(&args("10"), input);
    assert_eq!(fits.status.code(), Some(0), "{fits:?}");
    assert_eq!(fits.stdout, input);
}

/// --input-bytes bounds the input alone: a cleaning that grows the text is bounded by the output
/// cap, which a preview can raise, and a stop names the cleaned text.
#[test]
fn a_cleaning_that_grows_the_text_is_bounded_by_the_output_cap() {
    let input = b"aaaaaaaaaaaaaaaaaaaa\n";
    let grow = |times: usize, extra: &[&str]| {
        let with = vec!["U+0061"; times].join("+");
        let replace = format!("U+0061={with}");
        let mut args = vec!["clean", "--policy", "prose", "--replace", &replace];
        args.extend(["--input-bytes", "30"]);
        args.extend(extra);
        args.push("-");
        pipe(&args, input)
    };
    let fits = grow(4, &[]);
    assert_eq!(fits.status.code(), Some(0), "{}", shown(&fits));
    let over = grow(7, &[]);
    assert_eq!(over.status.code(), Some(3));
    assert_eq!(
        text(&over),
        "<stdin>: prose: stopped: the cleaned text, or a text the check makes from it, is longer \
         than the 120-byte output cap; raise --output-bytes\n"
    );
    let raised = grow(7, &["--output-bytes", "200"]);
    assert_eq!(raised.status.code(), Some(0), "{}", shown(&raised));
}

/// A cap stop never states a false size: a file in /proc reports 0 bytes and is longer.
#[cfg(target_os = "linux")]
#[test]
fn a_size_within_the_cap_is_left_out_of_a_stop() {
    let output = command()
        .args(["--input-bytes", "100", "/proc/self/status"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        text(&output),
        "/proc/self/status: not evaluated: longer than the 100-byte input cap; to check it, raise \
         --input-bytes\n"
    );
}

/// A cut list says it is cut in every format, and every format fits the report cap; an error
/// message is cut alike in every format.
#[test]
fn cut_lists_say_so_and_every_format_fits_its_caps() {
    let input = format!("{}\n", "a\u{A0}".repeat(100));
    let json = Json::parse(
        &pipe(
            &["--policy", "label", "--format", "json", "-"],
            input.as_bytes(),
        )
        .stdout,
    );
    assert_eq!(json.field("repair_count").num(), 101);
    let accepted = json.field("accepted");
    assert_eq!(accepted.field("repairs").list().len(), 100);
    assert_eq!(accepted.field("repairs_truncated"), &Json::Bool(true));
    let escapes = "a\u{1B}b\n".repeat(65);
    for cap in ["1300", "1600", "2000"] {
        for format in ["text", "json", "github", "sarif"] {
            let output = pipe(
                &[
                    "--policy",
                    "prose",
                    "--report-bytes",
                    cap,
                    "--format",
                    format,
                    "-",
                ],
                escapes.as_bytes(),
            );
            assert!(
                output.stdout.len() <= cap.parse().unwrap(),
                "{format} at {cap}: {} bytes",
                output.stdout.len()
            );
        }
    }
    let long = "z".repeat(5000);
    for format in ["text", "github", "jsonl", "sarif"] {
        let output = command()
            .args(["--format", format, &long])
            .output()
            .unwrap();
        let bytes = output.stdout.len() + output.stderr.len();
        assert!(bytes < 2600, "{format}: {bytes} bytes");
    }
}

/// JSON and SARIF name each reason by the ID programs store, the library's: a rule's ID or a
/// `kind:member` ID; the text report keeps its display names.
#[test]
fn machine_formats_use_the_library_reason_ids() {
    let malformed: &[u8] = b"ab\xFFc\n";
    let json =
        Json::parse(&pipe(&["--policy", "prose", "--format", "json", "-"], malformed).stdout);
    let place = &json.field("places").field("items").list()[0];
    assert_eq!(
        place.field("rules").list()[0].text(),
        "invalid_encoding:invalid_utf8"
    );
    let sarif = text(&pipe(
        &["--policy", "prose", "--format", "sarif", "-"],
        malformed,
    ))
    .to_owned();
    assert!(
        sarif.contains("\"ruleId\":\"invalid_encoding:invalid_utf8\""),
        "{sarif}"
    );
    let long = pipe(
        &[
            "--policy",
            "label",
            "--limit",
            "scalars=..2",
            "--format",
            "json",
            "-",
        ],
        b"abcd",
    );
    let long = Json::parse(&long.stdout);
    let place = &long.field("places").field("items").list()[0];
    assert_eq!(place.field("rules").list()[0].text(), "limit:max");
    let human = text(&pipe(&["--policy", "prose", "-"], malformed)).to_owned();
    assert!(human.contains("error[encoding]"), "{human}");
}

/// Each target and review points to the command that covers what it does not: a paste with
/// nothing to flag whose review warns points to the review, and a malformed file with a raw C1
/// byte points to the terminal target, which says what the byte does.
#[test]
fn reports_point_to_the_command_that_covers_what_they_leave_out() {
    let tags = "ok \u{E0069}\u{E0067}\u{E006E}".as_bytes();
    let paste = text(&pipe(&["target", "terminal-paste", "-"], tags)).to_owned();
    assert!(
        paste.ends_with(
            "  terminal-paste checks what a paste does at a prompt, and the review warns about 1 \
             place in the text: run text-inspect -\n"
        ),
        "{paste}"
    );
    let c1 = text(&pipe(&["-"], b"ERR \x9B2K done\n")).to_owned();
    assert!(
        c1.contains(
            "  a raw byte from 0x80 to 0x9F, such as 0x9B here, is a C1 control to a terminal in \
             8-bit mode: run text-inspect target terminal-output -\n"
        ),
        "{c1}"
    );
}

/// A run of identical places side by side is one line to look at, with how many it holds, in
/// every format; the headline still counts every place. A batch lists what to act on last.
#[test]
fn runs_are_listed_once_and_a_batch_ends_with_what_to_act_on() {
    let input = "a\u{200B}\u{200B}b\n".as_bytes();
    let report = text(&pipe(&["--policy", "source", "-"], input)).to_owned();
    assert!(
        report.starts_with(
            "<stdin>: source: refused: 2 places\n  Review of the original input: 2 warnings \
             (run text-inspect -).\n<stdin>:1:2: error[invisibles]: U+200B \
             ZERO WIDTH SPACE (2 in a row)\n"
        ),
        "{report}"
    );
    let github = text(&pipe(
        &["--policy", "source", "--format", "github", "-"],
        input,
    ))
    .to_owned();
    assert_eq!(github.matches("::error ").count(), 1, "{github}");
}

/// Every write path refuses another name of its target, as --in-place does, and a directory by
/// name; a named pipe under --skip-binary is not read; facts prints its help wherever --help
/// stands; a usage error names the form that works; a checksum mismatch gives the checksum.
#[cfg(unix)]
#[test]
fn messages_name_the_form_that_works_and_writes_never_follow_a_link() {
    let dir = scratch(
        "names-and-links",
        &[("fix.txt", b"ok\n"), ("tgt.txt", b"OLD\n")],
    );
    std::os::unix::fs::symlink("tgt.txt", dir.join("lnk.txt")).unwrap();
    std::fs::hard_link(dir.join("tgt.txt"), dir.join("hl.txt")).unwrap();
    std::fs::create_dir(dir.join("nodir")).unwrap();
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();
    let stderr = |output: &Output| String::from_utf8_lossy(&output.stderr).into_owned();
    for (target, why) in [
        (
            "lnk.txt",
            "-o \"lnk.txt\" is a symbolic link, which writing would replace rather than follow",
        ),
        ("hl.txt", "-o \"hl.txt\" has 2 hard links"),
        ("nodir", "-o \"nodir\" is a directory"),
    ] {
        let output = run(&["--policy", "prose", "-o", target, "--overwrite", "fix.txt"]);
        assert_eq!(output.status.code(), Some(2), "{target}");
        assert!(
            stderr(&output).contains(why),
            "{target}: {}",
            stderr(&output)
        );
    }
    let directory = run(&["--policy", "prose", "-o", "nodir", "fix.txt"]);
    assert!(stderr(&directory).contains("-o \"nodir\" is a directory"));
    assert_eq!(std::fs::read(dir.join("tgt.txt")).unwrap(), b"OLD\n");
    let fifo = dir.join("ff");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .is_ok_and(|status| status.success())
    );
    // Nothing writes to the pipe: a run that read it would wait for ever.
    let skipped = run(&["--skip-binary", "ff"]);
    assert_eq!(skipped.status.code(), Some(0));
    assert_eq!(
        text(&skipped),
        "ff: not checked: not a regular file (a named pipe)\n"
    );
    let help = run(&["facts", "--bogus", "--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(
        text(&help).starts_with("Count what texts contain"),
        "{}",
        shown(&help)
    );
    let print = run(&["--print-policy-string", "prose"]);
    assert!(
        stderr(&print).contains("as text-inspect --print-policy-string --policy prose"),
        "{}",
        stderr(&print)
    );
    let pinned = text(&run(&["--print-policy-string", "--policy", "prose"]))
        .trim()
        .to_owned();
    let (body, real) = pinned.rsplit_once(':').unwrap();
    let bad = format!("{body}:0000000000000000");
    let mismatch = run(&["--policy-string", &bad, "fix.txt"]);
    assert!(
        stderr(&mismatch).contains(&format!("whose checksum is \"{real}\"")),
        "{}",
        stderr(&mismatch)
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A suggested command reads the input as the check did: it repeats --encoding, and for
/// standard input names the file --stdin-filename gave.
#[test]
fn a_suggested_command_repeats_the_input_options() {
    let utf16: &[u8] = b"H\0i\0 \0\x0B\x20x\0\n\0";
    let report = text(&pipe(
        &["--policy", "source", "--encoding", "utf16le", "-"],
        utf16,
    ))
    .to_owned();
    assert!(
        report.contains(
            "text-inspect clean --policy source --encoding utf16le --remove unexpected-invisibles -"
        ),
        "{report}"
    );
    let named = text(&pipe(
        &["--policy", "source", "--stdin-filename", "src/b.py", "-"],
        "x\u{202E}y\n".as_bytes(),
    ))
    .to_owned();
    assert!(
        named.contains("  to preview a cleaning: text-inspect clean --policy source --remove direction-controls src/b.py\n"),
        "{named}"
    );
    let json = Json::parse(&pipe(&["--format", "json", "-"], b"hi\n").stdout);
    assert_eq!(json.field("path").text(), "<stdin>");
}

#[test]
fn c1_controls_name_code_page_readings_and_manual_commands() {
    let input = "Syst\u{008A}me International d'Unit\u{0082}s\n";
    let review = text(&pipe(&["-"], input.as_bytes())).to_owned();
    assert!(review.contains("warning[c1-control]:"), "{review}");
    assert!(
        review.contains("U+0082 is U+201A SINGLE LOW-9 QUOTATION MARK in Windows-1252 and U+00E9 LATIN SMALL LETTER E WITH ACUTE in code page 850"),
        "{review}"
    );
    assert!(
        review.contains("U+008A is U+0160 LATIN CAPITAL LETTER S WITH CARON in Windows-1252 and U+00E8 LATIN SMALL LETTER E WITH GRAVE in code page 850"),
        "{review}"
    );
    let policy = text(&pipe(&["--policy", "prose", "-"], input.as_bytes())).to_owned();
    assert!(
        policy.contains(
            "text-inspect clean --policy prose --replace U+0082=U+201A --replace U+008A=U+0160 -"
        ),
        "{policy}"
    );
    assert!(
        policy.contains(
            "text-inspect clean --policy prose --replace U+0082=U+00E9 --replace U+008A=U+00E8 -"
        ),
        "{policy}"
    );
    let detail = text(&pipe(&["--detail", "-"], "a\u{008D}b\n".as_bytes())).to_owned();
    assert!(
        detail.contains("U+008D is unassigned in Windows-1252 and U+00EC LATIN SMALL LETTER I WITH GRAVE in code page 850"),
        "{detail}"
    );
}

#[test]
fn quiet_batch_text_omits_only_clean_inputs() {
    let dir = temp_file("quiet-batch");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("clean1.txt"), b"hello world\n").unwrap();
    std::fs::write(dir.join("clean2.txt"), b"plain text\n").unwrap();
    std::fs::write(dir.join("warn.txt"), "p\u{0430}ypal\n".as_bytes()).unwrap();
    std::fs::write(dir.join("ctrl.txt"), b"a\x03b\n").unwrap();
    std::fs::write(dir.join("bin.dat"), b"a\0b").unwrap();
    std::fs::write(dir.join("big.txt"), b"0123456789abcdef").unwrap();
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();

    // Single clear input still says it is clear.
    let single = text(&run(&["clean1.txt"])).to_owned();
    assert!(
        single.starts_with("clean1.txt: no inspection warnings\n"),
        "{single}"
    );

    // Multi-file all-clean batch prints only the summary line.
    let all_clean = run(&["clean1.txt", "clean2.txt"]);
    assert_eq!(all_clean.status.code(), Some(0));
    assert_eq!(text(&all_clean), "checked 2 inputs: 2 clear\n");

    // Mixed batch omits clean files, names attention, refused, skipped, not evaluated, and unreadable.
    let mixed = run(&[
        "--skip-binary",
        "--input-bytes",
        "12",
        "clean1.txt",
        "warn.txt",
        "ctrl.txt",
        "bin.dat",
        "big.txt",
        "missing.txt",
    ]);
    assert_eq!(mixed.status.code(), Some(2));
    let out = text(&mixed);
    assert!(!out.contains("clean1.txt"), "{out}");
    assert!(out.contains("warn.txt: review recommended:"), "{out}");
    assert!(out.contains("ctrl.txt: review recommended:"), "{out}");
    assert!(out.contains("bin.dat: not checked:"), "{out}");
    assert!(out.contains("big.txt: not evaluated:"), "{out}");
    let err = std::str::from_utf8(&mixed.stderr).unwrap();
    assert!(err.contains("missing.txt: cannot read"), "{err}");
    assert!(
        out.ends_with(
            "checked 6 inputs: 2 flagged, 1 unreadable, 1 not evaluated, 1 not checked, 1 clear\n"
        ),
        "{out}"
    );

    // Passing policy input that triggers a review note is still named.
    let policy_note = text(&run(&["--policy", "prose", "clean1.txt", "warn.txt"])).to_owned();
    assert!(!policy_note.contains("clean1.txt"), "{policy_note}");
    assert!(
        policy_note.contains("warn.txt: prose: requirements met; the review warns about 1 place"),
        "{policy_note}"
    );

    // measure still prints every input.
    let measured = text(&run(&["measure", "clean1.txt", "clean2.txt"])).to_owned();
    assert!(
        measured.contains("clean1.txt: measure: valid UTF-8"),
        "{measured}"
    );
    assert!(
        measured.contains("clean2.txt: measure: valid UTF-8"),
        "{measured}"
    );

    // JSON, JSONL, GitHub and SARIF remain unchanged (clean inputs still present).
    let json = text(&run(&["--format", "json", "clean1.txt", "clean2.txt"])).to_owned();
    assert!(
        json.contains("\"path\":\"clean1.txt\"") && json.contains("\"path\":\"clean2.txt\""),
        "{json}"
    );
    let jsonl = text(&run(&["--format", "jsonl", "clean1.txt", "clean2.txt"])).to_owned();
    assert!(
        jsonl.contains("\"path\":\"clean1.txt\"") && jsonl.contains("\"path\":\"clean2.txt\""),
        "{jsonl}"
    );
    let github = text(&run(&["--format", "github", "clean1.txt", "warn.txt"])).to_owned();
    assert!(
        github
            .contains("checked 2 inputs (1 annotation): 1 flagged, 1 clear\n- flagged: `warn.txt`"),
        "{github}"
    );
    let sarif = text(&run(&["--format", "sarif", "clean1.txt", "warn.txt"])).to_owned();
    assert!(sarif.contains("\"uri\":\"warn.txt\""), "{sarif}");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn replacement_character_warns_with_recovery_advice() {
    let report = text(&pipe(&["-"], "caf\u{FFFD}\n".as_bytes())).to_owned();
    assert!(
        report.contains("warning[replacement-character]: U+FFFD REPLACEMENT CHARACTER"),
        "{report}"
    );
    assert!(report.contains("original character is lost"), "{report}");
}

#[test]
fn refuse_hidden_deletions_keeps_substitutions_and_refuses_invisibles() {
    let prose_pin = text(&pipe(
        &[
            "--print-policy-string",
            "--policy",
            "prose",
            "--refuse-hidden-deletions",
        ],
        b"",
    ))
    .trim()
    .to_owned();
    assert!(prose_pin.starts_with("tp1:"), "{prose_pin}");
    assert!(prose_pin.contains("paste-debris@1=reject"), "{prose_pin}");
    assert!(prose_pin.contains("non-nfc@1=repair"), "{prose_pin}");
    assert!(prose_pin.contains("cr@1=repair"), "{prose_pin}");
    assert!(
        prose_pin.contains("line-end-whitespace@1=repair"),
        "{prose_pin}"
    );

    // Refuses a zero-width space that prose normally repairs, while still normalizing NFC.
    let zwsp = pipe(
        &["--policy", "prose", "--refuse-hidden-deletions", "-"],
        "Jo\u{200B}hn\n".as_bytes(),
    );
    assert_eq!(zwsp.status.code(), Some(1), "{}", text(&zwsp));
    assert!(text(&zwsp).contains("paste-debris"), "{}", text(&zwsp));

    let nfc_ok = pipe(
        &["--policy", "prose", "--refuse-hidden-deletions", "-"],
        "e\u{0301}\n".as_bytes(),
    );
    assert_eq!(nfc_ok.status.code(), Some(0), "{}", text(&nfc_ok));

    // Under label, thin space in a section number passes (repaired by space-variants),
    // while a soft hyphen is refused (soft-hyphens).
    let section = pipe(
        &["--policy", "label", "--refuse-hidden-deletions", "-"],
        "12\u{2009}b\u{00A7}".as_bytes(),
    );
    assert_eq!(section.status.code(), Some(0), "{}", text(&section));
    assert!(
        text(&section).contains("space-variants"),
        "{}",
        text(&section)
    );

    let shy = pipe(
        &["--policy", "label", "--refuse-hidden-deletions", "-"],
        "hand\u{00AD}book".as_bytes(),
    );
    assert_eq!(shy.status.code(), Some(1), "{}", text(&shy));
    assert!(text(&shy).contains("soft-hyphens"), "{}", text(&shy));

    // Explicit --repair after --refuse-hidden-deletions re-enables that single repair.
    let shy_ok = pipe(
        &[
            "--policy",
            "label",
            "--refuse-hidden-deletions",
            "--repair",
            "soft-hyphens",
            "-",
        ],
        "hand\u{00AD}book".as_bytes(),
    );
    assert_eq!(shy_ok.status.code(), Some(0), "{}", text(&shy_ok));

    // Old option name is removed with no alias.
    let old = pipe(&["--policy", "prose", "--reject-repairs", "-"], b"ok\n");
    assert_eq!(old.status.code(), Some(2), "{}", text(&old));
}

#[test]
fn policy_pass_and_refusal_carry_review_note_with_reasons_in_json_jsonl_and_sarif() {
    let dir = scratch(
        "review-note-formats",
        &[
            ("warn.txt", "p\u{0430}ypal \u{FFFD}\n".as_bytes()),
            ("refuse.txt", "a\u{202E}b \u{FFFD}\n".as_bytes()),
            ("refuse_clean.txt", b"a\nb\n"),
            ("bad.txt", b"a\xffb"),
            ("clean.txt", b"plain text\n"),
        ],
    );

    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();

    // Passing file with review warnings carries review_note with reason counts in JSON, JSONL and SARIF.
    let json_warn = run(&["--policy", "source", "--format", "json", "warn.txt"]);
    assert_eq!(json_warn.status.code(), Some(0), "{}", text(&json_warn));
    let doc = Json::parse(&json_warn.stdout);
    assert_eq!(doc.field("outcome").text(), "pass");
    let note = doc.field("review_note");
    assert_eq!(note.field("warnings").num(), 2);
    assert_eq!(
        note.field("reasons")
            .field("review:mixed-script-word")
            .num(),
        1
    );
    assert_eq!(
        note.field("reasons")
            .field("review:replacement-character")
            .num(),
        1
    );
    assert!(note.field("command").text().contains("warn.txt"));
    assert!(!text(&json_warn).contains("\"review\":"));

    let jsonl_warn = run(&["--policy", "source", "--format", "jsonl", "warn.txt"]);
    assert_eq!(jsonl_warn.status.code(), Some(0), "{}", text(&jsonl_warn));
    let line = Json::parse(jsonl_warn.stdout.trim_ascii());
    assert_eq!(line.field("outcome").text(), "pass");
    let line_note = line.field("review_note");
    assert_eq!(line_note.field("warnings").num(), 2);
    assert_eq!(
        line_note
            .field("reasons")
            .field("review:replacement-character")
            .num(),
        1
    );

    let sarif_warn = run(&["--policy", "source", "--format", "sarif", "warn.txt"]);
    assert_eq!(sarif_warn.status.code(), Some(0), "{}", text(&sarif_warn));
    let sarif_doc = Json::parse(&sarif_warn.stdout);
    let sarif_res = &sarif_doc.field("runs").list()[0].field("results").list()[0];
    assert_eq!(sarif_res.field("ruleId").text(), "review-warnings");
    assert_eq!(sarif_res.field("level").text(), "note");
    assert!(
        sarif_res.field("message").field("text").text().contains(
            "the review warns about 2 places (mixed-script-word: 1, replacement-character: 1; \
                 run text-inspect warn.txt)"
        ),
        "{}",
        text(&sarif_warn)
    );
    assert_eq!(sarif_res.field("properties").field("warnings").num(), 2);
    assert_eq!(
        sarif_res
            .field("properties")
            .field("reasons")
            .field("review:mixed-script-word")
            .num(),
        1
    );
    assert_eq!(
        sarif_res
            .field("properties")
            .field("reasons")
            .field("review:replacement-character")
            .num(),
        1
    );
    assert!(text(&sarif_warn).contains("\"id\":\"review-warnings\""));

    // Refused file (non-ingress) also carries review_note in JSON, JSONL and SARIF, exposing U+FFFD.
    let json_ref = run(&["--policy", "source", "--format", "json", "refuse.txt"]);
    assert_eq!(json_ref.status.code(), Some(1), "{}", text(&json_ref));
    let ref_doc = Json::parse(&json_ref.stdout);
    assert_eq!(ref_doc.field("outcome").text(), "refuse");
    let ref_note = ref_doc.field("review_note");
    assert_eq!(ref_note.field("warnings").num(), 2);
    assert_eq!(
        ref_note
            .field("reasons")
            .field("review:direction-override")
            .num(),
        1
    );
    assert_eq!(
        ref_note
            .field("reasons")
            .field("review:replacement-character")
            .num(),
        1
    );
    assert!(ref_note.field("command").text().contains("refuse.txt"));

    let jsonl_ref = run(&["--policy", "source", "--format", "jsonl", "refuse.txt"]);
    assert_eq!(jsonl_ref.status.code(), Some(1), "{}", text(&jsonl_ref));
    let ref_line = Json::parse(jsonl_ref.stdout.trim_ascii());
    assert_eq!(ref_line.field("outcome").text(), "refuse");
    assert_eq!(
        ref_line
            .field("review_note")
            .field("reasons")
            .field("review:replacement-character")
            .num(),
        1
    );

    let sarif_ref = run(&["--policy", "source", "--format", "sarif", "refuse.txt"]);
    assert_eq!(sarif_ref.status.code(), Some(1), "{}", text(&sarif_ref));
    let sarif_ref_doc = Json::parse(&sarif_ref.stdout);
    let sarif_ref_results = sarif_ref_doc.field("runs").list()[0]
        .field("results")
        .list();
    let Some(note_res) = sarif_ref_results
        .iter()
        .find(|r| r.field("ruleId").text() == "review-warnings")
    else {
        panic!(
            "SARIF refusal should contain review-warnings note: {}",
            text(&sarif_ref)
        );
    };
    assert_eq!(note_res.field("level").text(), "note");
    assert_eq!(
        note_res
            .field("properties")
            .field("reasons")
            .field("review:replacement-character")
            .num(),
        1
    );
    assert_eq!(
        note_res
            .field("properties")
            .field("reasons")
            .field("review:direction-override")
            .num(),
        1
    );

    // Refusal with no review warnings omits review_note and review-warnings.
    let json_ref_clean = run(&["--policy", "label", "--format", "json", "refuse_clean.txt"]);
    assert_eq!(
        json_ref_clean.status.code(),
        Some(1),
        "{}",
        text(&json_ref_clean)
    );
    assert!(!text(&json_ref_clean).contains("review_note"));

    // Ingress refusal (invalid UTF-8) omits review_note.
    let json_bad = run(&["--policy", "source", "--format", "json", "bad.txt"]);
    assert_eq!(json_bad.status.code(), Some(1), "{}", text(&json_bad));
    assert!(!text(&json_bad).contains("review_note"));

    // Clean passing file omits review_note and SARIF result.
    let json_clean = run(&["--policy", "source", "--format", "json", "clean.txt"]);
    assert_eq!(json_clean.status.code(), Some(0), "{}", text(&json_clean));
    assert!(!text(&json_clean).contains("review_note"));
    let sarif_clean = run(&["--policy", "source", "--format", "sarif", "clean.txt"]);
    assert_eq!(sarif_clean.status.code(), Some(0), "{}", text(&sarif_clean));
    assert!(!text(&sarif_clean).contains("review-warnings"));

    // Unfinished review (--storage-bytes 0) reports review_note.unfinished.
    let json_unfin = run(&[
        "--policy",
        "source",
        "--storage-bytes",
        "0",
        "--format",
        "json",
        "warn.txt",
    ]);
    assert_eq!(json_unfin.status.code(), Some(0), "{}", text(&json_unfin));
    let unfin_doc = Json::parse(&json_unfin.stdout);
    assert_eq!(unfin_doc.field("outcome").text(), "pass");
    assert!(
        !unfin_doc
            .field("review_note")
            .field("unfinished")
            .text()
            .is_empty()
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn archival_audit_policy_pin_refuses_shy_and_mixed_script_eu_and_passes_finnish() {
    const PIN: &str = "tp1:u18.0r1:latin-text@1:\
        controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,\
        direction-embeddings@1=reject,direction-isolates@1=reject,direction-marks@1=reject,\
        direction-overrides@1=reject,excessive-marks@1=reject,ideographic-space@1=reject,\
        invisibles@1=reject,line-end-whitespace@1=repair,mixed-script-words@1=reject,\
        non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,\
        paste-debris@1=reject,private-use@1=reject,replacement-characters@1=reject,\
        soft-hyphens@1=reject,tag-payloads@1=reject,unassigned@1=reject,\
        word-joiners@1=reject:2f4d6c4eeb74a2d4";

    let printed = text(&pipe(
        &[
            "--print-policy-string",
            "--policy",
            "prose",
            "--refuse-hidden-deletions",
            "--reject",
            "soft-hyphens",
            "--reject",
            "direction-marks",
            "--reject",
            "word-joiners",
            "--reject",
            "mixed-script-words",
            "--allow",
            "latin-text",
        ],
        b"",
    ))
    .trim()
    .to_owned();
    assert_eq!(printed, PIN);

    let shy = pipe(
        &["--policy-string", PIN, "-"],
        "hand\u{00AD}book\n".as_bytes(),
    );
    assert_eq!(shy.status.code(), Some(1), "{}", text(&shy));
    assert!(text(&shy).contains("soft-hyphens"), "{}", text(&shy));

    let eu = pipe(&["--policy-string", PIN, "-"], "\u{0415}U\n".as_bytes());
    assert_eq!(eu.status.code(), Some(1), "{}", text(&eu));
    assert!(text(&eu).contains("repertoire"), "{}", text(&eu));
    assert!(text(&eu).contains("mixed-script-words"), "{}", text(&eu));

    let finnish = pipe(
        &["--policy-string", PIN, "-"],
        "12\u{2009}b \u{00A7}: Hyv\u{00E4}ksytty p\u{00E4}\u{00E4}t\u{00F6}s.\n".as_bytes(),
    );
    assert_eq!(finnish.status.code(), Some(0), "{}", text(&finnish));
    assert!(
        text(&finnish).contains("requirements met"),
        "{}",
        text(&finnish)
    );
}

#[test]
fn skip_binary_probes_first_8000_bytes_for_nul() {
    let mut nul_at_7999 = vec![b'a'; 8_000];
    nul_at_7999[7_999] = 0;
    let mut nul_at_8000 = vec![b'a'; 8_001];
    nul_at_8000[8_000] = 0;
    let mut big_nul = vec![b'a'; 20_000];
    big_nul[0] = 0;
    // UTF-16LE BOM + "hi" has NUL bytes in the first 8,000 bytes, and so does UTF-16BE without
    // a byte-order mark holding U+202E.
    let utf16le: &[u8] = &[0xFF, 0xFE, b'h', 0, b'i', 0];
    let utf16be: Vec<u8> = "int x; // a\u{202E}b\n"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    // A TrueType font's first bytes read as UTF-16BE, and so do ASCII letters beside NUL bytes
    // with one unit of two NUL bytes; each decodes to U+0000, which no text holds.
    let mut font: Vec<u8> = vec![0, 1, 0, 0, 0, 0x0D, 0, 0x80, 0, 3, 0, b'P'];
    font.extend(b"GDEF".iter().flat_map(|&b| [0, b]));
    let nul16: Vec<u8> = "header\0body\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let dir = scratch(
        "skip-binary-8000",
        &[
            ("nul7999.bin", &nul_at_7999),
            ("nul8000.txt", &nul_at_8000),
            ("big_nul.bin", &big_nul),
            ("utf16le.txt", utf16le),
            ("utf16be.c", &utf16be),
            ("font.ttf", &font),
            ("nul16.bin", &nul16),
        ],
    );
    std::fs::create_dir(dir.join("sub")).unwrap();
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();

    // NUL at byte 7,999 (the 8,000th byte) is skipped.
    let r7999 = run(&[
        "--skip-binary",
        "--policy",
        "source",
        "--format",
        "json",
        "nul7999.bin",
    ]);
    assert_eq!(r7999.status.code(), Some(0), "{}", text(&r7999));
    let j7999 = Json::parse(&r7999.stdout);
    assert_eq!(j7999.field("outcome").text(), "skipped");
    assert!(
        j7999
            .field("skipped")
            .text()
            .contains("a NUL byte at byte 7999")
    );

    // NUL at byte 8,000 (the 8,001st byte) is NOT skipped; source refuses U+0000.
    let r8000 = run(&[
        "--skip-binary",
        "--policy",
        "source",
        "--format",
        "json",
        "nul8000.txt",
    ]);
    assert_eq!(r8000.status.code(), Some(1), "{}", text(&r8000));
    let j8000 = Json::parse(&r8000.stdout);
    assert_eq!(j8000.field("outcome").text(), "refuse");
    assert!(text(&r8000).contains("source-controls"), "{}", text(&r8000));

    // A file larger than --input-bytes with NUL at byte 0 is skipped without reading the rest.
    let rbig = run(&[
        "--skip-binary",
        "--policy",
        "source",
        "--input-bytes",
        "100",
        "--format",
        "json",
        "big_nul.bin",
    ]);
    assert_eq!(rbig.status.code(), Some(0), "{}", text(&rbig));
    assert_eq!(Json::parse(&rbig.stdout).field("outcome").text(), "skipped");

    // UTF-16 with NUL in the first 8,000 bytes is checked in that encoding, from its
    // byte-order mark or from NUL bytes beside ASCII characters, not skipped.
    let ru16 = run(&[
        "--skip-binary",
        "--policy",
        "source",
        "--format",
        "json",
        "utf16le.txt",
    ]);
    assert_eq!(ru16.status.code(), Some(0), "{}", text(&ru16));
    assert_eq!(Json::parse(&ru16.stdout).field("outcome").text(), "pass");
    let ru16 = run(&["--skip-binary", "--policy", "source", "utf16be.c"]);
    assert_eq!(ru16.status.code(), Some(1), "{}", text(&ru16));
    assert!(
        text(&ru16).contains("utf16be.c:1:12: error[direction-overrides]: U+202E")
            && text(&ru16).contains("text-inspect clean --policy source --encoding utf16be"),
        "{}",
        text(&ru16)
    );
    // A program reading standard input gets the same probe, as the commit hook does.
    let piped = command()
        .current_dir(&dir)
        .args([
            "--skip-binary",
            "--policy",
            "source",
            "--stdin-filename",
            "u.c",
            "-",
        ])
        .stdin(std::fs::File::open(dir.join("utf16be.c")).unwrap())
        .output()
        .unwrap();
    assert_eq!(piped.status.code(), Some(1), "{}", text(&piped));
    // Binary data whose first bytes look like UTF-16 is skipped, with no UTF-16 hint.
    for (name, at) in [("font.ttf", 0), ("nul16.bin", 1)] {
        let out = run(&[
            "--skip-binary",
            "--policy",
            "source",
            "--format",
            "json",
            name,
        ]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out));
        assert_eq!(
            Json::parse(&out.stdout).field("skipped").text(),
            format!("not text (a NUL byte at byte {at})")
        );
    }

    // Non-regular entry (directory) stays skipped.
    let rdir = run(&[
        "--skip-binary",
        "--policy",
        "source",
        "--format",
        "json",
        "sub",
    ]);
    assert_eq!(rdir.status.code(), Some(0), "{}", text(&rdir));
    assert_eq!(Json::parse(&rdir.stdout).field("outcome").text(), "skipped");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cli_allow_accepts_scalar_spans_warns_and_never_overrides_rules() {
    // Clean addition (U+2212) passes without warnings and prints in policy string.
    let out = pipe(
        &[
            "--policy",
            "prose",
            "--allow",
            "latin-text",
            "--allow",
            "u2212",
        ],
        "\u{2212}1".as_bytes(),
    );
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    assert!(out.stderr.is_empty(), "{}", shown(&out));

    let printed = pipe(
        &[
            "--policy",
            "prose",
            "--allow",
            "latin-text",
            "--allow",
            "u2212",
            "--allow",
            "u00b3",
            "--allow",
            "u00b2",
            "--print-policy-string",
        ],
        b"",
    );
    assert_eq!(printed.status.code(), Some(0), "{}", shown(&printed));
    assert!(
        text(&printed).contains(":latin-text@1+u00b2..u00b3+u2212:"),
        "{}",
        shown(&printed)
    );
    let printed_err = String::from_utf8_lossy(&printed.stderr);
    assert!(
        printed_err.contains("warning:") && printed_err.contains("compatibility decomposition"),
        "{}",
        shown(&printed)
    );

    // Foreign-script letter warning for Greek mu (U+03BC).
    let greek_mu = pipe(
        &[
            "--policy",
            "prose",
            "--allow",
            "latin-text",
            "--allow",
            "u03bc",
        ],
        "10 \u{03BC}m".as_bytes(),
    );
    assert_eq!(greek_mu.status.code(), Some(0), "{}", shown(&greek_mu));
    let mu_err = String::from_utf8_lossy(&greek_mu.stderr);
    assert!(
        mu_err.contains("warning:") && mu_err.contains("script outside the selected packs"),
        "{}",
        shown(&greek_mu)
    );

    // Compatibility decomposition warning for U+00B2..U+00B3, passing under prose.
    let sup = pipe(
        &[
            "--policy",
            "prose",
            "--allow",
            "latin-text",
            "--allow",
            "u00b2..u00b3",
        ],
        "x\u{00B2}".as_bytes(),
    );
    assert_eq!(sup.status.code(), Some(0), "{}", shown(&sup));
    let sup_err = String::from_utf8_lossy(&sup.stderr);
    assert!(
        sup_err.contains("warning:") && sup_err.contains("compatibility decomposition"),
        "{}",
        shown(&sup)
    );

    // Orthogonality: adding U+212B (NFC_QC=No) is refused as ineligible.
    let bad = pipe(
        &[
            "--policy",
            "prose",
            "--allow",
            "latin-text",
            "--allow",
            "u212b",
        ],
        b"x",
    );
    assert_eq!(bad.status.code(), Some(2), "{}", shown(&bad));

    // Orthogonality: adding U+1D400 (MATHEMATICAL BOLD CAPITAL A) under label (which rejects
    // styled-alphanumerics) still refuses it via styled-alphanumerics.
    let ortho = pipe(
        &[
            "--policy",
            "label",
            "--allow",
            "latin-text",
            "--allow",
            "u1d400",
            "--format=json",
        ],
        "\u{1D400}".as_bytes(),
    );
    assert_eq!(ortho.status.code(), Some(1), "{}", shown(&ortho));
    let report = Json::parse(&ortho.stdout);
    let rules = counted_rules(&report);
    assert!(
        rules.contains(&"styled-alphanumerics@1"),
        "{}",
        shown(&ortho)
    );
}

#[test]
fn inspect_summarizes_repetitive_layout_conventions_across_formats() {
    let mut html = String::from("<!DOCTYPE HTML>\n<html>\n\t<body>\n\t\t<table>\n");
    for i in 1..=12 {
        html.push_str(&format!("\t\t\t<tr><td>k{i}</td>\t<td>v{i}</td></tr>\n"));
    }
    html.push_str("\t\t\t<tr><td>solo</td></tr>\n\t\t</table>\n\t</body>\n</html>\n");
    let crlf_uniform = "k = v\r\n".repeat(12);
    let mut crlf_mixed = "k = v\r\n".repeat(10);
    crlf_mixed.push_str("bare\n");
    let mut crlf_ranges = String::new();
    for i in 1..=25 {
        crlf_ranges.push_str(&format!("k = {i}"));
        if i == 3 || (7..=9).contains(&i) {
            crlf_ranges.push('\n');
        } else {
            crlf_ranges.push_str("\r\n");
        }
    }
    let mut crlf_trunc = String::new();
    for i in 1..=60 {
        crlf_trunc.push_str(&format!("k = {i}"));
        if matches!(i, 1 | 3 | 5 | 7 | 9 | 11 | 13 | 15 | 16 | 17 | 19) {
            crlf_trunc.push('\n');
        } else {
            crlf_trunc.push_str("\r\n");
        }
    }
    let mut tsv = String::from("# header\n");
    tsv.push_str(&"en\tCODE\tvalue\n".repeat(12));
    let mut py = String::from("MAP = {\n");
    py.push_str(&"    'k':  1,  # ok\n".repeat(12));
    py.push_str("}\n");

    let dir = scratch(
        "layout-conventions",
        &[
            ("page.html", html.as_bytes()),
            ("win-uniform.ini", crlf_uniform.as_bytes()),
            ("win-mixed.ini", crlf_mixed.as_bytes()),
            ("win-ranges.ini", crlf_ranges.as_bytes()),
            ("win-trunc.ini", crlf_trunc.as_bytes()),
            ("data.tsv", tsv.as_bytes()),
            ("aligned.py", py.as_bytes()),
        ],
    );
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();

    // Text outputs on all four shapes.
    let win_u = text(&run(&["win-uniform.ini"])).to_owned();
    assert!(
        win_u.contains("Layout: CRLF line endings throughout (12 lines)"),
        "{win_u}"
    );
    let win_m = text(&run(&["win-mixed.ini"])).to_owned();
    assert!(
        win_m.contains("Layout: CRLF line endings (10 of 11 lines)"),
        "{win_m}"
    );
    assert!(win_m.contains("1 LF line ending on line 11"), "{win_m}");
    let win_m_det = text(&run(&["--detail", "win-mixed.ini"])).to_owned();
    assert!(
        win_m_det.contains("win-mixed.ini:11: note[line-ending]: LF line ending"),
        "{win_m_det}"
    );

    let win_r = text(&run(&["win-ranges.ini"])).to_owned();
    assert!(
        win_r.contains("4 LF line endings on lines 3, 7-9"),
        "{win_r}"
    );
    let win_r_det = text(&run(&["--detail", "win-ranges.ini"])).to_owned();
    assert!(
        win_r_det.contains("win-ranges.ini:3: note[line-ending]: LF line ending"),
        "{win_r_det}"
    );
    assert!(
        win_r_det.contains("win-ranges.ini:7-9: note[line-ending]: LF line endings"),
        "{win_r_det}"
    );

    let win_t = text(&run(&["win-trunc.ini"])).to_owned();
    assert!(
        win_t.contains("11 LF line endings (first 10 on lines 1, 3, 5, 7, 9, 11, 13, 15-17)"),
        "{win_t}"
    );

    let tsv_out = text(&run(&["data.tsv"])).to_owned();
    assert!(
        tsv_out.contains("Layout: Structural tabs (12 of 13 lines, 24 tab runs)"),
        "{tsv_out}"
    );
    assert!(tsv_out.contains("1 line without tabs: line 1"), "{tsv_out}");

    let html_out = text(&run(&["page.html"])).to_owned();
    assert!(
        html_out.contains("Layout: Structural tabs (12 of 20 lines, 12 tab runs)"),
        "{html_out}"
    );

    let py_out = text(&run(&["aligned.py"])).to_owned();
    assert!(
        py_out.contains("Layout: Repeated spaces on most lines (12 of 14 lines, 24 runs)"),
        "{py_out}"
    );

    // JSON, JSONL, SARIF, GitHub keep exact counts and line-range layout_conventions.
    let j = Json::parse(&run(&["--format", "json", "win-ranges.ini"]).stdout);
    let rev = j.field("review");
    assert_eq!(rev.field("locations").field("total").num(), 21);
    let lc = &rev.field("layout_conventions").list()[0];
    assert_eq!(lc.field("kind").text(), "crlf-line-endings");
    assert_eq!(lc.field("matching_lines").num(), 21);
    assert_eq!(lc.field("total_lines").num(), 25);
    assert_eq!(lc.field("uniform"), &Json::Bool(false));
    assert_eq!(lc.field("departures").field("total").num(), 4);
    assert_eq!(
        lc.field("departures").field("truncated"),
        &Json::Bool(false)
    );
    let dep_items = lc.field("departures").field("items").list();
    assert_eq!(dep_items[0].field("start_line").num(), 3);
    assert_eq!(dep_items[0].field("end_line").num(), 3);
    assert_eq!(dep_items[1].field("start_line").num(), 7);
    assert_eq!(dep_items[1].field("end_line").num(), 9);

    let jl = Json::parse(run(&["--format", "jsonl", "data.tsv"]).stdout.trim_ascii());
    assert_eq!(
        jl.field("review").field("layout_conventions").list()[0]
            .field("kind")
            .text(),
        "structural-tabs"
    );

    let sarif = Json::parse(&run(&["--format", "sarif", "win-ranges.ini"]).stdout);
    let results = sarif.field("runs").list()[0].field("results").list();
    assert_eq!(results.len(), 3, "{results:?}");
    assert_eq!(results[0].field("ruleId").text(), "review:line-ending");
    assert_eq!(
        results[0].field("properties").field("summarized"),
        &Json::Bool(true)
    );
    let reg1 = results[1].field("locations").list()[0]
        .field("physicalLocation")
        .field("region");
    assert_eq!(reg1.field("startLine").num(), 3);
    assert!(reg1.get("startColumn").is_none(), "{reg1:?}");
    let reg2 = results[2].field("locations").list()[0]
        .field("physicalLocation")
        .field("region");
    assert_eq!(reg2.field("startLine").num(), 7);
    assert_eq!(reg2.field("endLine").num(), 9);
    assert!(reg2.get("startColumn").is_none(), "{reg2:?}");

    let gh = text(&run(&["--format", "github", "win-ranges.ini"])).to_owned();
    assert!(gh.contains(",line=3,title=line-ending::"), "{gh}");
    assert!(gh.contains(",line=7,endLine=9,title=line-ending::"), "{gh}");
    assert!(!gh.contains(",col="), "{gh}");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn refusal_text_output_adds_separate_review_line_after_causal_headline() {
    let mut big_refuse = "plain text line.\n".repeat(4500);
    big_refuse.push_str("a\u{202E}b \u{FFFD}\n");
    assert!(big_refuse.len() > 65_536);

    let dir = scratch(
        "refusal-review-line",
        &[
            ("one.txt", "a\u{202E}b\n".as_bytes()),
            ("two.txt", "a\u{202E}b \u{FFFD}\n".as_bytes()),
            ("clean_ref.txt", b"a\nb\n"),
            ("bad.txt", b"a\xffb"),
            ("big.txt", big_refuse.as_bytes()),
        ],
    );
    let run = |args: &[&str]| command().current_dir(&dir).args(args).output().unwrap();

    // 1 warning: causal headline unchanged on line 1, separate line 2.
    let one = run(&["--policy", "source", "one.txt"]);
    assert_eq!(one.status.code(), Some(1), "{}", text(&one));
    let one_lines: Vec<&str> = text(&one).lines().collect();
    assert_eq!(one_lines[0], "one.txt: source: refused: 1 place");
    assert_eq!(
        one_lines[1],
        "  Review of the original input: 1 warning (run text-inspect one.txt)."
    );
    assert!(!one_lines[1].to_lowercase().contains("violation"));

    // 2 warnings including orthogonal U+FFFD.
    let two = run(&["--policy", "source", "two.txt"]);
    assert_eq!(two.status.code(), Some(1), "{}", text(&two));
    let two_lines: Vec<&str> = text(&two).lines().collect();
    assert_eq!(two_lines[0], "two.txt: source: refused: 1 place");
    assert_eq!(
        two_lines[1],
        "  Review of the original input: 2 warnings (run text-inspect two.txt)."
    );

    // 0 review warnings: no review line.
    let clean_ref = run(&["--policy", "label", "clean_ref.txt"]);
    assert_eq!(clean_ref.status.code(), Some(1), "{}", text(&clean_ref));
    assert!(!text(&clean_ref).contains("Review of the original input"));

    // Ingress refusal: no review line.
    let bad = run(&["--policy", "source", "bad.txt"]);
    assert_eq!(bad.status.code(), Some(1), "{}", text(&bad));
    assert!(!text(&bad).contains("Review of the original input"));

    // Unfinished review (--storage-bytes 0).
    let unfin = run(&["--policy", "source", "--storage-bytes", "0", "two.txt"]);
    let unfin_out = text(&unfin);
    assert!(
        unfin_out.contains("  Review of the original input did not finish:"),
        "{unfin_out}"
    );

    // Streamed refusal (> 64 KiB) from file.
    let big_file = run(&["--policy", "source", "big.txt"]);
    assert_eq!(big_file.status.code(), Some(1), "{}", text(&big_file));
    let big_lines: Vec<&str> = text(&big_file).lines().collect();
    assert_eq!(
        big_lines[1],
        "  Review of the original input: 2 warnings (run text-inspect big.txt)."
    );

    // Streamed refusal (> 64 KiB) from stdin.
    let big_stdin = pipe(&["--policy", "source", "-"], big_refuse.as_bytes());
    assert_eq!(big_stdin.status.code(), Some(1), "{}", text(&big_stdin));
    let stdin_lines: Vec<&str> = text(&big_stdin).lines().collect();
    assert!(
        stdin_lines[1].starts_with("  Review of the original input: 2 warnings (run text-inspect "),
        "{}",
        text(&big_stdin)
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn naming_1b_floating_inputs_exact_outputs_edition_resolution_sarif_and_bom_strip() {
    // 1. Typed flags accept both bare family names and explicit @1, and refuse unavailable @2.
    for args in [
        &["--policy", "prose", "--print-policy-string"][..],
        &["--policy", "prose@1", "--print-policy-string"][..],
    ] {
        let out = command().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", text(&out));
        assert!(text(&out).starts_with("tp1:u18.0r1:any:"), "{args:?}");
    }
    let bare_out = command()
        .args([
            "--policy",
            "prose",
            "--allow",
            "latin-text",
            "--reject",
            "emoji",
            "--repair",
            "cr",
            "--print-policy-string",
        ])
        .output()
        .unwrap();
    let exact_out = command()
        .args([
            "--policy",
            "prose@1",
            "--allow",
            "latin-text@1",
            "--reject",
            "emoji@1",
            "--repair",
            "cr@1",
            "--print-policy-string",
        ])
        .output()
        .unwrap();
    assert_eq!(text(&bare_out), text(&exact_out));

    for (args, expected) in [
        (
            &["--policy", "prose@2", "-"][..],
            "is not available in this build",
        ),
        (
            &["--policy", "prose", "--allow", "latin-text@2", "-"][..],
            "is not available in this build",
        ),
        (
            &["--reject", "emoji@2", "-"][..],
            "is not available in this build",
        ),
        (
            &["--repair", "cr@2", "-"][..],
            "is not available in this build",
        ),
        (
            &["--policy", "prose", "--permit", "emoji@2", "-"][..],
            "is not available in this build",
        ),
    ] {
        let out = pipe(args, b"ok");
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", text(&out));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(expected),
            "{args:?}: expected {expected:?}, got {stderr:?}"
        );
        assert!(
            !stderr.contains("version 1 omits @1"),
            "{args:?}: stale hint in {stderr:?}"
        );
    }

    // 1b. Floating --edition selectors resolve via registry order; unknown editions are refused.
    let exact_prose_out = command()
        .args(["--policy", "prose", "--print-policy-string"])
        .output()
        .unwrap();
    let exact_prose = text(&exact_prose_out);
    for ed in ["u18", "u18.0", "u18.0r1"] {
        let out = command()
            .args([
                "--edition",
                ed,
                "--policy",
                "prose",
                "--print-policy-string",
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "--edition {ed}");
        assert_eq!(text(&out), exact_prose, "--edition {ed}");
    }
    for ed in ["u19", "u18.0r2"] {
        let out = pipe(&["--edition", ed, "--policy", "prose", "-"], b"ok");
        assert_eq!(out.status.code(), Some(4), "--edition {ed}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("is not installed"),
            "--edition {ed}: {stderr}"
        );
    }

    // 2. Unified BOM spelling: strip accepted, strip-encoded-signature refused.
    let ok_bom = pipe(
        &["--policy", "prose", "--bom", "strip", "-"],
        b"\xEF\xBB\xBFok",
    );
    assert_eq!(ok_bom.status.code(), Some(0), "{}", text(&ok_bom));
    let bad_bom = pipe(
        &["--policy", "prose", "--bom", "strip-encoded-signature", "-"],
        b"ok",
    );
    assert_eq!(bad_bom.status.code(), Some(2), "{}", text(&bad_bom));

    // 3. Report-scope edition in JSON, JSONL, batch envelope and SARIF, with and without --detail.
    for extra in [&[][..], &["--detail"][..]] {
        let mut json_args = vec!["--format", "json", "--policy", "prose"];
        json_args.extend_from_slice(extra);
        json_args.push("-");
        let j = Json::parse(&pipe(&json_args, b"ok").stdout);
        assert_eq!(
            j.field("edition").text(),
            "u18.0r1",
            "json {extra:?}: {j:?}"
        );

        let mut jsonl_args = vec!["--format", "jsonl", "--policy", "prose"];
        jsonl_args.extend_from_slice(extra);
        jsonl_args.push("-");
        let jl_out = pipe(&jsonl_args, b"ok");
        assert_eq!(jl_out.status.code(), Some(0), "{}", text(&jl_out));
        let first_line = std::str::from_utf8(&jl_out.stdout)
            .unwrap()
            .lines()
            .next()
            .unwrap();
        let jl = Json::parse(first_line.as_bytes());
        assert_eq!(
            jl.field("edition").text(),
            "u18.0r1",
            "jsonl {extra:?}: {jl:?}"
        );

        let mut sarif_args = vec!["--format", "sarif", "--policy", "prose"];
        sarif_args.extend_from_slice(extra);
        sarif_args.push("-");
        let s = Json::parse(&pipe(&sarif_args, b"a\xE2\x80\xAEb").stdout);
        assert_eq!(
            s.field("runs").list()[0]
                .field("properties")
                .field("edition")
                .text(),
            "u18.0r1",
            "sarif {extra:?}: {s:?}"
        );
    }

    // Batch JSON envelope carries exact edition.
    let dir = temp_file("naming-1b-batch");
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("a.txt"), "ok").unwrap();
    std::fs::write(dir.join("b.txt"), "ok").unwrap();
    let batch_out = command()
        .current_dir(&dir)
        .args(["--format", "json", "--policy", "prose", "a.txt", "b.txt"])
        .output()
        .unwrap();
    let batch = Json::parse(&batch_out.stdout);
    assert_eq!(batch.field("edition").text(), "u18.0r1", "batch: {batch:?}");
    let _ = std::fs::remove_dir_all(dir);

    // 4. SARIF repertoire finding uses repertoire:outside_repertoire, real catalogue help and
    //    #writing-system-packs; exact rule ID uses #first-principles-rules.
    let rep_sarif = Json::parse(
        &pipe(
            &[
                "--policy",
                "prose",
                "--allow",
                "latin-text",
                "--format",
                "sarif",
                "-",
            ],
            "p\u{0430}ypal".as_bytes(),
        )
        .stdout,
    );
    let rep_rules = rep_sarif.field("runs").list()[0]
        .field("tool")
        .field("driver")
        .field("rules")
        .list();
    let rep_rule = rep_rules
        .iter()
        .find(|r| r.field("id").text() == "repertoire:outside_repertoire")
        .unwrap();
    assert_ne!(
        rep_rule.field("shortDescription").field("text").text(),
        "A finding of text-inspect.",
        "{rep_rule:?}"
    );
    assert!(
        rep_rule
            .field("helpUri")
            .text()
            .ends_with("#writing-system-packs"),
        "{rep_rule:?}"
    );
    let bidi_sarif = Json::parse(
        &pipe(
            &["--policy", "prose", "--format", "sarif", "-"],
            "a\u{202E}b".as_bytes(),
        )
        .stdout,
    );
    let bidi_rules = bidi_sarif.field("runs").list()[0]
        .field("tool")
        .field("driver")
        .field("rules")
        .list();
    let bidi_rule = bidi_rules
        .iter()
        .find(|r| r.field("id").text() == "direction-overrides@1")
        .unwrap();
    assert!(
        bidi_rule
            .field("helpUri")
            .text()
            .ends_with("#first-principles-rules"),
        "{bidi_rule:?}"
    );
}

/// `git` in `dir`, as a scratch repository needs it, with its standard output.
#[cfg(unix)]
fn git(dir: &std::path::Path, args: &[&str]) -> Vec<u8> {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    out.stdout
}

#[cfg(unix)]
fn git_present() -> bool {
    std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_ok()
}

/// Input that is not a unified diff checks nothing, so it is refused with its cause: a
/// coloured diff, `--stat` or `--name-only` output, a source file given by mistake, or names
/// with prefixes that cannot be told from a directory. An empty diff checks nothing and says so;
/// git's mnemonic prefixes are read.
#[cfg(unix)]
#[test]
fn changed_lines_refuse_what_is_not_a_diff_and_read_mnemonic_prefixes() {
    if !git_present() {
        return;
    }
    let dir = scratch("changed-lines-not-a-diff", &[("a.rs", b"one\n")]);
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    std::fs::write(dir.join("a.rs"), "one\na\u{202E}b\n").unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "change"]);
    let check = |diff: &[u8]| {
        std::fs::write(dir.join("change.diff"), diff).unwrap();
        command()
            .current_dir(&dir)
            .args(["--policy", "source", "--changed-lines", "change.diff"])
            .output()
            .unwrap()
    };
    for (args, cause) in [
        (
            &["-c", "color.diff=always", "diff", "-U0", "HEAD~1"][..],
            "colour escape sequences (ESC)",
        ),
        (
            &["diff", "--stat", "HEAD~1"],
            "no diff --git or +++ file header",
        ),
        (
            &["diff", "--name-only", "HEAD~1"],
            "no diff --git or +++ file header",
        ),
        (
            &[
                "diff",
                "-U0",
                "--no-color",
                "--src-prefix=old/",
                "--dst-prefix=new/",
                "HEAD~1",
            ],
            "the file names carry the prefixes old/ and new/",
        ),
    ] {
        let out = check(&git(&dir, args));
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", shown(&out));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(cause),
            "{args:?}: {}",
            shown(&out)
        );
    }
    let out = check(b"fn main() {}\n");
    assert_eq!(out.status.code(), Some(2), "{}", shown(&out));
    let out = check(b"");
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    assert_eq!(text(&out), "checked 0 inputs (the diff is empty)\n");
    let mnemonic = git(
        &dir,
        &[
            "-c",
            "diff.mnemonicPrefix=true",
            "diff",
            "-U0",
            "--no-color",
            "HEAD~1",
        ],
    );
    std::fs::write(dir.join("a.rs"), "one\na\u{202E}b\nlater\n").unwrap();
    let staged = git(
        &dir,
        &[
            "-c",
            "diff.mnemonicPrefix=true",
            "diff",
            "-U0",
            "--no-color",
        ],
    );
    assert!(String::from_utf8_lossy(&staged).contains("+++ w/a.rs"));
    let out = check(&staged);
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    assert!(
        text(&out).contains("a.rs: source: nothing refused on the changed lines"),
        "{}",
        shown(&out)
    );
    git(&dir, &["checkout", "-q", "a.rs"]);
    let out = check(&mnemonic);
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    let _ = std::fs::remove_dir_all(dir);
}

/// A rename or copy that carries content from where a skip line or another path line judges it
/// to where another judges it is checked on every line, with why; one within the same path
/// line adds no line and is left out. A file git diff records as binary gets the probe of
/// --skip-binary: text, as a -diff attribute or UTF-16 makes it, is checked on every line.
#[cfg(unix)]
#[test]
fn changed_lines_check_what_a_rename_or_a_binary_entry_carries() {
    if !git_present() {
        return;
    }
    let pin = text(
        &command()
            .args(["--print-policy-string", "--policy", "source"])
            .output()
            .unwrap(),
    )
    .to_owned();
    let dir = scratch("changed-lines-moves", &[]);
    std::fs::write(dir.join(".text-policy"), format!("{pin}fixtures/** skip\n")).unwrap();
    std::fs::create_dir_all(dir.join("fixtures")).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("fixtures/top.txt"), "one\nx\u{200F}y\nthree\n").unwrap();
    std::fs::write(dir.join("fixtures/other.txt"), "x\u{200F}y\n").unwrap();
    git(&dir, &["init", "-q"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    git(&dir, &["mv", "fixtures/top.txt", "src/evil.rs"]);
    git(&dir, &["mv", "fixtures/other.txt", "fixtures/moved.txt"]);
    std::fs::write(dir.join(".gitattributes"), "*.lock -diff\n").unwrap();
    std::fs::write(dir.join("deps.lock"), "dep x\u{202E}y\n").unwrap();
    let utf16: Vec<u8> = "int a; // x\u{202E}y\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(dir.join("u16.c"), utf16).unwrap();
    std::fs::write(dir.join("nul.c"), b"a\0b\xE2\x80\xAE\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "change"]);
    let diff = git(&dir, &["diff", "-U0", "--no-color", "-M", "HEAD~1"]);
    std::fs::write(dir.join(".git/change.diff"), &diff).unwrap();
    let out = command()
        .current_dir(&dir)
        .args([
            "--policy",
            ".text-policy",
            "--changed-lines",
            ".git/change.diff",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    for line in [
        "src/evil.rs:2:2: error[direction-marks]: U+200F RIGHT-TO-LEFT MARK\n",
        "src/evil.rs: every line checked: renamed from \"fixtures/top.txt\", which .text-policy \
         line 2 (fixtures/** skip) leaves out\n",
        "deps.lock:1:6: error[direction-overrides]: U+202E",
        "deps.lock: every line checked: git diff records it as binary, so it has no lines, and \
         it reads as text\n",
        "u16.c:1:12: error[direction-overrides]: U+202E",
        "nul.c: not checked: not text (a NUL byte at byte 1)\n",
    ] {
        assert!(text(&out).contains(line), "{line}\n{}", shown(&out));
    }
    // The rename within fixtures/ stays under its skip line and adds no line.
    assert!(!text(&out).contains("moved.txt"), "{}", shown(&out));
    // A copy out of the skipped directory, found with -C, is checked the same way.
    std::fs::copy(dir.join("fixtures/moved.txt"), dir.join("src/copy.rs")).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "copy"]);
    let diff = git(&dir, &["diff", "-U0", "--no-color", "-C", "-C", "HEAD~1"]);
    assert!(String::from_utf8_lossy(&diff).contains("copy from fixtures/moved.txt"));
    std::fs::write(dir.join(".git/change.diff"), &diff).unwrap();
    let out = command()
        .current_dir(&dir)
        .args([
            "--policy",
            ".text-policy",
            "--changed-lines",
            ".git/change.diff",
        ])
        .args(["--format", "github"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert!(
        text(&out).contains(
            "::notice file=src/copy.rs,title=every line checked::copied from \
             \"fixtures/moved.txt\", which .text-policy line 2 (fixtures/** skip) leaves out"
        ),
        "{}",
        shown(&out)
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// The file must hold on each added line what the diff adds there, or the check would judge
/// other text than the change: a file edited after the diff, or the base checked out, fails
/// with exit 2 and what to do, where it used to pass.
#[test]
fn changed_lines_refuse_a_file_that_is_not_the_diffs_result() {
    let diff = "--- a/f.rs\n+++ b/f.rs\n@@ -1,0 +2 @@\n+x\u{202E}y\n";
    let dir = scratch(
        "changed-lines-differs",
        &[("f.rs", b"one\nclean\n"), ("change.diff", diff.as_bytes())],
    );
    let run = || {
        command()
            .current_dir(&dir)
            .args(["--policy", "source", "--changed-lines", "change.diff"])
            .output()
            .unwrap()
    };
    let out = run();
    assert_eq!(out.status.code(), Some(2), "{}", shown(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "f.rs: \"f.rs\" differs from the diff's result at line 2, so the check would judge \
             other text than the change; check out the diff's head commit, with no edits after it"
        ),
        "{}",
        shown(&out)
    );
    // The diff's result, with CR LF line endings, is checked.
    std::fs::write(dir.join("f.rs"), "one\r\nx\u{202E}y\r\n").unwrap();
    let out = run();
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    let _ = std::fs::remove_dir_all(dir);
}

/// A file's name is text a reviewer reads: a policy check refuses a name it refuses, in a
/// list, on standard input named by --stdin-filename and for a file a diff adds, and still
/// reports the contents under the same policy; the input fails for its name even when the
/// contents pass. A diff's file that keeps its name keeps it unjudged, as old lines are.
#[cfg(unix)]
#[test]
fn a_policy_check_refuses_a_name_it_refuses() {
    let name = "x\u{202E}txt.rs";
    let dir = scratch(
        "names",
        &[(name, "a\u{200B}b\n".as_bytes()), ("ok.rs", b"clean\n")],
    );
    let list = format!("{name}\0ok.rs\0");
    let out = command()
        .current_dir(&dir)
        .args(["--policy", "source", "--files-from", "-", "--null"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            child.stdin.take().unwrap().write_all(list.as_bytes())?;
            child.wait_with_output()
        })
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert!(
        text(&out).starts_with(
            "x\\u{202E}txt.rs: source: refused: the file name holds U+202E RIGHT-TO-LEFT \
             OVERRIDE (direction-overrides); rename the file, or give its path a line in .text-policy\n\
             x\\u{202E}txt.rs: source: refused: 1 place\n"
        ),
        "{}",
        shown(&out)
    );
    assert!(
        text(&out).contains("x\\u{202E}txt.rs:1:2: error[invisibles]: U+200B ZERO WIDTH SPACE\n"),
        "{}",
        shown(&out)
    );
    assert!(
        text(&out).ends_with("checked 2 inputs: 1 refused, 1 passed\n"),
        "{}",
        shown(&out)
    );
    let piped = pipe(
        &[
            "--policy",
            "source",
            "--stdin-filename",
            name,
            "--format",
            "json",
            "-",
        ],
        b"clean\n",
    );
    assert_eq!(piped.status.code(), Some(1), "{}", shown(&piped));
    let doc = Json::parse(&piped.stdout);
    assert_eq!(doc.field("outcome").text(), "refuse");
    assert_eq!(doc.field("exit").num(), 1);
    assert!(doc.field("name_refused").text().contains("U+202E"));
    assert!(
        doc.field("policy")
            .field("policy_string")
            .text()
            .starts_with("tp1:")
    );
    // A new file in a diff is judged by its name; a changed one keeps its old name. Both
    // report the contents.
    std::fs::write(dir.join(name), b"clean\n").unwrap();
    let added = format!(
        "diff --git a/{name} b/{name}\nnew file mode 100644\n--- /dev/null\n+++ b/{name}\n\
         @@ -0,0 +1 @@\n+clean\n"
    );
    let changed = format!(
        "diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-old\n+clean\n"
    );
    for (diff, code) in [(added, 1), (changed, 0)] {
        std::fs::write(dir.join("change.diff"), diff).unwrap();
        let out = command()
            .current_dir(&dir)
            .args(["--policy", "source", "--changed-lines", "change.diff"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{}", shown(&out));
        assert_eq!(
            text(&out).contains("the file name holds"),
            code == 1,
            "{}",
            shown(&out)
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A hook or scan set up for a repository's policy file, run where there is none, says how to
/// write one; an ID typed in the repertoire section is matched to a pack before a rule.
#[test]
fn a_missing_policy_file_and_a_misspelt_pack_get_the_next_step() {
    let dir = scratch("no-policy-file", &[("a.txt", b"x\n")]);
    let out = command()
        .current_dir(&dir)
        .args(["--policy", ".text-policy", "a.txt"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", shown(&out));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "; write one with text-inspect --print-policy-string --policy source > .text-policy, \
             or check with a preset, such as --policy source"
        ),
        "{}",
        shown(&out)
    );
    let _ = std::fs::remove_dir_all(dir);
    for (policy, meant) in [
        ("label:latin:", "did you mean latin-text?"),
        (
            "label:any:latin-lig=reject",
            "did you mean latin-ligatures?",
        ),
    ] {
        let out = pipe(&["--policy-string", policy, "-"], b"x");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(meant),
            "{policy}: {}",
            shown(&out)
        );
    }
}

/// `text-inspect strings ARGS` over `bytes` on standard input.
fn strings(args: &[&str], bytes: &[u8]) -> Output {
    let mut all = vec!["strings"];
    all.extend_from_slice(args);
    pipe(&all, bytes)
}

fn utf16le(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn strings_finds_utf8_and_utf16_runs_on_each_side_of_their_boundaries() {
    let mut bytes = b"\x00\x01".to_vec();
    bytes.extend_from_slice("Hyvää päivää".as_bytes()); // 2..19
    bytes.extend_from_slice(&utf16le("wide text\0")); // 19..39
    bytes.extend_from_slice("東京都庁".as_bytes()); // 39..51
    bytes.push(0xFF);
    bytes.extend_from_slice("مرحبا بالعالم\0".as_bytes());
    let out = strings(&["-e", "utf8,utf16le", "--detail"], &bytes);
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    // The UTF-8 run takes the first byte of the UTF-16 run, which still stands; the CJK run
    // starts where the UTF-16 terminator ends, and a malformed byte ends it.
    assert_eq!(
        text(&out),
        "      2 utf-8 Latn: Hyvää päivääw\n     19 utf-16le Latn: wide text\n     39 utf-8 \
         Hani: 東京都庁\n     52 utf-8 Arab: \\u{0645}\\u{0631}\\u{062D}\\u{0628}\\u{0627} \
         \\u{0628}\\u{0627}\\u{0644}\\u{0639}\\u{0627}\\u{0644}\\u{0645}\n",
        "{}",
        shown(&out)
    );
    // UTF-8 alone by default, as GNU reads single bytes by default; ASCII text is never also
    // shown as the CJK characters its bytes make in UTF-16, nor shifted by one byte.
    let out = strings(&["-t", "x"], &bytes);
    assert_eq!(
        text(&out).lines().map(str::trim_start).collect::<Vec<_>>(),
        [
            "2 Hyvää päivääw",
            "27 東京都庁",
            "34 \\u{0645}\\u{0631}\\u{062D}\\u{0628}\\u{0627} \\u{0628}\\u{0627}\\u{0644}\\u{0639}\\u{0627}\\u{0644}\\u{0645}"
        ]
    );
    let ascii = b"\0\0plain ascii text, long enough to read as UTF-16 too\0\0";
    let out = strings(&["-e", "utf8,utf16le,utf16be"], ascii);
    assert_eq!(
        text(&out),
        "plain ascii text, long enough to read as UTF-16 too\n"
    );
    let mut wide = b"\0".to_vec();
    wide.extend_from_slice(&utf16le("hello\0"));
    // At an odd offset, and read at the even one it makes CJK characters, which no UTF-16 run
    // holds.
    let out = strings(&["-e", "utf16le", "-t", "d"], &wide);
    assert_eq!(text(&out), "      1 hello\n", "{}", shown(&out));
}

#[test]
fn strings_escapes_what_can_act_on_a_terminal_and_counts_length_in_characters() {
    let bytes = "\0invoice\u{202E}fdp.exe\0tab\there\0back\\slash\0\u{1F600} emoji\0".as_bytes();
    let out = strings(&[], bytes);
    assert_eq!(
        text(&out),
        "invoice\\u{202E}fdp.exe\ntab\\u{0009}here\nback\\\\slash\n\\u{1F600} emoji\n"
    );
    let out = strings(
        &["--raw-unicode"],
        "\0\u{627}\u{644}\u{639}\u{631}\u{628}\u{64A}\u{629}\0".as_bytes(),
    );
    assert_eq!(
        text(&out),
        "\u{627}\u{644}\u{639}\u{631}\u{628}\u{64A}\u{629}\n"
    );
    assert!(output_is_inert(&out.stdout));
    // GNU strings -e S passes the raw 0x9B (CSI on an 8-bit terminal) and U+202E through; here
    // the malformed byte ends a run and the override is escaped.
    let out = strings(&[], b"ok\x9b2Jcleared screen\0");
    assert_eq!(text(&out), "2Jcleared screen\n");
    // Combining marks and format characters do not count toward the minimum: three letters
    // with accents are three characters, and a direction control adds none.
    let accents = "\0e\u{301}e\u{301}e\u{301}\0".as_bytes();
    assert_eq!(text(&strings(&[], accents)), "");
    assert_eq!(
        text(&strings(&["-n", "3"], accents)),
        "e\\u{0301}e\\u{0301}e\\u{0301}\n"
    );
    assert_eq!(text(&strings(&[], "\0ab\u{202E}c\0".as_bytes())), "");
    assert_eq!(text(&strings(&["-n2"], "\0東京\0".as_bytes())), "東京\n");
    assert_eq!(text(&strings(&[], "\0東京\0".as_bytes())), "");
}

/// Whether `bytes` hold no control other than LF and no raw character outside printable ASCII
/// and letters: what a run writes in the text format.
fn output_is_inert(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        text.chars().all(|c| {
            c == '\n' || (!c.is_control() && !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        })
    })
}

#[test]
fn strings_judges_each_run_under_a_policy_and_exits_by_the_result() {
    let bytes = "\0\0invoice\u{202E}fdp.exe\0plain text\0".as_bytes();
    let out = strings(&["--policy", "source"], bytes);
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert_eq!(
        text(&out),
        "-: source: refused: 1 of 2 runs (1 finding)\n\
         -:9: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE\n  \
         in utf-8 run at 2: invoice\\u{202E}fdp.exe\n"
    );
    let out = strings(&["--policy", "source", "--format", "jsonl"], bytes);
    assert_eq!(out.status.code(), Some(1));
    let records: Vec<Json> = out
        .stdout
        .split(|&b| b == b'\n')
        .filter(|line| !line.is_empty())
        .map(Json::parse)
        .collect();
    assert_eq!(records.len(), 2, "{}", shown(&out));
    let run = &records[0];
    assert_eq!(run.field("record").text(), "run");
    assert_eq!(run.field("offset").num(), 2);
    assert_eq!(run.field("outcome").text(), "refuse");
    let violation = &run.field("violations").list()[0];
    assert_eq!(violation.field("subject").text(), "direction-overrides@1");
    assert_eq!(
        violation.field("location").field("span").list(),
        [Json::Number(9), Json::Number(12)]
    );
    let file = &records[1];
    assert_eq!(file.field("record").text(), "file");
    assert_eq!(file.field("outcome").text(), "refuse");
    assert_eq!(file.field("exit").num(), 1);
    assert_eq!(file.field("runs").num(), 2);
    assert_eq!(file.field("refused").num(), 1);

    let out = strings(&["--policy", "source"], b"\0clean text only\0");
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    assert_eq!(text(&out), "-: source: accepted: 1 run\n");
    // Without a policy, a listing exits 0 whatever it shows.
    assert_eq!(strings(&[], bytes).status.code(), Some(0));
    // Usage, a file over its cap, and an edition this build does not install.
    assert_eq!(strings(&["-e", "utf32"], bytes).status.code(), Some(2));
    assert_eq!(strings(&["-n", "0"], bytes).status.code(), Some(2));
    assert_eq!(strings(&["--format", "json"], bytes).status.code(), Some(2));
    assert_eq!(
        strings(&["--input-bytes", "4"], bytes).status.code(),
        Some(3)
    );
    assert_eq!(strings(&["--edition", "u1"], bytes).status.code(), Some(4));
    // A policy file's path line leaves a file out, as in a policy check.
    let pin = String::from_utf8(
        command()
            .args(["--print-policy-string", "--policy", "source"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let dir = scratch(
        "strings-policy-file",
        &[
            (".text-policy", format!("{pin}vendor/** skip\n").as_bytes()),
            ("app", bytes),
        ],
    );
    std::fs::create_dir_all(dir.join("vendor")).unwrap();
    std::fs::write(dir.join("vendor/lib"), bytes).unwrap();
    let out = command()
        .current_dir(&dir)
        .args(["strings", "--policy", ".text-policy", "app", "vendor/lib"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert!(
        text(&out).starts_with("app: .text-policy: refused: 1 of 2 runs (1 finding)\n"),
        "{}",
        shown(&out)
    );
    assert!(
        text(&out).ends_with("vendor/lib: not checked: left out by .text-policy line 2\n"),
        "{}",
        shown(&out)
    );
    let _ = std::fs::remove_dir_all(dir);
    let missing = temp_file("strings-missing");
    let out = command()
        .args(["strings", missing.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", shown(&out));
}

#[test]
fn strings_finds_a_direction_override_planted_in_a_programs_string_table() {
    // The inspector's own executable, with one of its help sentences changed in place: three
    // bytes of the string table become U+202E, as a string literal holding one would compile.
    let mut program = std::fs::read(env!("CARGO_BIN_EXE_text-inspect")).unwrap();
    let sentence = b"Print the runs of text in any file";
    let at = program
        .windows(sentence.len())
        .position(|window| window == sentence)
        .unwrap();
    let planted = at + b"Print the runs".len();
    program[planted..planted + 3].copy_from_slice("\u{202E}".as_bytes());
    let dir = scratch("strings-planted", &[("program", &program)]);
    let out = command()
        .current_dir(&dir)
        .args(["strings", "--policy", "source", "program"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    let expected =
        format!("program:{planted}: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE");
    assert!(
        text(&out).lines().any(|line| line == expected),
        "{}",
        shown(&out)
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// A PNG chunk, with a CRC of zero, which the reader does not check.
fn png_chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
    let mut chunk = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    chunk.extend_from_slice(&[0; 4]);
    chunk
}

/// A stored zip archive of `members`, each a name, whether its UTF-8 flag is set, and content.
fn zip_archive(members: &[(&[u8], bool, &[u8])], comment: &[u8]) -> Vec<u8> {
    let le16 = |n: usize| u16::try_from(n).unwrap().to_le_bytes();
    let le32 = |n: usize| u32::try_from(n).unwrap().to_le_bytes();
    let mut archive = Vec::new();
    let mut directory = Vec::new();
    for &(name, utf8, data) in members {
        let flags = if utf8 { 0x800 } else { 0 };
        let local = archive.len();
        archive.extend_from_slice(b"PK\x03\x04\x14\x00");
        archive.extend_from_slice(&le16(flags));
        archive.extend_from_slice(&[0; 10]); // method, time, date, CRC
        archive.extend_from_slice(&le32(data.len()));
        archive.extend_from_slice(&le32(data.len()));
        archive.extend_from_slice(&le16(name.len()));
        archive.extend_from_slice(&le16(0));
        archive.extend_from_slice(name);
        archive.extend_from_slice(data);
        directory.extend_from_slice(b"PK\x01\x02\x14\x00\x14\x00");
        directory.extend_from_slice(&le16(flags));
        directory.extend_from_slice(&[0; 10]);
        directory.extend_from_slice(&le32(data.len()));
        directory.extend_from_slice(&le32(data.len()));
        directory.extend_from_slice(&le16(name.len()));
        directory.extend_from_slice(&[0; 12]); // extra, comment, disk, attributes
        directory.extend_from_slice(&le32(local));
        directory.extend_from_slice(name);
    }
    let offset = archive.len();
    archive.extend_from_slice(&directory);
    archive.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    archive.extend_from_slice(&le16(members.len()));
    archive.extend_from_slice(&le16(members.len()));
    archive.extend_from_slice(&le32(directory.len()));
    archive.extend_from_slice(&le32(offset));
    archive.extend_from_slice(&le16(comment.len()));
    archive.extend_from_slice(comment);
    archive
}

#[test]
fn strings_reads_png_titles_and_zip_names_by_their_declared_encoding() {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(png_chunk(b"IHDR", &[0; 13]));
    png.extend(png_chunk(b"tEXt", b"Author\0J\xf6rg"));
    let title_at = png.len() + 8 + b"Title\0\0\0fi\0Otsikko\0".len();
    png.extend(png_chunk(
        b"iTXt",
        "Title\0\0\0fi\0Otsikko\0Loma\u{202E}gpj.exe".as_bytes(),
    ));
    png.extend(png_chunk(b"zTXt", b"Comment\0\0x\x9c"));
    png.extend(png_chunk(b"IEND", b""));
    let out = strings(&[], &png);
    assert_eq!(out.status.code(), Some(0), "{}", shown(&out));
    let listing = text(&out);
    // A field is shown whatever its length, in its declared encoding (Latin-1 here).
    assert!(listing.contains("png:tEXt:Author: Jörg\n"), "{listing}");
    assert!(
        listing.contains("png:iTXt:Title: Loma\\u{202E}gpj.exe\n"),
        "{listing}"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("-: not read: png: 1 compressed text chunk"),
        "{}",
        shown(&out)
    );
    let out = strings(&["--policy", "source"], &png);
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    assert!(
        text(&out).contains(&format!(
            "-:{}: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE\n  in \
             png:iTXt:Title (utf-8) at {title_at}: Loma\\u{{202E}}gpj.exe\n",
            title_at + 4
        )),
        "{}",
        shown(&out)
    );

    let zip = zip_archive(
        &[
            ("readme\u{202E}txt.exe".as_bytes(), true, b"hello"),
            (b"caf\x82.txt", false, b"x"),
        ],
        b"Arkisto",
    );
    let out = strings(&[], &zip);
    let listing = text(&out);
    // Each name twice, from the local header and the central directory, and a name without
    // the UTF-8 flag in CP437, where 0x82 is U+00E9.
    for line in [
        "zip:local-name: readme\\u{202E}txt.exe",
        "zip:name: readme\\u{202E}txt.exe",
        "zip:local-name: café.txt",
        "zip:name: café.txt",
        "zip:archive-comment: Arkisto",
    ] {
        assert_eq!(
            listing.lines().filter(|shown| *shown == line).count(),
            1,
            "{line}: {listing}"
        );
    }
    let out = strings(&["--policy", "source", "--format", "jsonl"], &zip);
    assert_eq!(out.status.code(), Some(1), "{}", shown(&out));
    let sources: Vec<String> = out
        .stdout
        .split(|&b| b == b'\n')
        .filter(|line| !line.is_empty())
        .map(Json::parse)
        .filter(|record| record.field("record").text() == "run")
        .map(|record| record.field("source").text().to_owned())
        .collect();
    assert_eq!(sources, ["zip:local-name", "zip:name"]);
}
