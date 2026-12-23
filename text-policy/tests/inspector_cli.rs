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
        "latin-text@1",
        "--field",
        "prose@1",
        "--allow",
        "latin-text@1",
        "--json",
    ];
    let output = pipe(&args, "Hyvää päivää!".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("schema").num(), 8);
    assert_eq!(report.field("operation").text(), "admit");
    assert_eq!(report.field("label").text(), "prose@1 (latin-text@1)");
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
        "prose@1 (latin-text@1, at most 2 scalars)"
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

    let output = pipe(&["--allow", "latin-text@1", "--json"], "pаri".as_bytes());
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("label").text(),
        "Writing systems only (latin-text@1)"
    );
    let first = first_violation(&report);
    assert_eq!(first.field("reason").field("kind").text(), "repertoire");
    assert_eq!(first.field("location").field("span").span(), 1..3);
    assert_eq!(
        first.field("reason").field("match").field("name").text(),
        "CYRILLIC SMALL LETTER A"
    );
    let human = pipe(&["--allow", "latin-text@1"], "pаri".as_bytes());
    assert!(
        text(&human).starts_with(
            "Writing systems only (latin-text@1): refused (repertoire@1 matched CYRILLIC SMALL LETTER A (U+0430) outside \
             the selected repertoire at bytes 1..3)"
        ),
        "{}",
        text(&human)
    );

    let output = pipe(
        &[
            "--field",
            "prose@1",
            "--allow",
            "latin-text@1",
            "--allow",
            "east-asian-text@1",
            "--json",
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
            "--field",
            "prose@1",
            "--allow",
            "latin-text@1",
            "--reject",
            "line-end-whitespace@1",
            "--json",
        ],
        b"a \n",
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("label").text(),
        "prose@1, modified (rejects line-end-whitespace@1, latin-text@1)"
    );
    assert_eq!(
        first_violation(&report)
            .field("reason")
            .field("rule")
            .text(),
        "line-end-whitespace@1"
    );
    let output = pipe(
        &[
            "--field",
            "label@1",
            "--unrestricted",
            "--repair",
            "non-nfc@1",
            "--json",
        ],
        b"Hello",
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("label").text(), "label@1");
    // Without --allow the repertoire is unrestricted; --unrestricted only says so.
    let implicit = pipe(
        &["--field", "label@1", "--repair", "non-nfc@1", "--json"],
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

#[test]
fn cli_loads_policy_files_and_rejects_conflicting_flags() {
    use text_policy::{Action, LimitBounds, PolicyBuilder, PresetId, Repertoire, RuleId, Unit};

    let policy_path = temp_file("policy.tp1");
    let pinned = PolicyBuilder::new(text_policy::Edition::U18_0_2026)
        .repertoire(Repertoire::packs(text_policy::PackId::LATIN_TEXT_V1.into()))
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF_V1, Action::Reject)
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

    let output = pipe(&["--policy", path_str, "--json"], "a\re\u{0301}".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("schema").num(), 8);
    assert_eq!(
        report.field("label").text(),
        "Selected checks (rejects controls-except-tab-lf@1, repairs cr@1, repairs non-nfc@1, latin-text@1, 2 to 5 graphemes)"
    );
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
    let output = pipe(&["--policy", path_str, "--json"], b"x");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let reason = first_violation(&report).field("reason");
    assert_eq!(reason.field("kind").text(), "limit");
    assert_eq!(reason.field("direction").text(), "min");
    assert_eq!(reason.field("unit").text(), "graphemes");

    // A policy file may end with one newline, and a preset's policy reports the preset.
    let label = PolicyBuilder::new(text_policy::Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(text_policy::PackId::LATIN_TEXT_V1.into()))
        .build()
        .unwrap();
    std::fs::write(&policy_path, format!("{label}\n")).unwrap();
    let output = pipe(&["--policy", path_str, "--json"], b"Hello");
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "admit");
    assert_eq!(report.field("label").text(), "label@1 (latin-text@1)");

    // Conflicting flags and double-stdin are rejected with exit code 2.
    for (args, expected) in [
        (
            &["--policy", path_str, "--field", "label@1"][..],
            "--policy cannot be combined",
        ),
        (
            &["--policy", path_str, "--allow", "latin-text@1"][..],
            "--policy cannot be combined",
        ),
        (
            &["--policy", path_str, "--reject", "cr@1"][..],
            "--policy cannot be combined",
        ),
        (
            &["--policy", path_str, "--limit", "bytes=8"][..],
            "--policy cannot be combined",
        ),
        (&["--policy", "-", "-"][..], "only one input can be stdin"),
    ] {
        let output = pipe(args, b"");
        assert_eq!(output.status.code(), Some(2));
        assert!(
            std::str::from_utf8(&output.stderr)
                .unwrap()
                .contains(expected)
        );
    }

    let _ = std::fs::remove_file(policy_path);
}

#[test]
fn measure_operation_reports_counts_invalid_encoding_and_an_input_over_its_cap() {
    let output = pipe(&["measure", "--json"], "Cafe\u{0301}".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("schema").num(), 8);
    assert_eq!(report.field("operation").text(), "measure");
    assert!(report.get("label").is_none());
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("counts").field("bytes").num(), 6);
    assert_eq!(report.field("counts").field("scalars").num(), 5);
    assert_eq!(report.field("counts").field("utf16_units").num(), 5);
    assert_eq!(report.field("counts").field("graphemes").num(), 4);
    assert!(report.get("inspection").is_none());

    let output = pipe(&["measure", "--json"], b"ok\xFF");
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

    let output = pipe(&["measure", "--input-bytes", "3", "--json"], b"abcd");
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "not-evaluated");
    assert_eq!(report.field("limit").num(), 3);
    assert!(report.get("counts").is_none());
}

#[test]
fn scalar_refusal_headlines_share_the_violation_names() {
    for (args, input, name, code) in [
        (
            &["--reject", "styled-alphanumerics@1"][..],
            '𝐀',
            "MATHEMATICAL BOLD CAPITAL A",
            "U+1D400",
        ),
        (
            &["--reject", "line-breaks@1"][..],
            '\u{2028}',
            "LINE SEPARATOR",
            "U+2028",
        ),
        (
            &["--reject", "invisibles@1"][..],
            '\u{FEFF}',
            "ZERO WIDTH NO-BREAK SPACE",
            "U+FEFF",
        ),
        (
            &["--allow", "latin-text@1"][..],
            '一',
            "CJK UNIFIED IDEOGRAPH-4E00",
            "U+4E00",
        ),
    ] {
        let mut buf = [0; 4];
        let input = input.encode_utf8(&mut buf);
        let output = pipe(args, input.as_bytes());
        assert_eq!(output.status.code(), Some(1));
        let line = text(&output).lines().next().unwrap();
        assert!(line.contains(name), "{line}");
        assert!(line.contains(code), "{line}");
        let json = pipe(&[args, &["--json"]].concat(), input.as_bytes());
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
    let json = pipe(&["--repair", "non-nfc@1", "--json"], input);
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
        &["--repair", "non-nfc@1", "--findings", "0", "--json"],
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

    let human = pipe(&["--repair", "non-nfc@1"], input);
    assert_eq!(
        text(&human),
        "Selected checks (repairs non-nfc@1): accepted with 1 repair (the output differs) | output 5 bytes, \
         4 scalars, 4 UTF-16 units, 4 grapheme clusters | edition u18.0.0-e18.0-cldr49-r1\n  bytes 3..6  non-nfc@1 -> \"\\u{00E9}\" (spelling)\n"
    );

    let output = pipe(&["--repair", "non-nfc@1", "--write"], input);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, "Café".as_bytes());
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(
        stderr.starts_with("Selected checks (repairs non-nfc@1): accepted with 1 repair (the output differs) | 5 output bytes | edition"),
        "{stderr}"
    );
}

#[test]
fn a_refusal_keeps_the_refused_value_at_its_check_only_on_request() {
    let input = b"a\r\nb\x01";
    let args = ["--field", "prose@1", "--allow", "latin-text@1", "--json"];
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

    let human = pipe(&[&args[..4], &["--detail"]].concat(), input);
    assert!(
        text(&human).contains("  Refused value at the candidate check  a\\u{000A}b\\u{0001}\n"),
        "{}",
        text(&human)
    );
}

#[test]
fn whitespace_rule_details_show_only_matching_ranges() {
    let output = pipe(
        &[
            "--repair",
            "space-variants@1",
            "--repair",
            "line-end-whitespace@1",
            "--repair",
            "outer-whitespace@1",
            "--detail",
            "--json",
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
            &["--detail", "--reject", "bidi-controls@1"][..],
            "bidi.input",
            "bidi",
        ),
        (&["--detail"][..], "bidi.input", "bidi-inspect"),
        (
            &["--detail", "--reject", "tag-payloads@1"][..],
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
        json_cmd.args(args).arg("--json").arg(file);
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
        "--json",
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
    let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
    for (args, input, outcome, verdict) in [
        (
            &["--reject", "controls@1"][..],
            &b"a\x01"[..],
            "refuse",
            "Selected checks (rejects controls@1): refused (",
        ),
        // A policy refuses malformed input at ingress: still a refusal.
        (
            &["--reject", "controls@1"][..],
            b"a\xFF",
            "refuse",
            "Selected checks (rejects controls@1): refused (invalid UTF-8 at bytes 1..2)",
        ),
        (
            &["compare", a, b][..],
            b"",
            "different",
            "compare: bytes differ at byte 2",
        ),
        (
            &["--repair", "cr@1", "--require-unchanged"][..],
            b"a\rb",
            "changed",
            "Selected checks (repairs cr@1): refused by --require-unchanged: the policy repairs 1 \
             place",
        ),
        (
            &["target", "terminal-paste", "-"][..],
            b"a\x03",
            "attention",
            "terminal-paste: attention needed (interrupt at bytes 1..2)",
        ),
        (
            &["target", "terminal-output", "-"][..],
            b"a\rb",
            "attention",
            "terminal-output: attention needed (lone-cr at bytes 1..2)",
        ),
        (
            &[][..],
            "a\u{202E}b".as_bytes(),
            "attention",
            "standard input: review recommended: 1 warning location",
        ),
        (
            &[][..],
            b"a\xFF",
            "invalid",
            "standard input: malformed UTF-8 (invalid UTF-8 at bytes 1..2)",
        ),
        (
            &["measure"][..],
            b"a\xFF",
            "invalid",
            "measure: malformed UTF-8",
        ),
        (
            &["anatomy"][..],
            b"a\xFF",
            "invalid",
            "anatomy: decode failed",
        ),
    ] {
        let human = pipe(args, input);
        assert_eq!(human.status.code(), Some(1), "{args:?}");
        assert!(
            text(&human).starts_with(verdict),
            "{args:?}: {}",
            text(&human)
        );
        let json = pipe(&[args, &["--json"]].concat(), input);
        assert_eq!(json.status.code(), Some(1), "{args:?}");
        let report = Json::parse(&json.stdout);
        assert_eq!(report.field("outcome").text(), outcome, "{args:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reports_name_the_operation_and_the_label_once() {
    for (args, operation, label) in [
        (
            &["--field", "label@1", "--unrestricted"][..],
            "admit",
            Some("label@1"),
        ),
        (
            &["--reject", "controls@1"][..],
            "admit",
            Some("Selected checks (rejects controls@1)"),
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
            &["explain", "--field", "label@1", "--unrestricted"][..],
            "explain",
            Some("label@1"),
        ),
        (&[][..], "inspect", None),
        (&["measure"][..], "measure", None),
        (&["anatomy"][..], "anatomy", None),
    ] {
        let json = pipe(&[args, &["--json"]].concat(), b"Hello");
        let report = Json::parse(&json.stdout);
        assert_eq!(report.field("schema").num(), 8, "{args:?}");
        assert_eq!(report.field("operation").text(), operation, "{args:?}");
        assert_eq!(report.get("label").map(Json::text), label, "{args:?}");

        // The headline names the label once.
        let human = pipe(args, b"Hello");
        let headline = text(&human).lines().next().unwrap();
        if let Some(label) = label {
            assert_eq!(headline.matches(label).count(), 1, "{headline}");
        }
    }
    let human = pipe(&["--field", "label@1", "--unrestricted"], b"Hello");
    assert_eq!(
        text(&human),
        "label@1: requirements met | output 5 bytes, 5 scalars, 5 UTF-16 units, 5 grapheme \
         clusters | edition u18.0.0-e18.0-cldr49-r1\n"
    );
}

#[test]
fn malformed_input_to_inspect_keeps_the_escaped_source() {
    let bytes = b"a\xFFb\x1B\xE2\x80\xAE";
    let output = pipe(&["--detail", "--json"], bytes);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "invalid");
    let review = report.field("review");
    assert_eq!(review.field("outcome").text(), "invalid");
    assert_eq!(review.field("error").text(), "invalid_utf8");
    assert_eq!(review.field("location").field("span").span(), 1..2);
    assert!(review.get("locations").is_none());
    assert_eq!(report.field("source").text(), "a\\xFFb\\u{001B}\\u{202E}");
}

#[test]
fn inspect_reviews_what_deserves_attention_with_original_ranges() {
    let bytes = "a b\n\u{1B}\u{202E}".as_bytes();
    let output = pipe(&["--json"], bytes);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "attention");
    let review = report.field("review");
    assert_eq!(review.field("classification").text(), "review@1");
    assert_eq!(review.field("medium").text(), "file");
    assert_eq!(review.field("counts").field("scalars").num(), 6);
    assert_eq!(review.field("warnings").num(), 2);
    // Ranked by class and severity: the override before the escape that precedes it.
    let items = review.field("locations").field("items").list();
    let reasons: Vec<&str> = items.iter().map(|l| l.field("reason").text()).collect();
    assert_eq!(reasons, ["direction-override", "escape"]);
    assert_eq!(items[0].field("span").span(), 5..8);
    assert_eq!(items[1].field("span").span(), 4..5);
    assert_eq!(items[1].field("line").num(), 2);

    let human = pipe(&[], bytes);
    assert_eq!(
        text(&human),
        "standard input: review recommended: 2 warning locations\n  \
         Direction override     1  2:2  U+202E RIGHT-TO-LEFT OVERRIDE\n  \
         Escape character       1  2:1  U+001B ESCAPE\n"
    );
    let clear = pipe(&[], b"plain text\n");
    assert_eq!(clear.status.code(), Some(0));
    assert_eq!(
        text(&clear),
        "standard input: no inspection warnings\n  UTF-8, 11 characters, 1 line\n"
    );
}

/// `target code-bidi` is gone; rejecting `bidi-controls@1` refuses literal direction controls in
/// source code, balanced isolates included, and passes escape spellings.
#[test]
fn rejecting_bidi_controls_refuses_literal_controls_including_balanced_isolates() {
    let balanced = "let s = \"\u{2066}abc\u{2069}\";".as_bytes();
    let output = pipe(&["--reject", "bidi-controls@1", "-", "--json"], balanced);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "admit");
    assert_eq!(
        report.field("label").text(),
        "Selected checks (rejects bidi-controls@1)"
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
    assert!(
        violations(&report).iter().all(|violation| {
            violation.field("reason").field("rule").text() == "bidi-controls@1"
        })
    );

    let escaped = br#"let s = "\u{202E}abc";"#;
    let output = pipe(&["--reject", "bidi-controls@1", "-", "--json"], escaped);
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
        .args(["compare", a_s, b_s, "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "pass");

    std::fs::write(&b, b"ok\xFF\x81").unwrap();
    let output = command()
        .args(["compare", a_s, b_s, "--json"])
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
        .args(["compare", a_s, b_s, "--detail", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("first_difference").num(), 4);
    assert_eq!(report.field("before_source").text(), "abcd");
    assert_eq!(report.field("after_source").text(), "abcdef");

    let _ = std::fs::remove_file(a);
    let _ = std::fs::remove_file(b);
}

#[test]
fn every_operation_reports_an_input_over_its_cap_as_not_evaluated() {
    let file = temp_file("over-cap");
    std::fs::write(&file, b"hello world\n").unwrap();
    let f = file.to_str().unwrap();
    let cap = ["--input-bytes", "4", "--detail", "--json"];

    for (args, operation, label, name) in [
        (&[f][..], "inspect", None, f),
        (&["measure", f][..], "measure", None, "measure"),
        (&["anatomy", f][..], "anatomy", None, "anatomy"),
        (
            &["explain", "--reject", "controls@1", f][..],
            "explain",
            Some("Selected checks (rejects controls@1)"),
            "explain",
        ),
        (
            &["--field", "prose@1", "--allow", "latin-text@1", f][..],
            "admit",
            Some("prose@1 (latin-text@1)"),
            "prose@1 (latin-text@1)",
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
        assert_eq!(report.field("limit").num(), 4);
        assert!(report.get("error").is_none());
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
        // The headline names the input over the cap and the flag that raises it.
        let stdout = text(&human);
        let subject = if name == "compare" {
            format!("before \"{f}\"")
        } else {
            format!("\"{f}\"")
        };
        assert!(
            stdout.to_lowercase().contains(&format!(
                "{name}: not evaluated ({subject} is longer than the 4-byte input cap; to check \
                 it, raise the cap with --input-bytes n)"
            )),
            "{stdout}"
        );
    }

    let _ = std::fs::remove_file(file);
}

#[test]
fn an_operation_that_needs_more_storage_than_its_cap_stops_with_no_result() {
    let input = b"a\r\nb";
    for (args, operation, label) in [
        (
            &["--repair", "cr@1"][..],
            "admit",
            "Selected checks (repairs cr@1)",
        ),
        (
            &["--field", "prose@1", "--allow", "latin-text@1"][..],
            "admit",
            "prose@1 (latin-text@1)",
        ),
        (
            &["explain", "--repair", "cr@1"][..],
            "explain",
            "Selected checks (repairs cr@1)",
        ),
    ] {
        let json = pipe(
            &[args, &["--storage-bytes", "0", "--detail", "--json"]].concat(),
            input,
        );
        assert_eq!(json.status.code(), Some(3), "{args:?}");
        let report = Json::parse(&json.stdout);
        assert_eq!(report.field("operation").text(), operation);
        assert_eq!(report.field("label").text(), label);
        assert_eq!(report.field("outcome").text(), "stopped");
        assert_eq!(report.field("error").text(), "storage_capacity");
        assert_eq!(report.field("limit").num(), 0);
        for detail in ["source", "output", "accepted", "refusal", "policy"] {
            assert!(report.get(detail).is_none(), "{args:?} {detail}");
        }

        let human = pipe(&[args, &["--storage-bytes", "0"]].concat(), input);
        assert_eq!(human.status.code(), Some(3));
        let stdout = text(&human);
        assert!(
            stdout
                .to_lowercase()
                .contains("stopped (needs more storage than its 0-byte cap)"),
            "{stdout}"
        );

        // The default storage cap completes the same check.
        let full = pipe(args, input);
        assert_eq!(full.status.code(), Some(0), "{args:?}");
    }
}

#[test]
fn completed_checks_show_source_and_output_detail() {
    let output = pipe(&["--repair", "cr@1", "--detail", "--json"], b"ab\rcd");
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("source").text(), "ab\\u{000D}cd");
    assert_eq!(report.field("output").text(), "ab\ncd");

    let human = pipe(&["--repair", "cr@1", "--detail"], b"ab\rcd");
    assert!(
        text(&human).ends_with("  Source \"-\"  ab\\u{000D}cd\n  Output  ab\\u{000A}cd\n"),
        "{}",
        text(&human)
    );
}

#[test]
fn edits_check_before_writing_and_the_output_cap_bounds_written_bytes() {
    let output = pipe(
        &["--repair", "cr@1", "--reject", "line-breaks@1", "--write"],
        b"a\rb",
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(
        stderr.starts_with(
            "Selected checks (repairs cr@1, rejects line-breaks@1): refused (line-breaks@1"
        ),
        "{stderr}"
    );

    // Output longer than the output cap is not written, whether the engine materializes it
    // (a repair) or the CLI writes the input as accepted.
    for (args, input) in [
        (&["--repair", "non-nfc@1"][..], "Cafe\u{0301}".as_bytes()),
        (&["--reject", "controls@1"][..], b"abcd"),
    ] {
        let output = pipe(&[args, &["--output-bytes", "3", "--write"]].concat(), input);
        assert_eq!(output.status.code(), Some(3));
        assert!(output.stdout.is_empty());
        let stderr = std::str::from_utf8(&output.stderr).unwrap();
        assert!(
            stderr.contains("stopped (needs more output than its 3-byte cap)"),
            "{stderr}"
        );
    }
}

/// A refusal of five controls, whose full report with `--detail` lists them all.
const CONTROLS: &[u8] = b"\x01\x02\x03\x04\x05abc";
const CONTROLS_ARGS: [&str; 4] = ["--reject", "controls@1", "--detail", "--json"];

#[test]
fn a_report_over_the_output_cap_cuts_optional_detail_and_says_so() {
    let full = pipe(&CONTROLS_ARGS, CONTROLS);
    assert_eq!(full.status.code(), Some(1));
    let whole = Json::parse(&full.stdout);
    assert!(whole.get("cut").is_none());
    assert_eq!(violations(&whole).len(), 5);

    let cap = (full.stdout.len() - 1).to_string();
    let cut = pipe(
        &[&CONTROLS_ARGS[..], &["--output-bytes", &cap]].concat(),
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
        "Selected checks (rejects controls@1)"
    );
    assert_eq!(report.field("path").text(), "-");
    let policy = report.field("policy");
    assert!(policy.field("policy_string").text().starts_with("tp1:"));
    assert_eq!(policy.field("edition").text(), "u18.0.0-e18.0-cldr49-r1");
    // Optional fields go first: the source, the refused value, the decoded policy.
    assert!(policy.get("rules").is_none());
    assert!(report.get("source").is_none());
    assert!(report.field("refusal").get("diagnostic").is_none());
    assert_eq!(violations(&report).len(), 5);

    // Then further violations. Where admission failed, the exact counts, the total and the
    // first violation stay.
    let cap = (cut.stdout.len() - 1).to_string();
    let cut = pipe(
        &[&CONTROLS_ARGS[..], &["--output-bytes", &cap]].concat(),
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
    let args = ["--repair", "cr@1", "--json"];
    let full = pipe(&args, input);
    let cap = (full.stdout.len() - 1).to_string();
    let cut = pipe(&[&args[..], &["--output-bytes", &cap]].concat(), input);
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
    let human_args = ["--reject", "controls@1", "--detail"];
    let full = pipe(&human_args, CONTROLS);
    let cap = (full.stdout.len() - 1).to_string();
    let cut = pipe(
        &[&human_args[..], &["--output-bytes", &cap]].concat(),
        CONTROLS,
    );
    assert_eq!(cut.status.code(), Some(1));
    let stdout = text(&cut);
    assert!(
        stdout.starts_with(
            "Selected checks (rejects controls@1): refused (controls@1 matched START OF HEADING (U+0001) at bytes 0..1) | edition"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("  Refused at the candidate check: 5 violations (controls@1 5)\n"),
        "{stdout}"
    );
    assert!(
        stdout.ends_with(&format!("  (report cut to the {cap}-byte output cap)\n")),
        "{stdout}"
    );
    assert!(!stdout.contains("Source"), "{stdout}");
}

#[test]
fn a_cap_too_small_for_the_mandatory_parts_stops_with_the_output_capacity_error() {
    let output = pipe(
        &[&CONTROLS_ARGS[..], &["--output-bytes", "200"]].concat(),
        CONTROLS,
    );
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "stopped");
    assert_eq!(report.field("error").text(), "output_capacity");
    assert_eq!(report.field("limit").num(), 200);
    assert_eq!(
        report.field("label").text(),
        "Selected checks (rejects controls@1)"
    );
    assert!(report.get("refusal").is_none());

    // When even that does not fit, JSON is the error alone, past the cap, so a program always
    // reads a document; a human headline goes to standard error.
    let tiny = pipe(
        &[&CONTROLS_ARGS[..], &["--output-bytes", "30"]].concat(),
        CONTROLS,
    );
    assert_eq!(tiny.status.code(), Some(3));
    assert_minimal_stop(&tiny.stdout, "admit", 30);
    assert!(tiny.stderr.is_empty());
    let human: Vec<&str> = CONTROLS_ARGS
        .iter()
        .copied()
        .filter(|arg| *arg != "--json")
        .collect();
    let tiny = pipe(&[&human[..], &["--output-bytes", "30"]].concat(), CONTROLS);
    assert_eq!(tiny.status.code(), Some(3));
    assert!(tiny.stdout.is_empty());
    assert_eq!(
        std::str::from_utf8(&tiny.stderr).unwrap(),
        "Selected checks (rejects controls@1): stopped (needs more output than its 30-byte cap)\n"
    );
}

/// The output capacity error alone, which a JSON report is when nothing else fits its cap.
fn assert_minimal_stop(stdout: &[u8], operation: &str, cap: usize) {
    let report = Json::parse(stdout);
    let Json::Object(fields) = &report else {
        panic!("expected an object")
    };
    let keys: Vec<&str> = fields.keys().map(String::as_str).collect();
    assert_eq!(keys, ["error", "limit", "operation", "outcome", "schema"]);
    assert_eq!(report.field("operation").text(), operation);
    assert_eq!(report.field("outcome").text(), "stopped");
    assert_eq!(report.field("error").text(), "output_capacity");
    assert_eq!(report.field("limit").num(), cap);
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
                &[&args[..], &["--output-bytes", &cap_arg]].concat(),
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
                Some(3) => assert_eq!(report.field("error").text(), "output_capacity"),
                other => panic!("exit {other:?} at cap {cap}"),
            }
        }
    }
}

#[test]
fn findings_bound_each_list_and_a_capped_list_reads_truncated() {
    let output = pipe(
        &["--reject", "controls@1", "--findings", "1", "--detail"],
        b"\x01\x02",
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output).contains("  1 further violation not listed\n"),
        "{}",
        text(&output)
    );

    let capped = Json::parse(
        &pipe(
            &["--reject", "controls@1", "--findings", "1", "--json"],
            b"\x01\x02",
        )
        .stdout,
    );
    let listed = capped.field("refusal").field("violations");
    assert_eq!(listed.field("items").list().len(), 1);
    assert_eq!(listed.field("total").num(), 2);
    assert_eq!(listed.field("truncated"), &Json::Bool(true));
    assert!(capped.get("cut").is_none());

    let inspected = Json::parse(&pipe(&["--findings", "1", "--json"], b"\x01\x02").stdout);
    let locations = inspected.field("review").field("locations");
    assert_eq!(locations.field("items").list().len(), 1);
    assert_eq!(locations.field("total").num(), 2);
    assert_eq!(locations.field("truncated"), &Json::Bool(true));
    // The human report says how many warning locations it showed.
    let human = pipe(&["--findings", "1", "--detail"], b"\x01\x02");
    assert!(
        text(&human).contains("  1 of 2 warning locations shown\n"),
        "{}",
        text(&human)
    );

    let whole = Json::parse(&pipe(&["--findings", "2", "--json"], b"\x01\x02").stdout);
    assert_eq!(
        whole.field("review").field("locations").field("truncated"),
        &Json::Bool(false)
    );
}

#[test]
fn reports_keep_the_first_violation_at_zero_findings() {
    for (args, input) in [
        (
            &["--reject", "bidi-controls@1"][..],
            "a\u{202E}b".as_bytes(),
        ),
        (&["--reject", "controls@1"][..], b"a\x01b"),
        (&["--limit", "bytes=1"][..], b"ab"),
    ] {
        let output = pipe(&[args, &["--findings", "0", "--json"]].concat(), input);
        assert_eq!(output.status.code(), Some(1));
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("outcome").text(), "refuse");
        assert_eq!(violations(&report).len(), 1, "{args:?}");
        assert_eq!(report.field("refusal").field("counts").list().len(), 1);
    }
    let output = pipe(
        &["target", "terminal-paste", "-", "--findings", "0", "--json"],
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
            &["--repair", "non-nfc@1", "--limit", "bytes=2"][..],
            "e\u{0301}x".as_bytes(),
            "bytes",
            2,
            3,
        ),
    ] {
        let output = pipe(&[args, &["--json"]].concat(), input);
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
        &["--reject", "controls@1", "--limit", "bytes=2", "--json"],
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
    // cr@1 changes \r to \n, then line-breaks@1 refuses the repaired newline.
    let output = pipe(
        &[
            "--repair",
            "cr@1",
            "--reject",
            "line-breaks@1",
            "--detail",
            "--json",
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
        (&["--json=1", file][..], "--json takes no value"),
        (
            &["measure", "--policy-string", "prose@1:any", file][..],
            "measure does not take a policy, but --policy-string was given",
        ),
        (
            &["target", "terminal-paste", "--reject", "controls@1", file][..],
            "target does not take a policy, but --reject was given",
        ),
        (
            &["--reject", "controls@1", file, file][..],
            "a policy check takes one input path, but got 2",
        ),
        (&[file, file][..], "expected one input path, but got 2"),
        (&["ANATOMY", file][..], "did you mean anatomy?"),
        (
            &["clean", file][..],
            "unknown operation \"clean\" (operations:",
        ),
        (&["target", "web", file][..], "unknown target \"web\""),
        (
            &["--reject", "invisibles", file][..],
            "did you mean invisibles@1?",
        ),
        (
            &["--reject", "bogus@1", file][..],
            "text-inspect --help lists the rules",
        ),
        (
            &["--field", "prose@2", file][..],
            "expected label@1, prose@1 or source@1",
        ),
        (&["--allow", "latin", file][..], "latin-text@1"),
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
            &["--write", "--detail", "--repair", "cr@1", file][..],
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
            &["--storage-bytes", "0", "target", "terminal-output", file][..],
            "target terminal-output does not take --storage-bytes",
        ),
        (
            &["target", "terminal", file][..],
            "unknown target \"terminal\" (targets: terminal-output, terminal-paste)",
        ),
        (
            &["--require-unchanged", file][..],
            "--require-unchanged requires a policy check",
        ),
        (&["help", "bogus"][..], "no help page for \"bogus\""),
    ] {
        let stderr = usage_error(args);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }

    // A truncated pinned string is blamed on its missing end, a changed one on its checksum.
    let pinned = text(
        &command()
            .args(["--print-policy-string", "--policy-string", "prose@1:any"])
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
    let later = body.replacen("u18.0.0-e18.0-cldr49-r1", "u99.0.0-e99.0-cldr99-r1", 1);
    let unavailable = format!("{later}:{}", &sha256::sha256_hex(later.as_bytes())[..16]);
    let stderr = usage_error(&["--policy-string", &unavailable, file]);
    assert!(
        stderr.contains("edition \"u99.0.0-e99.0-cldr99-r1\" is not installed in this build (installed: u18.0.0-e18.0-cldr49-r1)"),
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
        &["--findings=0", "--json", "--input-bytes=8", "-"],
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
        text(&output)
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
        .filter(|line| line.starts_with(' '))
        .map(|line| {
            line.split_whitespace()
                .skip_while(|&word| word == "*")
                .collect()
        })
        .collect();
    for (id, title) in [
        ("bidi-controls@1", "Direction controls"),
        ("paste-debris@1", "Hidden paste characters"),
        ("prose@1", "Multiline prose"),
        ("latin-text@1", "Latin text"),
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
    let policy = command()
        .args([
            "--print-policy-string",
            "--field",
            "label@1",
            "--allow",
            "latin-text@1",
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
            &[&["help", "policy"][..], &["--field", "prose@1", "-h"]],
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
        let examples: Vec<&str> = page
            .lines()
            .skip_while(|line| *line != "Examples:")
            .skip(1)
            .take_while(|line| line.starts_with("  "))
            .collect();
        assert!((2..=4).contains(&examples.len()), "{topic}: {examples:?}");
        for example in examples {
            // The command after any pipe into it, without a redirection of its output.
            let command_line = example.rsplit("| ").next().unwrap();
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
        .args(["--print-policy-string", "--policy-string", "prose@1:any"])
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
            "prose@1:any\n".to_owned(),
            "a policy file holds a pinned tp1: string",
        ),
    ] {
        std::fs::write(&file, &contents).unwrap();
        let stderr = usage_error(&["--policy", file.to_str().unwrap(), input.to_str().unwrap()]);
        assert!(stderr.contains(expected), "{contents:?}: {stderr}");
    }
}

#[test]
fn reports_say_what_they_count_and_what_left_entries_out() {
    // A limit gives the measured length and its bound, not a count of one.
    let output = pipe(
        &["--limit", "graphemes=2", "--limit", "bytes=1..", "-"],
        b"abc",
    );
    assert!(
        text(&output).contains("1 violation (graphemes: 3, maximum 2)\n"),
        "{}",
        text(&output)
    );
    let output = pipe(
        &["--limit", "scalars=..1", "--limit", "utf16=1", "-"],
        b"ab",
    );
    assert!(
        text(&output).contains("2 violations (scalars: 2, maximum 1; utf16: 2, maximum 1)\n"),
        "{}",
        text(&output)
    );

    // The pass headline counts the output; inspect and anatomy count the input.
    let output = pipe(&["--repair", "non-nfc@1", "-"], "e\u{0301}".as_bytes());
    assert!(text(&output).starts_with("Selected checks (repairs non-nfc@1): accepted with 1 repair (the output differs) | output 2 bytes,"));
    let output = pipe(&["-"], "e\u{0301}".as_bytes());
    assert!(text(&output).starts_with("standard input: no inspection warnings\n  UTF-8, 1 character, 1 line\n  Typography: Not in NFC (1)\n"));

    // A refusal keeps its first 64 violations whatever --findings asks for, and says so.
    let many = "\u{202E}".repeat(100);
    let output = pipe(
        &[
            "--detail",
            "--findings",
            "200",
            "--reject",
            "bidi-controls@1",
            "-",
        ],
        many.as_bytes(),
    );
    assert!(
        text(&output)
            .contains("\n  36 further violations not listed (a refusal keeps its first 64)\n"),
        "{}",
        text(&output)
    );
    let output = pipe(
        &[
            "--detail",
            "--findings",
            "10",
            "--reject",
            "bidi-controls@1",
            "-",
        ],
        many.as_bytes(),
    );
    assert!(text(&output).contains("\n  90 further violations not listed\n"));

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
        &["explain", "--range", "0..1", "--repair", "cr@1", "-"],
        "\u{00E9}a".as_bytes(),
    );
    assert!(
        text(&output).contains("  (ends inside a scalar)\n"),
        "{}",
        text(&output)
    );
}

#[test]
fn utf16_input_gets_a_hint_and_explain_names_its_units() {
    let utf16 = b"\xFF\xFEh\0i\0\n\0";
    for args in [&["-"][..], &["--reject", "controls@1", "-"]] {
        let output = pipe(args, utf16);
        assert_eq!(output.status.code(), Some(1));
        assert!(
            text(&output).contains(
                "\n  looks like UTF-16LE (byte-order mark); use anatomy or explain with --encoding utf16le\n"
            ),
            "{args:?}: {}",
            text(&output)
        );
    }
    let output = pipe(&["-"], b"\xFE\xFF\0h");
    assert!(text(&output).contains("looks like UTF-16BE"));
    let output = pipe(&["-"], b"a\xFF\xFE");
    assert!(!text(&output).contains("looks like"));

    let output = pipe(
        &[
            "explain",
            "--encoding",
            "utf16le",
            "--repair",
            "paste-debris@1",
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
        "compare: not evaluated (after \"{}\" is longer than the 5-byte input cap; to check it, \
         raise the cap with --input-bytes N)\n",
        long.to_str().unwrap()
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
        "compare: bytes differ at byte 5 (after ends there; before is 6 bytes)\n"
    );
    let output = command()
        .args(["compare", "--json"])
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
    let output = run_with_stdin_open(&["--input-bytes", "4", "--json"], b"12345");
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "not-evaluated");
    assert_eq!(report.field("limit").num(), 4);
}

#[test]
fn json_reports_custom_actions_with_original_ranges() {
    let output = pipe(
        &[
            "--repair",
            "cr@1",
            "--repair",
            "non-nfc@1",
            "--reject",
            "controls-except-tab-lf@1",
            "--detail",
            "--json",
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
    for args in [
        &["bad\x1Bname"][..],
        &["facts", "bad\x1Bname"][..],
        &["facts", "--samples", "bad\x1Bname"][..],
        &["facts", "--edition", "bad\x1Bname"][..],
    ] {
        let output = pipe(args, b"");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let stderr = std::str::from_utf8(&output.stderr).unwrap();
        assert!(
            stderr.contains(r#""bad\u{001B}name""#),
            "{args:?}: {stderr}"
        );
        assert!(!stderr.contains('\x1B'));
    }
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
        let output = command().arg("--json").arg(&file).output().unwrap();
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
        .args(["--input-bytes", "200000", "--repair", "cr@1", "--write"])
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
    // --field label@1 --unrestricted passes multilingual display names and refuses violations.
    for input in [
        "𠮷田",
        "Kalāʻau",
        "สวัสดี\u{200B}ครับ",
        "#\u{FE0F}\u{20E3}",
        "𠮷\u{3000}田",
    ] {
        let output = pipe(
            &["--field", "label@1", "--unrestricted", "--json"],
            input.as_bytes(),
        );
        assert_eq!(output.status.code(), Some(0), "label@1 on {input:?}");
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("label").text(), "label@1");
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
        ("p\u{0430}ypal", "mixed-script-words@1"),
        ("a\u{2800}b", "blank-substitutes@1"),
        ("a\tb", "controls-except-lf@1"),
        ("!\u{0301}", "detached-marks@1"),
        ("a\u{3000}b", "nonstandard-separators@1"),
    ] {
        let output = pipe(
            &["--field", "label@1", "--unrestricted", "--json"],
            input.as_bytes(),
        );
        assert_eq!(
            output.status.code(),
            Some(1),
            "label@1 refusal on {input:?}"
        );
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("outcome").text(), "refuse");
        assert_eq!(counted_rules(&report), [expected_rule], "{input:?}");
    }

    // --field prose@1 --unrestricted passes multiline prose and refuses "a \u{0301} \n".
    let prose_pass = pipe(
        &["--field", "prose@1", "--unrestricted", "--detail", "--json"],
        "𠮷田\nKalāʻau\nสวัสดี\u{200B}ครับ".as_bytes(),
    );
    assert_eq!(prose_pass.status.code(), Some(0));
    let report = Json::parse(&prose_pass.stdout);
    assert_eq!(report.field("label").text(), "prose@1");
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
        &["--field", "prose@1", "--unrestricted", "--json"],
        "a \u{0301} \n".as_bytes(),
    );
    assert_eq!(prose_refuse.status.code(), Some(1));
    let report = Json::parse(&prose_refuse.stdout);
    assert_eq!(counted_rules(&report), ["detached-marks@1"]);

    // --field prose@1 --allow latin-text@1 accepts Hawaiian ʻokina and reports latin-text@1.
    let latin_v1 = pipe(
        &["--field", "prose@1", "--allow", "latin-text@1", "--json"],
        "Kalāʻau\r\n".as_bytes(),
    );
    assert_eq!(latin_v1.status.code(), Some(0));
    let report = Json::parse(&latin_v1.stdout);
    assert_eq!(report.field("label").text(), "prose@1 (latin-text@1)");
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
    let label = text_policy::PolicyBuilder::new(text_policy::Edition::U18_0_2026)
        .preset(text_policy::PresetId::LABEL_V1)
        .repertoire(text_policy::Repertoire::unrestricted())
        .build()
        .unwrap();
    std::fs::write(&policy_path, label.as_str()).unwrap();
    let policy_str = policy_path.to_str().unwrap();

    for (args, expected_err) in [
        (
            &[
                "--field",
                "label@1",
                "--unrestricted",
                "--allow",
                "latin-text@1",
            ][..],
            "--unrestricted cannot be combined with --allow",
        ),
        (
            &["--policy", policy_str, "--unrestricted"][..],
            "--policy cannot be combined",
        ),
    ] {
        let output = pipe(args, b"");
        assert_eq!(output.status.code(), Some(2), "args {args:?}");
        let stderr = std::str::from_utf8(&output.stderr).unwrap();
        assert!(
            stderr.contains(expected_err),
            "expected `{expected_err}` in stderr `{stderr}` for args {args:?}"
        );
    }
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

    let json_out = pipe(&["anatomy", "--json"], input);
    assert_eq!(json_out.status.code(), Some(0));
    let report = Json::parse(&json_out.stdout);
    assert_eq!(report.field("schema").num(), 8);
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
    let ar_json = pipe(&["anatomy", "--json"], &arabic);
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
    let zwj_json = pipe(&["anatomy", "--json"], zwj);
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
    let out = pipe(&["anatomy", "--json"], bad_utf8);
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
    let out = pipe(&["anatomy", "--encoding", "utf16le", "--json"], &bad_u16le);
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
    let out = pipe(&["anatomy", "--encoding", "utf16be", "--json"], &ok_u16be);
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
    let out = pipe(&["anatomy", "--range", "1..3", "--json"], input);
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
    let out = pipe(&["anatomy", "--input-bytes", "3", "--json"], b"abcdef");
    assert_eq!(out.status.code(), Some(3));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("outcome").text(), "not-evaluated");
    assert_eq!(report.field("limit").num(), 3);
    assert!(report.get("decode_status").is_none());
}

#[test]
fn explain_reports_pass_repairs_no_single_interval_refuse_and_stops() {
    // 1. PASS with non-nfc@1 repair on "e\u{0301}"
    let nfd = "e\u{0301}".as_bytes();
    let human = pipe(&["explain", "--repair", "non-nfc@1"], nfd);
    assert_eq!(human.status.code(), Some(0));
    assert_eq!(
        text(&human),
        "explain: PASS | Selected checks (repairs non-nfc@1) | u18.0.0-e18.0-cldr49-r1\n\
         \x20 counts   output 2 bytes, 1 scalar, 1 UTF-16 unit, 1 grapheme cluster\n\
         \x20 accepted [0..2)  \"\\u{00E9}\"\n\
         \x20 repair   non-nfc@1 (spelling) | orig [0..3) -> pass [0..3) -> output [0..2)\n\
         \x20          original hex: 65 CC 81 -> accepted hex: C3 A9 | replacement: \"\\u{00E9}\"\n"
    );

    let json = pipe(&["explain", "--repair", "non-nfc@1", "--json"], nfd);
    assert_eq!(json.status.code(), Some(0));
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("schema").num(), 8);
    assert_eq!(report.field("operation").text(), "explain");
    assert_eq!(
        report.field("label").text(),
        "Selected checks (repairs non-nfc@1)"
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

    // 2. PASS with outer-whitespace@1 -> explicit no-single-interval (never claiming deletion)
    let ws = b" a ";
    let ws_human = pipe(&["explain", "--repair", "outer-whitespace@1"], ws);
    assert_eq!(ws_human.status.code(), Some(0));
    let ws_stdout = text(&ws_human);
    assert!(ws_stdout.contains("no-single-interval"), "{ws_stdout}");
    assert!(!ws_stdout.contains("deleted"), "{ws_stdout}");

    let ws_json = pipe(&["explain", "--repair", "outer-whitespace@1", "--json"], ws);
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
            "controls@1",
            "--reject",
            "bidi-controls@1",
            "--range",
            "2..5",
            "--detail",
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
        "explain: REFUSE (controls@1 matched BELL (U+0007) at bytes 1..2) | Selected checks (rejects bidi-controls@1, rejects \
         controls@1) \
         | u18.0.0-e18.0-cldr49-r1\n\
         \x20 refused  at the candidate check: 2 violations (bidi-controls@1 1; controls@1 1)\n\
         \x20 range    [2..5)  hex: E2 80 AE  \"\\u{202E}\"\n\
         \x20 violation [2..5)  bidi-controls@1 matched RIGHT-TO-LEFT OVERRIDE (U+202E) [in range]\n\
         \x20          original hex: E2 80 AE\n\
         \x20 1 violation outside --range\n\
         \x20 Refused value at the candidate check  a\\u{0007}\\u{202E}b\n\
         \x20 Source \"-\"  a\\u{0007}\\u{202E}b\n"
    );

    let ref_json = pipe(
        &[
            "explain",
            "--reject",
            "controls@1",
            "--reject",
            "bidi-controls@1",
            "--json",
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
        "bidi-controls@1"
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
        "--field",
        "prose@1",
        "--allow",
        "latin-text@1",
        "--storage-bytes",
        "0",
    ];
    let stop_out = pipe(&stop_args, b"hello\r\nworld");
    assert_eq!(stop_out.status.code(), Some(3));
    assert_eq!(
        text(&stop_out),
        "explain: STOPPED (needs more storage than its 0-byte cap)\n"
    );

    let stop_json = pipe(
        &[&stop_args[..], &["--detail", "--json"]].concat(),
        b"hello\r\nworld",
    );
    assert_eq!(stop_json.status.code(), Some(3));
    let stop_r = Json::parse(&stop_json.stdout);
    assert_eq!(stop_r.field("outcome").text(), "stopped");
    assert_eq!(stop_r.field("error").text(), "storage_capacity");
    assert_eq!(stop_r.field("limit").num(), 0);
    assert!(stop_r.get("accepted").is_none());
    assert!(stop_r.get("source").is_none());

    // 5. Missing policy selector or invalid range -> exit 2 usage error
    let no_pol = pipe(&["explain"], b"hello");
    assert_eq!(no_pol.status.code(), Some(2));
    let bad_range = pipe(
        &["explain", "--repair", "non-nfc@1", "--range", "10..20"],
        b"hi",
    );
    assert_eq!(bad_range.status.code(), Some(2));

    // 6. An input over --input-bytes -> NOT EVALUATED exit 3, even with an out-of-bounds range
    let ib_out = pipe(
        &[
            "explain",
            "--repair",
            "non-nfc@1",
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
            "explain: NOT EVALUATED (standard input is longer than the 2-byte input cap; to \
             check it, raise the cap with --input-bytes N)"
        ),
        "{ib_stdout}"
    );

    // 7. UTF-16LE explain with non-nfc@1 repair keeps original UTF-16LE byte ranges and hex
    let u16le_nfd = [0x65, 0x00, 0x01, 0x03]; // "e\u{0301}" in UTF-16LE
    let u16_args = ["explain", "--encoding", "utf16le", "--repair", "non-nfc@1"];
    let u16_json = pipe(&[&u16_args[..], &["--json"]].concat(), &u16le_nfd);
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
        text(&u16_human).contains("original hex: 65 00 01 03 -> accepted hex: C3 A9"),
        "{}",
        text(&u16_human)
    );
}

#[test]
fn explain_gives_the_refused_value_only_with_detail() {
    let medium = b"abcdefgh\x01ijklmnop";
    let full = pipe(
        &["explain", "--reject", "controls@1", "--detail", "--json"],
        medium,
    );
    assert_eq!(full.status.code(), Some(1));
    let full_r = Json::parse(&full.stdout);
    assert_eq!(full_r.field("source").text(), "abcdefgh\\u{0001}ijklmnop");
    let diagnostic = full_r.field("refusal").field("diagnostic");
    assert_eq!(diagnostic.field("at").field("stage").text(), "candidate");
    assert_eq!(diagnostic.field("text").text(), "abcdefgh\u{1}ijklmnop");

    let plain = pipe(&["explain", "--reject", "controls@1", "--json"], medium);
    assert_eq!(plain.status.code(), Some(1));
    let plain_r = Json::parse(&plain.stdout);
    assert!(plain_r.field("refusal").get("diagnostic").is_none());
    assert!(plain_r.get("source").is_none());

    // An output cap too small for any report gives the capacity error alone.
    let capped = pipe(
        &[
            "explain",
            "--reject",
            "controls@1",
            "--output-bytes",
            "16",
            "--json",
        ],
        medium,
    );
    assert_eq!(capped.status.code(), Some(3));
    assert_minimal_stop(&capped.stdout, "explain", 16);
    let capped = pipe(
        &["explain", "--reject", "controls@1", "--output-bytes", "16"],
        medium,
    );
    assert_eq!(capped.status.code(), Some(3));
    assert!(capped.stdout.is_empty());
    assert_eq!(
        std::str::from_utf8(&capped.stderr).unwrap(),
        "explain: STOPPED (needs more output than its 16-byte cap)\n"
    );
}

#[test]
fn anatomy_bounds_massive_grapheme_excerpt_and_respects_zero_findings() {
    let mut cluster = String::from("a");
    for _ in 0..80 {
        cluster.push('\u{0301}');
    }
    let out = pipe(&["anatomy", "--json"], cluster.as_bytes());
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
        &["anatomy", "--findings", "0", "--json"],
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

    let prose_latin = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .build()
        .unwrap();
    let pinned = prose_latin.as_str();

    // A pinned string is used as given, with nothing extra on stderr.
    let output = pipe(&["--policy-string", pinned, "--json"], b"Hello");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("label").text(), "prose@1 (latin-text@1)");
    assert_eq!(report.field("policy").field("policy_string").text(), pinned);

    // A short form expands under the newest installed edition to the same pinned string, which
    // stderr records once.
    let output = pipe(
        &["--policy-string", "prose@1:latin-text@1", "--json"],
        b"Hello",
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stderr, format!("policy: {pinned}\n").into_bytes());
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("policy").field("policy_string").text(), pinned);
    assert_eq!(
        report.field("policy").field("edition").text(),
        Edition::newest().unwrap().id()
    );

    let label_3 = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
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
            "label@1:any:bom=strip,graphemes=..3",
        ],
        b"Hello",
    );
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.starts_with("explain: REFUSE"), "{stdout}");
    assert!(
        stdout.lines().next().unwrap().ends_with(
            "| label@1 (at most 3 graphemes) | u18.0.0-e18.0-cldr49-r1 \
                 | strips a byte-order mark"
        ),
        "{stdout}"
    );
    assert_eq!(
        output.stderr,
        format!("policy: {}\n", label_3.as_str()).into_bytes()
    );

    let repair_nfc = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    let output = pipe(
        &["--policy-string", "any:non-nfc@1=repair", "--write"],
        "e\u{0301}".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, "\u{e9}".as_bytes());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with(&format!(
            "policy: {}\nSelected checks (repairs non-nfc@1): accepted with 1 repair",
            repair_nfc.as_str()
        )),
        "{stderr}"
    );

    // --print-policy-string writes the pinned string for any policy selector.
    for args in [
        &[
            "--print-policy-string",
            "--field",
            "prose@1",
            "--allow",
            "latin-text@1",
        ][..],
        &[
            "--print-policy-string",
            "--policy-string",
            "prose@1:latin-text@1",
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
    let strip = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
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
            &["--policy-string", "prose@1:latin-text@1:1529e725d7362276"][..],
            "only a tp1: string carries a checksum",
        ),
        (
            &["--policy-string", "tp1:latin-text@1:1529e725d7362276"][..],
            "expected tp1:EDITION:REPERTOIRE[:SETTINGS]:CHECK",
        ),
        (
            &["--policy-string", "prose@1:any", "--field", "prose@1"][..],
            "--policy-string cannot be combined",
        ),
        (
            &["--policy-string", "prose@1:any", "--policy", "policy.tp1"][..],
            "--policy-string cannot be combined",
        ),
        (
            &[
                "--policy-string",
                "prose@1:any",
                "--policy-string",
                "label@1:any",
            ][..],
            "--policy-string is given twice",
        ),
        (
            &["--print-policy-string"][..],
            "--print-policy-string requires",
        ),
        (
            &[
                "--print-policy-string",
                "--field",
                "prose@1",
                "--unrestricted",
                "--json",
            ][..],
            "--print-policy-string cannot be combined",
        ),
        (
            &[
                "--print-policy-string",
                "--field",
                "prose@1",
                "--unrestricted",
                "in.txt",
            ][..],
            "--print-policy-string takes no input path",
        ),
        (
            &["anatomy", "--policy-string", "prose@1:any"][..],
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
