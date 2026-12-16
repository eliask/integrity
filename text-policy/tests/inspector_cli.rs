#![allow(clippy::panic, clippy::unwrap_used)]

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

#[test]
fn cli_checks_packs_and_reports_the_preset_label_and_pack_ids() {
    let args = [
        "--allow", "latin@1", "--field", "prose@1", "--allow", "latin@1", "--json",
    ];
    let output = pipe(&args, "Hyvää päivää!".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("schema").num(), 5);
    assert_eq!(report.field("operation").text(), "prose@1");
    assert_eq!(report.field("outcome").text(), "pass");
    let policy = report.field("policy");
    assert_eq!(policy.field("semantics").text(), "core@1");
    assert_eq!(policy.field("label").text(), "prose@1");
    assert!(policy.field("limits").list().is_empty());
    assert_eq!(policy.field("bom").text(), "text");
    assert_eq!(policy.field("repertoire").field("mode").text(), "packs");
    let packs = policy.field("repertoire").field("packs").list();
    assert!(packs.iter().map(Json::text).eq(["latin@1"]));

    let output = pipe(&[&args[..], &["--limit", "scalars=2"]].concat(), b"abc");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "prose@1");
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(
        report.field("reason").text(),
        "maximum scalars limit 2 exceeded by 1"
    );
    assert_eq!(
        report.field("deciding_refusal").field("class").text(),
        "max_limit_exceeded"
    );

    let output = pipe(&["--allow", "latin@1", "--json"], "pаri".as_bytes());
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "Custom");
    assert_eq!(report.field("policy").field("label").text(), "Custom");
    let finding = report.field("findings").list().first().unwrap();
    assert_eq!(finding.field("matcher").field("kind").text(), "repertoire");
    assert_eq!(finding.field("attribution").field("span").span(), 1..3);
    assert_eq!(finding.field("name").text(), "CYRILLIC SMALL LETTER A");
    assert_eq!(
        report.field("reason").text(),
        "repertoire@1 matched CYRILLIC SMALL LETTER A (U+0430) outside the selected repertoire"
    );

    let output = pipe(
        &[
            "--field",
            "prose@1",
            "--allow",
            "latin@1",
            "--allow",
            "cjk-limited@1",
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
            .eq(["cjk-limited@1", "latin@1"])
    );
    let finding = report.field("findings").list().first().unwrap();
    assert_eq!(finding.field("attribution").field("span").span(), 5..8);
    assert_eq!(finding.field("name").text(), "IDEOGRAPHIC SPACE");
    assert_eq!(finding.field("kind").text(), "ideographic_space_context");

    // --reject and --repair change single rules of a preset; the label follows the rules.
    let output = pipe(
        &[
            "--field",
            "prose@1",
            "--allow",
            "latin@1",
            "--reject",
            "line-end-whitespace@1",
            "--json",
        ],
        b"a \n",
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "Custom");
    assert_eq!(report.field("policy").field("label").text(), "Custom");
    assert_eq!(
        report
            .field("deciding_refusal")
            .field("target")
            .field("id")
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
    assert_eq!(report.field("operation").text(), "label@1");
    assert_eq!(report.field("policy").field("label").text(), "label@1");

    for (args, reason) in [
        (&["--field", "label@1"][..], "select a repertoire"),
        (&["--allow", "latin"][..], "invalid value"),
    ] {
        let output = pipe(args, b"");
        assert_eq!(output.status.code(), Some(2));
        assert!(
            std::str::from_utf8(&output.stderr)
                .unwrap()
                .contains(reason),
            "expected `{reason}` in stderr `{}`",
            std::str::from_utf8(&output.stderr).unwrap()
        );
    }
}

#[test]
fn cli_loads_policy_files_and_rejects_conflicting_flags() {
    use text_policy::{Action, LimitBounds, PolicyBuilder, PresetId, Repertoire, RuleId, Unit};

    let policy_path = temp_file("policy.tp1");
    let pinned = PolicyBuilder::new(text_policy::Edition::U18_0_2026)
        .repertoire(Repertoire::packs(text_policy::PackId::LATIN_V1.into()))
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
    assert_eq!(report.field("schema").num(), 5);
    assert_eq!(report.field("operation").text(), "Custom");
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("repairs").list().len(), 2);
    let policy = report.field("policy");
    assert_eq!(policy.field("policy_string").text(), pinned.as_str());
    let limits = policy.field("limits").list();
    assert_eq!(limits.len(), 1);
    let graphemes = limits.first().unwrap();
    assert_eq!(graphemes.field("unit").text(), "graphemes");
    assert_eq!(graphemes.field("min").num(), 2);
    assert_eq!(graphemes.field("max").num(), 5);

    // Min limit not met via --policy file.
    let output = pipe(&["--policy", path_str, "--json"], b"x");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("deciding_refusal").field("class").text(),
        "min_limit_not_met"
    );
    assert_eq!(
        report
            .field("deciding_refusal")
            .field("target")
            .field("kind")
            .text(),
        "min_limit"
    );

    // A policy file may end with one newline, and a preset's policy reports the preset.
    let label = PolicyBuilder::new(text_policy::Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(text_policy::PackId::LATIN_V1.into()))
        .build()
        .unwrap();
    std::fs::write(&policy_path, format!("{label}\n")).unwrap();
    let output = pipe(&["--policy", path_str, "--json"], b"Hello");
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "label@1");
    assert_eq!(report.field("policy").field("label").text(), "label@1");

    // Conflicting flags and double-stdin are rejected with exit code 2.
    for (args, expected) in [
        (
            &["--policy", path_str, "--field", "label@1"][..],
            "--policy cannot be combined",
        ),
        (
            &["--policy", path_str, "--allow", "latin@1"][..],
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
fn measure_operation_reports_counts_and_invalid_encoding_exhaustion() {
    let output = pipe(&["measure", "--json"], "Cafe\u{0301}".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("schema").num(), 5);
    assert_eq!(report.field("operation").text(), "measure");
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("counts").field("bytes").num(), 6);
    assert_eq!(report.field("counts").field("scalars").num(), 5);
    assert_eq!(report.field("counts").field("utf16_units").num(), 5);
    assert_eq!(report.field("counts").field("graphemes").num(), 4);

    let output = pipe(&["measure", "--json"], b"ok\xFF");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "measure");
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(report.field("counts"), &Json::Null);
    assert_eq!(report.field("attribution").field("span").span(), 2..3);

    let output = pipe(&["measure", "--work", "1", "--json"], b"abcd");
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "incomplete");
    assert_eq!(report.field("exhaustion").text(), "work");
}

#[test]
fn scalar_refusal_headlines_share_the_finding_names() {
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
            &["--allow", "latin@1"][..],
            '一',
            "CJK UNIFIED IDEOGRAPH-4E00",
            "U+4E00",
        ),
    ] {
        let mut buf = [0; 4];
        let text = input.encode_utf8(&mut buf);
        let output = pipe(args, text.as_bytes());
        assert_eq!(output.status.code(), Some(1));
        let stdout = std::str::from_utf8(&output.stdout).unwrap();
        let line = stdout.lines().next().unwrap();
        assert!(line.contains(name), "{line}");
        assert!(line.contains(code), "{line}");
        let json = pipe(&[args, &["--json"]].concat(), text.as_bytes());
        assert_eq!(json.status.code(), Some(1));
        let report = Json::parse(&json.stdout);
        assert!(report.field("reason").text().contains(name));
        assert_eq!(
            report
                .field("findings")
                .list()
                .first()
                .unwrap()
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
    assert_eq!(report.field("input_counts").field("scalars").num(), 5);
    assert_eq!(report.field("output_counts").field("scalars").num(), 4);
    assert_eq!(report.field("output_counts").field("bytes").num(), 5);
    assert_eq!(report.field("repairs").list().len(), 1);

    // Zero findings cap drops detailed findings while preserving output counts.
    let json = pipe(
        &["--repair", "non-nfc@1", "--findings", "0", "--json"],
        input,
    );
    assert_eq!(json.status.code(), Some(0));
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("output_counts").field("bytes").num(), 5);

    let output = pipe(&["--repair", "non-nfc@1", "--write"], input);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, "Café".as_bytes());
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(stderr.starts_with("Custom: pass"));
}

#[test]
fn refused_multiline_candidate_reports_counts_when_work_allows() {
    let input = b"a\r\nb\x01";
    let args = [
        "--field", "prose@1", "--allow", "latin@1", "--detail", "--json",
    ];
    let output = pipe(&args, input);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(report.field("input_counts").field("bytes").num(), 5);
    assert_eq!(report.field("candidate_counts").field("bytes").num(), 4);
    assert_eq!(report.field("output_counts"), &Json::Null);
    assert_eq!(
        report.field("refused_candidate").text(),
        "a\\u{000A}b\\u{0001}"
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
    let repairs = report.field("repairs").list();
    assert_eq!(repairs.len(), 4);
    assert!(repairs.iter().all(|rec| {
        rec.get("rule").is_some()
            && rec.get("pass_input_range").is_some()
            && rec.get("attribution").is_some()
            && rec.get("final_span").is_some()
    }));
    assert_eq!(report.field("output").text(), "x\\u{000A} y");
}

#[test]
fn report_headlines_and_json_match_golden_output() {
    for (args, file, name) in [
        (&["--detail"][..], "arabic.input", "arabic"),
        (
            &["--detail", "target", "code-bidi"][..],
            "bidi.input",
            "bidi",
        ),
        (
            &["--detail", "--reject", "tag-payloads@1"][..],
            "tags.input",
            "tags",
        ),
        (&["--detail", "target", "terminal"][..], "pdf.input", "pdf"),
    ] {
        let mut text_cmd = command();
        text_cmd.current_dir(FIXTURES);
        text_cmd.args(args).arg(file);
        let text = text_cmd.output().unwrap();
        let expected_text = std::fs::read_to_string(format!("{FIXTURES}/{name}.stdout")).unwrap();
        assert_eq!(
            std::str::from_utf8(&text.stdout).unwrap(),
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
    let text = compare_text.output().unwrap();
    assert_eq!(text.status.code(), Some(1));
    assert_eq!(
        std::str::from_utf8(&text.stdout).unwrap(),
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
fn escaped_json_recovers_source_and_uses_original_ranges() {
    let bytes = b"a\xFFb\x1B\xE2\x80\xAE";
    let output = pipe(&["--detail", "--json"], bytes);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(report.field("attribution").field("span").span(), 1..2);
    assert_eq!(report.field("source").text(), "a\\xFFb\\u{001B}\\u{202E}");
    let observations = report.field("observations").list();
    assert_eq!(observations.len(), 3);
    assert_eq!(
        observations.first().unwrap().field("kind").text(),
        "malformed_utf8"
    );
    assert_eq!(
        observations
            .first()
            .unwrap()
            .field("attribution")
            .field("span")
            .span(),
        1..2
    );
    assert_eq!(observations.get(1).unwrap().field("name").text(), "ESCAPE");
    assert_eq!(
        observations
            .get(1)
            .unwrap()
            .field("attribution")
            .field("span")
            .span(),
        3..4
    );
    assert_eq!(
        observations.get(2).unwrap().field("name").text(),
        "RIGHT-TO-LEFT OVERRIDE"
    );
    assert_eq!(
        observations
            .get(2)
            .unwrap()
            .field("attribution")
            .field("span")
            .span(),
        4..7
    );
}

#[test]
fn malformed_utf8_stays_decided_when_the_scan_runs_out_of_budget() {
    let input = b"a\xFFbcd";
    let output = pipe(&["--work", "2", "--detail", "--json"], input);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "refuse");
    assert!(report.field("reason").text().contains("invalid UTF-8"));
    assert_eq!(report.field("attribution").field("span").span(), 1..2);
    assert_eq!(
        report
            .field("sections")
            .field("observations")
            .field("incomplete")
            .text(),
        "work"
    );
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
    assert!(report.get("source").is_none());
}

#[test]
fn code_bidi_refuses_all_literal_controls_including_balanced_isolates() {
    let balanced = "let s = \"\u{2066}abc\u{2069}\";".as_bytes();
    let output = pipe(&["target", "code-bidi", "-", "--json"], balanced);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "code-bidi");
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(
        report
            .field("deciding_refusal")
            .field("target")
            .field("id")
            .text(),
        "bidi-controls@1"
    );

    let escaped = br#"let s = "\u{202E}abc";"#;
    let output = pipe(&["target", "code-bidi", "-", "--json"], escaped);
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "pass");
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
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(report.field("first_difference").num(), 3);

    let _ = std::fs::remove_file(a);
    let _ = std::fs::remove_file(b);
}

#[test]
fn compare_keeps_a_length_decision_when_source_detail_is_unaffordable() {
    let a = temp_file("cmp-len-a");
    let b = temp_file("cmp-len-b");
    std::fs::write(&a, b"abcd").unwrap();
    std::fs::write(&b, b"abcdef").unwrap();
    let a_s = a.to_str().unwrap();
    let b_s = b.to_str().unwrap();

    let output = command()
        .args(["compare", a_s, b_s, "--work", "10", "--detail", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("first_difference").num(), 4);
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
    assert!(report.get("before_source").is_none());
    assert!(report.get("after_source").is_none());

    let _ = std::fs::remove_file(a);
    let _ = std::fs::remove_file(b);
}

#[test]
fn incomplete_json_omits_detailed_source_for_every_report_operation() {
    let file = temp_file("incomplete");
    std::fs::write(&file, b"hello world\n").unwrap();
    let f = file.to_str().unwrap();

    for (args, expected_op) in [
        (&["--work", "2", "--detail", "--json", f][..], "inspect"),
        (
            &["measure", "--work", "2", "--detail", "--json", f][..],
            "measure",
        ),
        (
            &[
                "--field", "prose@1", "--allow", "latin@1", "--work", "2", "--detail", "--json", f,
            ][..],
            "prose@1",
        ),
        (
            &[
                "target",
                "code-bidi",
                "--work",
                "2",
                "--detail",
                "--json",
                f,
            ][..],
            "code-bidi",
        ),
        (
            &["target", "terminal", "--work", "2", "--detail", "--json", f][..],
            "terminal",
        ),
    ] {
        let output = command().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(3));
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("operation").text(), expected_op);
        assert_eq!(report.field("outcome").text(), "incomplete");
        assert_eq!(report.field("exhaustion").text(), "work");
        assert!(report.get("source").is_none());
    }

    let output = command()
        .args(["compare", f, f, "--work", "2", "--detail", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "compare");
    assert_eq!(report.field("outcome").text(), "incomplete");
    assert!(report.get("before_source").is_none());
    assert!(report.get("after_source").is_none());

    let _ = std::fs::remove_file(file);
}

#[test]
fn completed_checks_use_remaining_work_for_detail_and_raw_output() {
    let output = pipe(&["--repair", "cr@1", "--work", "8", "--write"], b"abcd\ref");
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stdout.is_empty());

    // Passing evaluation renders the repaired output when --detail is enabled.
    let output = pipe(
        &["--repair", "cr@1", "--work", "200", "--detail", "--json"],
        b"ab\rcd",
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("output").text(), "ab\\u{000A}cd");

    // Exhausted work during evaluation omits detail and stops cleanly at exit 3.
    let output = pipe(
        &["--repair", "cr@1", "--work", "20", "--detail", "--json"],
        b"ab\rcd",
    );
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "incomplete");
    assert!(report.get("output").is_none());
}

#[test]
fn write_and_detail_draw_only_from_remaining_work_after_evaluation() {
    // Evaluation of `abc` under `reject(controls@1)` consumes 6 mandatory work units.
    // Copying 3 output bytes for `--write` requires 3 more (9 total).
    for work in ["6", "8"] {
        let output = pipe(
            &["--reject", "controls@1", "--write", "--work", work],
            b"abc",
        );
        assert_eq!(output.status.code(), Some(3), "work={work}");
        assert!(output.stdout.is_empty(), "work={work}");
    }

    let output = pipe(
        &["--reject", "controls@1", "--write", "--work", "9"],
        b"abc",
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"abc");

    // `--detail` draws only from remaining work after evaluation + optional reporting:
    // eval (6) + counts (3) + observations (3) = 12; at 14 only 2 remain (< 3 source bytes).
    let output = pipe(
        &[
            "--reject",
            "controls@1",
            "--work",
            "14",
            "--detail",
            "--json",
        ],
        b"abc",
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
    assert!(report.get("source").is_none());

    // With 18 work units (12 eval+report + 3 source + 3 output), `--detail` includes source & output.
    let output = pipe(
        &[
            "--reject",
            "controls@1",
            "--work",
            "18",
            "--detail",
            "--json",
        ],
        b"abc",
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("source").text(), "abc");
    assert_eq!(report.field("output").text(), "abc");
}

#[test]
fn edits_check_before_writing_and_report_budgets_are_visible() {
    let output = pipe(
        &["--repair", "cr@1", "--reject", "line-breaks@1", "--write"],
        b"a\rb",
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(stderr.contains("refused"));

    // Output byte budget exceeded on --write fails with incomplete exit 3.
    let output = pipe(
        &["--repair", "non-nfc@1", "--output-bytes", "3", "--write"],
        "Cafe\u{0301}".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stdout.is_empty());

    // Output byte budget exceeded on --json emits compact summary or stderr headline.
    let output = pipe(&["--output-bytes", "300", "--json"], b"a");
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("outcome").text(), "pass");
}

#[test]
fn report_overflow_keeps_the_profile_verdict_and_any_fitting_location() {
    let args = ["--reject", "controls@1", "--json"];
    let input = b"abc\x01def";
    let full = pipe(&args, input);
    assert_eq!(full.status.code(), Some(1));
    let full_len = full.stdout.len();

    let compact = pipe(
        &[&args[..], &["--output-bytes", &(full_len - 10).to_string()]].concat(),
        input,
    );
    assert_eq!(compact.status.code(), Some(1));
    let report = Json::parse(&compact.stdout);
    assert_eq!(report.field("schema").num(), 5);
    assert_eq!(report.field("outcome").text(), "refuse");
    assert!(report.get("reason").is_some());
    assert!(report.get("deciding_refusal").is_some());

    let tiny = pipe(&[&args[..], &["--output-bytes", "30"]].concat(), input);
    assert_eq!(tiny.status.code(), Some(1));
    assert!(tiny.stdout.is_empty());
    assert!(
        std::str::from_utf8(&tiny.stderr)
            .unwrap()
            .contains("report exceeds output byte budget")
    );
}

#[test]
fn short_target_refusal_keeps_the_deciding_rule_with_no_retained_findings() {
    let input = "a\u{202E}b".as_bytes();
    let full = pipe(
        &["target", "code-bidi", "-", "--findings", "0", "--json"],
        input,
    );
    assert_eq!(full.status.code(), Some(1));
    let compact = pipe(
        &[
            "target",
            "code-bidi",
            "-",
            "--findings",
            "0",
            "--output-bytes",
            &(full.stdout.len() - 10).to_string(),
            "--json",
        ],
        input,
    );
    assert_eq!(compact.status.code(), Some(1));
    let report = Json::parse(&compact.stdout);
    assert_eq!(report.field("outcome").text(), "refuse");
    assert_eq!(report.field("reason").text(), "bidi-controls@1");
}

#[test]
fn refusal_text_reports_that_remaining_findings_are_unavailable() {
    let output = pipe(&["--reject", "controls@1", "--findings", "1"], b"\x01\x02");
    assert_eq!(output.status.code(), Some(1));
    let stdout = std::str::from_utf8(&output.stdout).unwrap();
    assert!(
        stdout.contains("1 finding omitted by the findings budget"),
        "{stdout}"
    );
}

#[test]
fn a_capped_list_reads_truncated_never_complete() {
    let capped = pipe(
        &["--reject", "controls@1", "--findings", "1", "--json"],
        b"\x01\x02",
    );
    let report = Json::parse(&capped.stdout);
    let sections = report.field("sections");
    assert_eq!(sections.field("findings").text(), "truncated");
    assert_eq!(sections.field("observations").text(), "truncated");
    assert_eq!(report.field("findings_complete"), &Json::Bool(false));

    let inspected = Json::parse(&pipe(&["--findings", "1", "--json"], b"\x01\x02").stdout);
    assert_eq!(
        inspected.field("sections").field("observations").text(),
        "truncated"
    );
    assert_eq!(inspected.field("omitted_observations").num(), 1);
    assert_eq!(inspected.field("findings_complete"), &Json::Bool(false));

    let whole = Json::parse(&pipe(&["--findings", "2", "--json"], b"\x01\x02").stdout);
    assert_eq!(
        whole.field("sections").field("observations").text(),
        "complete"
    );
}

#[test]
fn compact_reports_keep_incomplete_findings_at_each_fitting_size() {
    let full = pipe(
        &["--reject", "controls@1", "--findings", "1", "--json"],
        b"\x01\x02",
    );
    assert_eq!(full.status.code(), Some(1));
    let report = Json::parse(&full.stdout);
    assert_eq!(report.field("omitted_findings").num(), 1);

    let compact = pipe(
        &[
            "--reject",
            "controls@1",
            "--findings",
            "1",
            "--output-bytes",
            &(full.stdout.len() - 20).to_string(),
            "--json",
        ],
        b"\x01\x02",
    );
    assert_eq!(compact.status.code(), Some(1));
    let report = Json::parse(&compact.stdout);
    assert_eq!(report.field("findings_complete"), &Json::Bool(false));
}

#[test]
fn compact_reports_keep_unavailable_detail_for_a_completed_repair() {
    // Malformed UTF-8 with --work 2 completes encoding refusal while raw recovery runs out of work.
    let full = pipe(&["--work", "2", "--detail", "--json"], b"a\xFFbcd");
    assert_eq!(full.status.code(), Some(1));
    let compact = pipe(
        &[
            "--work",
            "2",
            "--detail",
            "--output-bytes",
            &(full.stdout.len() - 20).to_string(),
            "--json",
        ],
        b"a\xFFbcd",
    );
    assert_eq!(compact.status.code(), Some(1));
    let report = Json::parse(&compact.stdout);
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
}

#[test]
fn compact_reports_can_keep_both_incomplete_findings_and_unavailable_detail() {
    let args = [
        "--reject",
        "controls@1",
        "--findings",
        "1",
        "--detail",
        "--json",
    ];
    let full = pipe(&args, b"\x01\x02abcd");
    assert_eq!(full.status.code(), Some(1));
    let compact = pipe(
        &[
            &args[..],
            &["--output-bytes", &(full.stdout.len() - 20).to_string()],
        ]
        .concat(),
        b"\x01\x02abcd",
    );
    assert_eq!(compact.status.code(), Some(1));
    let report = Json::parse(&compact.stdout);
    assert_eq!(report.field("findings_complete"), &Json::Bool(false));
}

#[test]
fn limit_reports_distinguish_no_fit_unavailable_and_ordinary_cutoffs() {
    // Bytes limit preserves scalar boundary (does NOT align to whole grapheme cluster).
    let output = pipe(&["--limit", "bytes=2", "--json"], "e\u{0301}".as_bytes());
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let limit = report.field("limits").list().first().unwrap();
    assert_eq!(limit.field("unit").text(), "bytes");
    assert_eq!(limit.field("actual").num(), 3);
    assert_eq!(
        limit.field("fit_boundary").field("kind").text(),
        "fits_through"
    );
    assert_eq!(limit.field("fit_boundary").field("offset").num(), 1);

    // Graphemes limit uses grapheme cluster boundaries.
    let output = pipe(
        &["--limit", "graphemes=1", "--json"],
        "e\u{0301}x".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let limit = report.field("limits").list().first().unwrap();
    assert_eq!(limit.field("unit").text(), "graphemes");
    assert_eq!(limit.field("actual").num(), 2);
    assert_eq!(
        limit.field("fit_boundary").field("kind").text(),
        "fits_through"
    );
    assert_eq!(limit.field("fit_boundary").field("offset").num(), 3);

    // No-fit when max is 0 on non-empty text, or first unit exceeds max.
    let output = pipe(&["--limit", "bytes=1", "--json"], "é".as_bytes());
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let limit = report.field("limits").list().first().unwrap();
    assert_eq!(limit.field("fit_boundary").field("kind").text(), "no_fit");

    // Repaired candidate coordinates are reported when repairs run before limit evaluation.
    let output = pipe(
        &["--repair", "non-nfc@1", "--limit", "bytes=2", "--json"],
        "e\u{0301}x".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let limit = report.field("limits").list().first().unwrap();
    assert_eq!(limit.field("actual").num(), 3);
    assert_eq!(
        limit.field("fit_boundary").field("kind").text(),
        "fits_through"
    );
    assert_eq!(limit.field("fit_boundary").field("offset").num(), 2);

    // Refused rule makes limit boundary unavailable on the refused candidate.
    let output = pipe(
        &["--reject", "controls@1", "--limit", "bytes=2", "--json"],
        b"abc\x01",
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let limit = report.field("limits").list().first().unwrap();
    assert_eq!(limit.field("unit").text(), "bytes");
    assert_eq!(limit.field("actual"), &Json::Null);
    assert_eq!(
        limit.field("fit_boundary").field("kind").text(),
        "unavailable"
    );
}

#[test]
fn compact_reports_keep_unavailable_limit_counts_and_boundaries() {
    let full = pipe(
        &["--limit", "bytes=2", "--limit", "scalars=2", "--json"],
        b"abcd",
    );
    assert_eq!(full.status.code(), Some(1));
    let compact = pipe(
        &[
            "--limit",
            "bytes=2",
            "--limit",
            "scalars=2",
            "--output-bytes",
            &(full.stdout.len() - 40).to_string(),
            "--json",
        ],
        b"abcd",
    );
    assert_eq!(compact.status.code(), Some(1));
    let report = Json::parse(&compact.stdout);
    assert_eq!(report.field("outcome").text(), "refuse");
    assert!(report.get("limits").is_some());
}

#[test]
fn full_reports_keep_the_decision_at_zero_findings() {
    for (args, input, expected_outcome) in [
        (
            &["target", "code-bidi", "-", "--findings", "0", "--json"][..],
            "a\u{202E}b".as_bytes(),
            "refuse",
        ),
        (
            &["target", "terminal", "-", "--findings", "0", "--json"][..],
            b"a\x03b",
            "refuse",
        ),
        (
            &["--reject", "controls@1", "--findings", "0", "--json"][..],
            b"a\x01b",
            "refuse",
        ),
        (
            &["--limit", "bytes=1", "--findings", "0", "--json"][..],
            b"ab",
            "refuse",
        ),
        (&["--findings", "0", "--json"][..], b"\xFF", "refuse"),
    ] {
        let output = pipe(args, input);
        assert_eq!(output.status.code(), Some(1));
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("outcome").text(), expected_outcome);
        assert!(report.get("reason").is_some());
        assert!(report.get("attribution").is_some());
    }
}

#[test]
fn json_keeps_the_same_reason_when_mapping_runs_out_of_work() {
    let input = b"\r\r\r\r\r\x01";
    let full = pipe(
        &["--repair", "cr@1", "--reject", "controls@1", "--json"],
        input,
    );
    assert_eq!(full.status.code(), Some(1));
    let full_reason = Json::parse(&full.stdout).field("reason").text().to_owned();

    // Very small work still runs out cleanly as incomplete (3), while medium work completes.
    let low = pipe(
        &[
            "--repair",
            "cr@1",
            "--reject",
            "controls@1",
            "--work",
            "2",
            "--json",
        ],
        input,
    );
    assert_eq!(low.status.code(), Some(3));
    assert!(!full_reason.is_empty());
}

#[test]
fn profile_refusal_describes_the_edited_line_or_explains_the_edit_conflict() {
    // cr@1 normalizes \r to \n, then line-breaks@1 refuses the repaired newline.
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
    assert_eq!(
        report.field("deciding_refusal").field("class").text(),
        "rule"
    );
    assert_eq!(
        report
            .field("deciding_refusal")
            .field("target")
            .field("id")
            .text(),
        "line-breaks@1"
    );
    assert_eq!(report.field("refused_candidate").text(), "a\\u{000A}b");
    assert_eq!(report.field("repairs").list().len(), 0);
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

    // Bounded stdin stops once --input-bytes is exceeded without waiting for EOF.
    let output = run_with_stdin_open(&["--input-bytes", "4", "--json"], b"12345");
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("exhaustion").text(), "input_bytes");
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
    assert_eq!(report.field("output").text(), "a\\u{000A}\\u{00E9}");
    let rules = report.field("policy").field("rules").list();
    assert_eq!(rules.len(), 3);
    let repairs = report.field("repairs").list();
    assert_eq!(repairs.len(), 2);
    assert_eq!(
        repairs
            .first()
            .unwrap()
            .field("attribution")
            .field("span")
            .span(),
        1..3
    );
    assert_eq!(
        repairs
            .get(1)
            .unwrap()
            .field("attribution")
            .field("span")
            .span(),
        3..6
    );
}

#[test]
fn unsafe_path_names_are_escaped_in_errors() {
    let output = pipe(&["bad\x1Bname"], b"");
    assert_eq!(output.status.code(), Some(2));
    let stderr = std::str::from_utf8(&output.stderr).unwrap();
    assert!(stderr.contains(r"\u{001B}"));
    assert!(!stderr.contains('\x1B'));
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
        assert_eq!(report.field("operation").text(), "label@1");
        assert_eq!(report.field("outcome").text(), "pass");
        let policy = report.field("policy");
        assert_eq!(policy.field("label").text(), "label@1");
        assert_eq!(
            policy.field("repertoire").field("mode").text(),
            "unrestricted"
        );
    }

    for (input, expected_rule) in [
        ("p\u{0430}ypal", "mixed-script-words@1"),
        ("\u{2800}", "blank@1"),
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
        assert_eq!(
            report
                .field("deciding_refusal")
                .field("target")
                .field("id")
                .text(),
            expected_rule
        );
    }

    // --field prose@1 --unrestricted passes multiline prose and refuses "a \u{0301} \n".
    let prose_pass = pipe(
        &["--field", "prose@1", "--unrestricted", "--detail", "--json"],
        "𠮷田\nKalāʻau\nสวัสดี\u{200B}ครับ".as_bytes(),
    );
    assert_eq!(prose_pass.status.code(), Some(0));
    let report = Json::parse(&prose_pass.stdout);
    assert_eq!(report.field("operation").text(), "prose@1");
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("policy").field("label").text(), "prose@1");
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
    assert_eq!(
        report
            .field("deciding_refusal")
            .field("target")
            .field("id")
            .text(),
        "detached-marks@1"
    );

    // --field prose@1 --allow latin@1 accepts Hawaiian ʻokina and reports latin@1.
    let latin_v1 = pipe(
        &["--field", "prose@1", "--allow", "latin@1", "--json"],
        "Kalāʻau\r\n".as_bytes(),
    );
    assert_eq!(latin_v1.status.code(), Some(0));
    let report = Json::parse(&latin_v1.stdout);
    assert_eq!(report.field("operation").text(), "prose@1");
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("policy").field("label").text(), "prose@1");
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
    assert!(packs.iter().map(Json::text).eq(["latin@1"]));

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
            &["--field", "label@1", "--unrestricted", "--allow", "latin@1"][..],
            "--unrestricted cannot be combined with --allow",
        ),
        (&["--unrestricted"][..], "--unrestricted requires --field"),
        (
            &["--unrestricted", "--reject", "controls@1"][..],
            "--unrestricted requires --field",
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
    let stdout = std::str::from_utf8(&human.stdout).unwrap();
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
    assert_eq!(report.field("schema").num(), 5);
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
    assert_eq!(report.field("outcome").text(), "refuse");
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
    let human_s = std::str::from_utf8(&bad_utf8_human.stdout).unwrap();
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
fn anatomy_validates_and_preserves_original_coordinates_with_range_and_budgets() {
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

    // Tight --work -> exit 3 incomplete
    let out = pipe(&["anatomy", "--work", "2", "--json"], b"abcdef");
    assert_eq!(out.status.code(), Some(3));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("outcome").text(), "incomplete");
    assert_eq!(report.field("decode_status").text(), "incomplete");
    assert_eq!(report.field("exhaustion").text(), "work");

    // Tight --input-bytes -> exit 3 incomplete
    let out = pipe(&["anatomy", "--input-bytes", "3", "--json"], b"abcdef");
    assert_eq!(out.status.code(), Some(3));
    let report = Json::parse(&out.stdout);
    assert_eq!(report.field("decode_status").text(), "incomplete");
    assert_eq!(report.field("exhaustion").text(), "input_bytes");
}

#[test]
fn explain_reports_pass_repairs_no_single_interval_refuse_and_incomplete() {
    // 1. PASS with non-nfc@1 repair on "e\u{0301}"
    let nfd = "e\u{0301}".as_bytes();
    let human = pipe(&["explain", "--repair", "non-nfc@1"], nfd);
    assert_eq!(human.status.code(), Some(0));
    let stdout = std::str::from_utf8(&human.stdout).unwrap();
    assert!(stdout.contains("explain: PASS"), "{stdout}");
    assert!(stdout.contains("non-nfc@1"), "{stdout}");
    assert!(stdout.contains("65 CC 81"), "{stdout}");
    assert!(stdout.contains("C3 A9"), "{stdout}");
    assert!(stdout.contains("[0..3)"), "{stdout}");
    assert!(stdout.contains("[0..2)"), "{stdout}");
    assert!(stdout.contains("accounting"), "{stdout}");

    let json = pipe(&["explain", "--repair", "non-nfc@1", "--json"], nfd);
    assert_eq!(json.status.code(), Some(0));
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("schema").num(), 5);
    assert_eq!(report.field("operation").text(), "explain");
    assert_eq!(report.field("outcome").text(), "pass");
    assert_eq!(report.field("deciding_evidence"), &Json::Null);
    let repairs = report.field("repairs").list();
    assert_eq!(repairs.len(), 1);
    let r0 = repairs.first().unwrap();
    assert_eq!(r0.field("rule").text(), "non-nfc@1");
    assert_eq!(r0.field("original_hex").text(), "65 CC 81");
    assert_eq!(r0.field("accepted_hex").text(), "C3 A9");
    assert_eq!(r0.field("attribution").field("span").span(), 0..3);
    assert_eq!(r0.field("pass_input_range").span(), 0..3);
    assert_eq!(r0.field("final_span").field("span").span(), 0..2);
    assert_eq!(r0.field("final_span_status").text(), "exact");
    assert_eq!(report.field("accepted").field("span").span(), 0..2);
    assert_eq!(report.field("accepted").field("hex").text(), "C3 A9");
    assert!(report.field("usage").field("mandatory_work").num() > 0);

    // 2. PASS with outer-whitespace@1 -> explicit no-single-interval (never claiming deletion)
    let ws = b" a ";
    let ws_human = pipe(&["explain", "--repair", "outer-whitespace@1"], ws);
    assert_eq!(ws_human.status.code(), Some(0));
    let ws_stdout = std::str::from_utf8(&ws_human.stdout).unwrap();
    assert!(ws_stdout.contains("no-single-interval"), "{ws_stdout}");
    assert!(!ws_stdout.contains("deleted"), "{ws_stdout}");

    let ws_json = pipe(&["explain", "--repair", "outer-whitespace@1", "--json"], ws);
    assert_eq!(ws_json.status.code(), Some(0));
    let ws_r = Json::parse(&ws_json.stdout);
    let ws_repairs = ws_r.field("repairs").list();
    assert_eq!(ws_repairs.len(), 2);
    assert_eq!(ws_repairs.first().unwrap().field("final_span"), &Json::Null);
    assert_eq!(
        ws_repairs
            .first()
            .unwrap()
            .field("final_span_status")
            .text(),
        "no-single-interval"
    );

    // 3. Hostile control / bidi -> REFUSE with escaped excerpt, zero raw controls on stdout
    let hostile = "a\x07\u{202E}b".as_bytes();
    let ref_out = pipe(
        &[
            "explain",
            "--reject",
            "controls@1",
            "--reject",
            "bidi-controls@1",
            "--range",
            "1..5",
        ],
        hostile,
    );
    assert_eq!(ref_out.status.code(), Some(1));
    assert!(
        ref_out.stdout.is_ascii(),
        "stdout must never emit raw controls/bidi"
    );
    assert!(!ref_out.stdout.contains(&0x07));
    let ref_stdout = std::str::from_utf8(&ref_out.stdout).unwrap();
    assert!(ref_stdout.contains("explain: REFUSE"), "{ref_stdout}");
    assert!(ref_stdout.contains("bidi-controls@1"), "{ref_stdout}");
    assert!(ref_stdout.contains("[in range]"), "{ref_stdout}");
    assert!(ref_stdout.contains(r"\u{0007}"), "{ref_stdout}");
    assert!(ref_stdout.contains(r"\u{202E}"), "{ref_stdout}");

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
    let ev = ref_r.field("deciding_evidence");
    assert_eq!(ev.field("target").text(), "bidi-controls@1");
    assert_eq!(ev.field("original_hex").text(), "E2 80 AE");
    assert_eq!(ev.field("attribution").field("span").span(), 2..5);
    assert_eq!(
        ev.field("candidate_excerpt").field("text").text(),
        "a\\u{0007}\\u{202E}b"
    );

    let ctrl_json = pipe(&["explain", "--reject", "controls@1", "--json"], b"a\x07b");
    assert_eq!(ctrl_json.status.code(), Some(1));
    let ctrl_r = Json::parse(&ctrl_json.stdout);
    let ctrl_ev = ctrl_r.field("deciding_evidence");
    assert_eq!(ctrl_ev.field("target").text(), "controls@1");
    assert_eq!(ctrl_ev.field("original_hex").text(), "07");
    assert_eq!(ctrl_ev.field("attribution").field("span").span(), 1..2);

    // 4. Tight --work -> INCOMPLETE exit 3
    let inc_out = pipe(
        &[
            "explain", "--field", "prose@1", "--allow", "latin@1", "--work", "2",
        ],
        b"hello world",
    );
    assert_eq!(inc_out.status.code(), Some(3));
    let inc_stdout = std::str::from_utf8(&inc_out.stdout).unwrap();
    assert!(inc_stdout.contains("INCOMPLETE (work)"), "{inc_stdout}");

    let inc_json = pipe(
        &[
            "explain", "--field", "prose@1", "--allow", "latin@1", "--work", "2", "--detail",
            "--json",
        ],
        b"hello world",
    );
    assert_eq!(inc_json.status.code(), Some(3));
    let inc_r = Json::parse(&inc_json.stdout);
    assert_eq!(inc_r.field("outcome").text(), "incomplete");
    assert_eq!(inc_r.field("exhaustion").text(), "work");
    assert_eq!(inc_r.field("exhaustion_detail").text(), "work");
    assert_eq!(inc_r.field("accepted"), &Json::Null);
    assert!(inc_r.get("source").is_none());

    // 5. Missing policy selector or invalid range -> exit 2 usage error
    let no_pol = pipe(&["explain"], b"hello");
    assert_eq!(no_pol.status.code(), Some(2));
    let bad_range = pipe(
        &["explain", "--repair", "non-nfc@1", "--range", "10..20"],
        b"hi",
    );
    assert_eq!(bad_range.status.code(), Some(2));

    // 6. Tight --input-bytes -> INCOMPLETE (input-bytes) exit 3
    let ib_out = pipe(
        &["explain", "--repair", "non-nfc@1", "--input-bytes", "2"],
        b"abcdef",
    );
    assert_eq!(ib_out.status.code(), Some(3));
    let ib_stdout = std::str::from_utf8(&ib_out.stdout).unwrap();
    assert!(
        ib_stdout.contains("INCOMPLETE (input-bytes)"),
        "{ib_stdout}"
    );

    // 7. UTF-16LE explain with non-nfc@1 repair preserves original UTF-16LE byte spans & hex
    let u16le_nfd = [0x65, 0x00, 0x01, 0x03]; // "e\u{0301}" in UTF-16LE
    let u16_json = pipe(
        &[
            "explain",
            "--encoding",
            "utf16le",
            "--repair",
            "non-nfc@1",
            "--json",
        ],
        &u16le_nfd,
    );
    assert_eq!(u16_json.status.code(), Some(0));
    let u16_r = Json::parse(&u16_json.stdout);
    assert_eq!(u16_r.field("encoding").text(), "utf-16le");
    assert_eq!(u16_r.field("outcome").text(), "pass");
    let u16_rep = u16_r.field("repairs").list().first().unwrap();
    assert_eq!(u16_rep.field("attribution").field("span").span(), 0..4);
    assert_eq!(u16_rep.field("original_hex").text(), "65 00 01 03");
    assert_eq!(u16_rep.field("accepted_hex").text(), "C3 A9");
}

#[test]
fn explain_detail_enforces_budget_for_refused_candidate_and_caps_excerpt() {
    // Tight --work 60 on 17-byte refused input consumes all work in mandatory + optional
    // reporting, leaving 0 detail allowance: must set detail_unavailable and omit full refused_candidate.
    let medium = b"abcdefgh\x01ijklmnop";
    let tight = pipe(
        &[
            "explain",
            "--reject",
            "controls@1",
            "--work",
            "60",
            "--detail",
            "--json",
        ],
        medium,
    );
    assert_eq!(tight.status.code(), Some(1));
    let tight_r = Json::parse(&tight.stdout);
    assert_eq!(tight_r.field("outcome").text(), "refuse");
    assert_eq!(tight_r.field("detail_unavailable"), &Json::Bool(true));
    assert!(tight_r.get("refused_candidate").is_none());
    assert!(tight_r.get("refused_candidate_span").is_none());
    assert!(tight_r.get("source").is_none());
    assert_eq!(
        tight_r
            .field("deciding_evidence")
            .field("candidate_excerpt")
            .field("span")
            .span(),
        0..17
    );

    // Smaller input ("a\x01b") under the same --work 60 budget has sufficient remaining work
    // to emit both "source" and full "refused_candidate".
    let small = b"a\x01b";
    let small_out = pipe(
        &[
            "explain",
            "--reject",
            "controls@1",
            "--work",
            "60",
            "--detail",
            "--json",
        ],
        small,
    );
    assert_eq!(small_out.status.code(), Some(1));
    let small_r = Json::parse(&small_out.stdout);
    assert!(small_r.get("detail_unavailable").is_none());
    assert_eq!(small_r.field("source").text(), "a\\u{0001}b");
    assert_eq!(small_r.field("refused_candidate").text(), "a\\u{0001}b");
    assert_eq!(small_r.field("refused_candidate_span").span(), 0..3);

    // Full default --work on the 17-byte input emits full "refused_candidate" cleanly.
    let full = pipe(
        &["explain", "--reject", "controls@1", "--detail", "--json"],
        medium,
    );
    assert_eq!(full.status.code(), Some(1));
    let full_r = Json::parse(&full.stdout);
    assert!(full_r.get("detail_unavailable").is_none());
    assert_eq!(
        full_r.field("refused_candidate").text(),
        "abcdefgh\\u{0001}ijklmnop"
    );
    assert_eq!(full_r.field("refused_candidate_span").span(), 0..17);

    // On a 200-byte input when detail budget is exhausted, candidate_excerpt stays capped at 128 bytes.
    let mut long = vec![b'x'; 200];
    if let Some(slot) = long.get_mut(5) {
        *slot = 0x01;
    }
    let long_tight = pipe(
        &[
            "explain",
            "--reject",
            "controls@1",
            "--work",
            "500",
            "--detail",
            "--json",
        ],
        &long,
    );
    assert_eq!(long_tight.status.code(), Some(1));
    let long_r = Json::parse(&long_tight.stdout);
    assert_eq!(long_r.field("detail_unavailable"), &Json::Bool(true));
    assert!(long_r.get("refused_candidate").is_none());
    assert_eq!(
        long_r
            .field("deciding_evidence")
            .field("candidate_excerpt")
            .field("span")
            .span(),
        0..128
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
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .build()
        .unwrap();
    let pinned = prose_latin.as_str();

    // A pinned string is used as given, with nothing extra on stderr.
    let output = pipe(&["--policy-string", pinned, "--json"], b"Hello");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let report = Json::parse(&output.stdout);
    let policy = report.field("policy");
    assert_eq!(policy.field("label").text(), "prose@1");
    assert_eq!(policy.field("policy_string").text(), pinned);

    // A short form expands under the newest installed edition to the same pinned string, which
    // stderr records once.
    let output = pipe(&["--policy-string", "prose@1:latin@1", "--json"], b"Hello");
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
            "| label@1 (unrestricted) | u18.0.0-e18.0-cldr49-r1 | graphemes ..3 \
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
        stderr.starts_with(&format!("policy: {}\nCustom: pass", repair_nfc.as_str())),
        "{stderr}"
    );

    // --print-policy-string writes the pinned string for any policy selector.
    for args in [
        &[
            "--print-policy-string",
            "--field",
            "prose@1",
            "--allow",
            "latin@1",
        ][..],
        &[
            "--print-policy-string",
            "--policy-string",
            "prose@1:latin@1",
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
        "invalid policy string: checksum does not match the policy at \"{}\" (bytes {}..{})",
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
            &["--policy-string", "prose@1:latin@1:1529e725d7362276"][..],
            "only a tp1: string carries a checksum",
        ),
        (
            &["--policy-string", "tp1:latin@1:1529e725d7362276"][..],
            "expected an edition ID",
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
            "select one policy string",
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
            "anatomy does not accept --policy, --policy-string",
        ),
    ] {
        let output = command().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }
}
