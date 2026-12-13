#![allow(clippy::panic, clippy::unwrap_used)]

mod support {
    pub mod inspector;
}
use std::io::Write;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};
use support::inspector::{Json, command, pipe};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/inspector");

#[test]
fn cli_checks_packs_and_reports_the_frozen_field_and_pack_ids() {
    let args = [
        "--allow", "latin@1", "--field", "prose@1", "--allow", "latin@1", "--json",
    ];
    let output = pipe(&args, "Hyvää päivää!".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "prose@1");
    let packs = report.field("packs").list();
    assert!(packs.iter().map(Json::text).eq(["latin@1"]));

    let output = pipe(&[&args[..], &["--limit", "scalars=2"]].concat(), b"abc");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("operation").text(), "prose@1");
    assert_eq!(report.field("reason").text(), "length limit exceeded");

    let output = pipe(&["--allow", "latin@1", "--json"], "pаri".as_bytes());
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let finding = report.field("findings").list().first().unwrap();
    assert_eq!(finding.field("rule").text(), "repertoire@1");
    assert_eq!(finding.field("source").span(), 1..3);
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
        "Latin　text".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert!(
        report
            .field("packs")
            .list()
            .iter()
            .map(Json::text)
            .eq(["cjk-limited@1", "latin@1"])
    );
    let finding = report.field("findings").list().first().unwrap();
    assert_eq!(finding.field("source").span(), 5..8);
    assert_eq!(finding.field("name").text(), "IDEOGRAPHIC SPACE");
    assert_eq!(
        finding.field("kind").text(),
        "ideographic space without CJK context"
    );

    for (args, reason) in [
        (
            &["--field", "label@1"][..],
            "select at least one repertoire pack",
        ),
        (&["--allow", "latin"][..], "invalid value"),
        (
            &["--field", "label@1", "--repair", "non-nfc@1"][..],
            "--field accepts only",
        ),
    ] {
        let output = pipe(args, b"");
        assert_eq!(output.status.code(), Some(2));
        assert!(
            std::str::from_utf8(&output.stderr)
                .unwrap()
                .contains(reason)
        );
    }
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
            &["--dest", "x"][..],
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
        (
            &["--allow", "latin@1"][..],
            '\u{D4DB}',
            "HANGUL SYLLABLE PWILH",
            "U+D4DB",
        ),
    ] {
        let output = pipe(
            &[args, &["--json", "--detail"]].concat(),
            input.to_string().as_bytes(),
        );
        assert_eq!(output.status.code(), Some(1), "{input:?}");
        let report = Json::parse(&output.stdout);
        assert!(
            report
                .field("reason")
                .text()
                .contains(&format!("{name} ({code}"))
        );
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
fn repaired_pass_reports_unavailable_counts_and_can_write_output() {
    let args = [
        "--repair",
        "paste-debris@1",
        "--work",
        "14",
        "--findings",
        "0",
    ];
    let input = "a\u{200B}".as_bytes();
    let text = pipe(&args, input);
    assert_eq!(text.status.code(), Some(0));
    assert!(
        std::str::from_utf8(&text.stdout)
            .unwrap()
            .contains("1 output byte | scalar, UTF-16 and grapheme counts unavailable")
    );
    let json = pipe(&[args.as_slice(), &["--json"]].concat(), input);
    assert_eq!(json.status.code(), Some(0));
    assert_eq!(
        Json::parse(&json.stdout).field("output_counts"),
        &Json::Null
    );
    let write = pipe(
        &["--repair", "paste-debris@1", "--work", "15", "--write"],
        input,
    );
    assert_eq!(write.status.code(), Some(0));
    assert_eq!(write.stdout, b"a");
}

#[test]
fn refused_multiline_candidate_reports_counts_when_work_allows() {
    let args = [
        "--repair",
        "line-end-whitespace@1",
        "--reject",
        "repeated-spaces@1",
    ];
    let input = "First line  \n\u{3000}Indented paragraph \u{3000}with a mixed run\nLast line\t";
    let full = pipe(
        &[args.as_slice(), &["--json", "--detail"]].concat(),
        input.as_bytes(),
    );
    assert_eq!(full.status.code(), Some(1));
    let report = Json::parse(&full.stdout);
    assert_eq!(
        report.field("reason").text(),
        "repeated-spaces@1 matched repeated spaces"
    );
    assert_eq!(
        report.field("refused_candidate").text(),
        "First line\\u{000A}\\u{3000}Indented paragraph \\u{3000}with a mixed run\\u{000A}Last line"
    );
    assert!(report.get("output").is_none());
    let counts = report.field("output_counts");
    assert_eq!(counts.field("bytes").num(), 62);
    for unit in ["scalars", "utf16_units", "graphemes"] {
        assert_eq!(counts.field(unit).num(), 58, "{unit}");
    }

    let short = pipe(
        &[args.as_slice(), &["--work", "470"]].concat(),
        input.as_bytes(),
    );
    assert_eq!(short.status.code(), Some(1));
    let headline = std::str::from_utf8(&short.stdout).unwrap();
    assert!(headline.contains("repeated-spaces@1 matched repeated spaces at source bytes 34..38"));
    assert!(
        headline.contains("62 candidate bytes | scalar, UTF-16 and grapheme counts unavailable")
    );
}

#[test]
fn whitespace_rule_details_show_only_matching_ranges() {
    let output = pipe(
        &[
            "--json",
            "--detail",
            "--reject",
            "outer-whitespace@1",
            "--reject",
            "line-end-whitespace@1",
            "--reject",
            "repeated-spaces@1",
            "--reject",
            "space-variants@1",
            "-",
        ],
        "a word  \n\u{3000}para \u{3000}word\u{00A0}x\nfin  ".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(
        report.field("reason").text(),
        "space-variants@1 matched NO-BREAK SPACE (U+00A0)"
    );
    let entries = report.field("findings").list();
    let rule_spans: Vec<_> = entries
        .iter()
        .filter_map(|finding| {
            let rule = finding.field("rule");
            (rule != &Json::Null).then(|| (rule.text(), finding.field("source").span()))
        })
        .collect();
    assert_eq!(
        rule_spans,
        [
            ("space-variants@1", 24..26),
            ("line-end-whitespace@1", 6..8),
            ("line-end-whitespace@1", 31..33),
            ("outer-whitespace@1", 31..33),
            ("repeated-spaces@1", 6..8),
            ("repeated-spaces@1", 16..20),
            ("repeated-spaces@1", 31..33),
        ]
    );
    assert!(entries.iter().all(|finding| !matches!(finding.field("source").span(), span if span == (1..2) || span == (9..12))));
}

#[test]
fn report_headlines_and_json_match_golden_output() {
    for (name, args, code) in [
        ("arabic", &["arabic.input"][..], 0),
        ("tags", &["--reject", "tag-payloads@1", "tags.input"][..], 1),
        ("bidi", &["target", "code-bidi", "bidi.input"][..], 1),
        ("title", &["target", "hn", "title", "title.input"][..], 1),
        (
            "show-body",
            &["target", "hn", "show-body", "show-body.input"][..],
            1,
        ),
        ("pdf", &["target", "terminal", "pdf.input"][..], 1),
        (
            "compare",
            &["compare", "compare-before.input", "compare-after.input"][..],
            1,
        ),
    ] {
        for (flags, extension) in [(&[][..], "stdout"), (&["--json", "--detail"][..], "json")] {
            let got = command()
                .current_dir(FIXTURES)
                .args(flags)
                .args(args)
                .output()
                .unwrap();
            let wanted = std::fs::read(format!("{FIXTURES}/{name}.{extension}")).unwrap();
            assert_eq!(got.status.code(), Some(code), "{name}.{extension}");
            assert!(got.stderr.is_empty(), "{name}.{extension}");
            assert_eq!(
                std::str::from_utf8(&got.stdout).unwrap(),
                std::str::from_utf8(&wanted).unwrap(),
                "{name}.{extension}"
            );
        }
    }
}

#[test]
fn escaped_json_recovers_source_and_uses_original_ranges() {
    let source = b"\x00\x1B[31mliteral \\u{202E}\xFF\xC3\xA9\xE2\x80\xAE!";
    let output = pipe(&["--json", "--detail", "-"], source);
    assert_eq!(output.status.code(), Some(1));
    let json = Json::parse(&output.stdout);
    assert_eq!(json.field("schema_version").num(), 4);
    assert_eq!(json.field("status").text(), "invalid_utf8");
    assert_eq!(json.field("scanned").span(), 0..source.len());
    assert_eq!(
        json.field("source").text(),
        r"\u{0000}\u{001B}[31mliteral \\u{202E}\xFF\u{00E9}\u{202E}!"
    );
    let findings = json.field("findings").list();
    let rlo = findings
        .iter()
        .find(|f| f.field("name").text() == "RIGHT-TO-LEFT OVERRIDE")
        .unwrap();
    assert_eq!(
        rlo.field("source").span(),
        source.len() - 4..source.len() - 1
    );
    assert_eq!(rlo.field("scalar").num(), 0x202E);
}

#[test]
fn malformed_utf8_stays_decided_when_the_scan_runs_out_of_budget() {
    for (operation, work) in [
        (&[][..], "1"),
        (&["--reject", "tag-payloads@1"][..], "1"),
        (&["target", "code-bidi"][..], "2"),
        (&["target", "terminal"][..], "2"),
        (&["target", "hn", "title"][..], "32"),
    ] {
        for (flag, cap) in [("--work", work), ("--input-bytes", "1")] {
            let args = [operation, &["--json", flag, cap, "-"]].concat();
            let output = pipe(&args, b"\xFFa");
            assert_eq!(output.status.code(), Some(1), "{args:?}");
            let report = Json::parse(&output.stdout);
            assert_eq!(report.field("status").text(), "invalid_utf8", "{args:?}");
            assert_eq!(
                report.field("findings_complete"),
                &Json::Bool(false),
                "{args:?}"
            );
            assert_eq!(report.field("scanned").span(), 0..1, "{args:?}");
            let [finding] = report.field("findings").list() else {
                panic!("expected one malformed byte: {args:?}");
            };
            assert_eq!(finding.field("source").span(), 0..1, "{args:?}");

            let cut_scalar = pipe(&args, "é".as_bytes());
            assert_eq!(cut_scalar.status.code(), Some(3), "{args:?}");
            let report = Json::parse(&cut_scalar.stdout);
            assert_eq!(report.field("status").text(), "incomplete", "{args:?}");
            assert!(report.field("findings").list().is_empty(), "{args:?}");
        }
    }
}

#[test]
fn code_bidi_refuses_all_literal_controls_including_balanced_isolates() {
    for c in [
        '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}',
        '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
    ] {
        let text = format!("// é{c}x");
        assert_eq!(pipe(&[], text.as_bytes()).status.code(), Some(0));
        assert_eq!(
            pipe(&["--reject", "tag-payloads@1", "-"], text.as_bytes())
                .status
                .code(),
            Some(0)
        );
        let out = pipe(&["target", "code-bidi", "--json", "-"], text.as_bytes());
        assert_eq!(out.status.code(), Some(1));
        let json = Json::parse(&out.stdout);
        let [finding] = json.field("findings").list() else {
            panic!("expected one finding");
        };
        assert_eq!(finding.field("source").span(), 5..5 + c.len_utf8());
    }
    let literal = "fn \u{2066}left right\u{2069}() {}";
    let escaped = r"fn \u{2066}left right\u{2069}() {}";
    for (input, code) in [(literal, 1), (escaped, 0)] {
        assert_eq!(
            pipe(&["target", "code-bidi", "-"], input.as_bytes())
                .status
                .code(),
            Some(code)
        );
    }
}

#[test]
fn equal_invalid_files_compare_as_bytes_and_difference_is_precise() {
    let file = format!("{FIXTURES}/invalid.input");
    let bytes = std::fs::read(&file).unwrap();
    let identical = pipe(&["compare", "--json", "-", &file], &bytes);
    assert_eq!(identical.status.code(), Some(0));
    let json = Json::parse(&identical.stdout);
    assert_eq!(json.field("status").text(), "pass");
    assert!(json.get("first_difference").is_none());

    let different = pipe(&["compare", "--json", "-", &file], &[0xFF, 0xFE]);
    assert_eq!(different.status.code(), Some(1));
    assert_eq!(
        Json::parse(&different.stdout)
            .field("first_difference")
            .num(),
        1
    );

    let args = ["compare", "--json", "--work", "1", "-", &file];
    let different = pipe(&args, b"\xFEa");
    assert_eq!(different.status.code(), Some(1));
    let report = Json::parse(&different.stdout);
    assert_eq!(report.field("status").text(), "different");
    assert_eq!(report.field("first_difference").num(), 0);
    assert_eq!(pipe(&args, &bytes).status.code(), Some(3));
}

#[test]
fn compare_keeps_a_length_decision_when_source_detail_is_unaffordable() {
    let empty = format!(
        "{}/../target/inspector-empty-{}",
        env!("CARGO_MANIFEST_DIR"),
        std::process::id()
    );
    std::fs::write(&empty, b"").unwrap();
    let after = vec![b'a'; 100_000];
    let args = ["compare", &empty, "-", "--detail", "--work"];
    let json = pipe(&[args.as_slice(), &["0", "--json"]].concat(), &after);
    let text = pipe(&[args.as_slice(), &["0"]].concat(), &after);
    let enough = pipe(&[args.as_slice(), &["100000", "--json"]].concat(), &after);
    let short = pipe(
        &[args.as_slice(), &["0", "--json", "--output-bytes", "85"]].concat(),
        &after,
    );
    std::fs::remove_file(empty).unwrap();
    assert_eq!(json.status.code(), Some(1));
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("status").text(), "different");
    assert_eq!(report.field("first_difference").num(), 0);
    assert!(report.get("before_source").is_none());
    assert!(report.get("after_source").is_none());
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
    assert_eq!(text.status.code(), Some(1));
    let report = std::str::from_utf8(&text.stdout).unwrap();
    assert!(report.starts_with("compare: bytes differ at byte 0\n"));
    assert!(report.contains("text detail is unavailable"));
    assert!(!report.contains("After"));
    assert_eq!(enough.status.code(), Some(1));
    let report = Json::parse(&enough.stdout);
    assert_eq!(report.field("before_source").text(), "");
    assert_eq!(report.field("after_source").text().as_bytes(), after);
    assert!(report.get("detail_unavailable").is_none());
    assert_eq!(short.status.code(), Some(1));
    let report = Json::parse(&short.stdout);
    assert_eq!(report.field("first_difference").num(), 0);
}

#[test]
fn incomplete_json_omits_detailed_source_for_every_report_operation() {
    let file = format!("{FIXTURES}/invalid.input");
    let input = "a\u{0003}😀".as_bytes();
    for (operation, args, input_scanned) in [
        ("inspect", &[][..], Some(2)),
        ("profile", &["--reject", "tag-payloads@1"][..], Some(2)),
        ("code-bidi", &["target", "code-bidi"][..], Some(2)),
        ("hn/title", &["target", "hn", "title"][..], Some(2)),
        ("terminal", &["target", "terminal"][..], Some(2)),
        ("compare", &["compare"][..], None),
    ] {
        for (limit, flag, cap) in [
            ("input_bytes", "--input-bytes", "3"),
            ("work", "--work", "0"),
        ] {
            let mut args = [args, &["--json", "--detail", flag, cap, "-"]].concat();
            if operation == "compare" {
                args.push(&file);
            }
            let output = pipe(&args, input);
            assert_eq!(output.status.code(), Some(3), "{args:?}");
            assert!(output.stderr.is_empty(), "{args:?}");
            let json = Json::parse(&output.stdout);
            assert_eq!(json.field("schema_version").num(), 4);
            assert_eq!(json.field("operation").text(), operation);
            assert_eq!(json.field("status").text(), "incomplete");
            assert_eq!(json.field("limit").text(), limit);
            assert_eq!(json.field("detail_unavailable"), &Json::Bool(true));
            for key in [
                "source",
                "before_source",
                "after_source",
                "first_difference",
            ] {
                assert!(json.get(key).is_none(), "{args:?}: {key}");
            }
            if let Some(input_scanned) = input_scanned {
                let end = if limit == "work" { 0 } else { input_scanned };
                assert_eq!(json.field("scanned").span(), 0..end, "{args:?}");
                assert_eq!(json.field("counts"), &Json::Null);
                let findings = json.field("findings").list();
                if end > 0 && matches!(operation, "inspect" | "profile") {
                    let [finding] = findings else {
                        panic!("expected one finding: {args:?}");
                    };
                    assert_eq!(finding.field("source").span(), 1..2, "{args:?}");
                } else {
                    assert!(findings.is_empty(), "{args:?}");
                }
            } else {
                assert_eq!(json.field("before").text(), "-");
                assert_eq!(json.field("after").text(), file);
            }
        }
    }
}

#[test]
fn completed_checks_use_remaining_work_for_detail_and_raw_output() {
    for (args, spent) in [
        (&[][..], 7),
        (&["--limit", "bytes=1"][..], 1),
        (&["target", "code-bidi"][..], 2),
        (&["target", "terminal"][..], 2),
        (&["target", "hn", "title"][..], 32),
    ] {
        for (extra, available) in [(0, false), (1, true)] {
            let work = (spent + extra).to_string();
            let output = pipe(
                &[args, &["--work", &work, "--json", "--detail", "-"]].concat(),
                b"a",
            );
            assert!(output.stderr.is_empty(), "{args:?}: {:?}", output.stderr);
            let report = Json::parse(&output.stdout);
            assert_ne!(report.field("status").text(), "incomplete", "{args:?}");
            assert_eq!(
                report.get("source").map(Json::text),
                available.then_some("a"),
                "{args:?}"
            );
            assert_eq!(
                report.get("detail_unavailable"),
                (!available).then_some(&Json::Bool(true)),
                "{args:?}",
            );
        }
    }

    let args = ["--limit", "bytes=1", "--write", "--work"];
    let exhausted = pipe(&[args.as_slice(), &["1"]].concat(), b"a");
    assert_eq!(exhausted.status.code(), Some(3));
    assert!(exhausted.stdout.is_empty());
    assert!(
        exhausted
            .stderr
            .starts_with(b"profile: incomplete (work budget exhausted)")
    );
    let exact = pipe(&[args.as_slice(), &["2"]].concat(), b"a");
    assert_eq!(exact.status.code(), Some(0));
    assert_eq!(exact.stdout, b"a");
}

#[test]
fn edits_check_before_writing_and_report_budgets_are_visible() {
    let s = "hello 😀\u{0301}";
    let conflict = pipe(&["--repair", "emoji@1", "--write", "-"], s.as_bytes());
    assert_eq!(conflict.status.code(), Some(1));
    assert!(conflict.stdout.is_empty());
    assert!(
        String::from_utf8(conflict.stderr)
            .unwrap()
            .contains("would split a grapheme cluster at source bytes 6..12")
    );
    let malformed = pipe(&["--repair", "non-nfc@1", "--write", "-"], b"hello\xFF");
    assert_eq!(malformed.status.code(), Some(1));
    assert!(malformed.stdout.is_empty());
    let expanding = pipe(
        &[
            "--repair",
            "non-nfc@1",
            "--write",
            "--output-bytes",
            "3",
            "-",
        ],
        "\u{0344}".as_bytes(),
    );
    assert_eq!(expanding.status.code(), Some(3));
    assert!(expanding.stdout.is_empty());
    let success = pipe(&["--repair", "cr@1", "--write", "-"], b"x\r\n\r");
    assert_eq!(success.status.code(), Some(0));
    assert_eq!(success.stdout, b"x\n\n");
    assert_eq!(
        String::from_utf8(success.stderr).unwrap().lines().count(),
        1
    );
    let truncated = pipe(&["--json", "--input-bytes", "2"], "a😀".as_bytes());
    assert_eq!(truncated.status.code(), Some(3));
    let json = Json::parse(&truncated.stdout);
    assert_eq!(json.field("scanned").span(), 0..1);
    assert_eq!(json.field("utf8").text(), "undecided");
    assert_eq!(json.field("limit").text(), "input_bytes");
    let tiny_report = pipe(&["--json", "--output-bytes", "2"], b"a");
    assert_eq!(tiny_report.status.code(), Some(0));
    assert!(tiny_report.stdout.is_empty());
    assert_eq!(
        tiny_report.stderr,
        b"inspect: valid UTF-8 (report exceeds output byte budget)\n"
    );
    let tiny_refusal = pipe(
        &[
            "--repair",
            "cr@1",
            "--limit",
            "bytes=0",
            "--output-bytes",
            "1",
            "--write",
            "-",
        ],
        b"\r",
    );
    assert_eq!(tiny_refusal.status.code(), Some(1));
    assert!(tiny_refusal.stdout.is_empty());
    assert_eq!(
        tiny_refusal.stderr,
        b"profile: refused (report exceeds output byte budget)\n"
    );
    let omitted = pipe(
        &["target", "terminal", "--json", "--findings", "0", "-"],
        b"a\x03",
    );
    assert_eq!(omitted.status.code(), Some(1));
    assert_eq!(
        Json::parse(&omitted.stdout).field("omitted_findings").num(),
        1
    );
}

#[test]
fn report_overflow_keeps_the_profile_verdict_and_any_fitting_location() {
    let rule = ["--reject", "bidi-controls@1"];
    let run = |options: &[&str], input| pipe(&[rule.as_slice(), options].concat(), input);
    let input = "\u{202E}".as_bytes();
    let refused = run(&["--output-bytes", "16"], input);
    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(refused.stdout, b"refused\n");
    let refused = run(&["--output-bytes", "30"], input);
    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(refused.stdout, b"refused (bidi-controls@1)\n");
    let refused = run(&["--output-bytes", "50"], input);
    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(
        refused.stdout,
        b"refused (bidi-controls@1 at source bytes 0..3)\n"
    );
    let refused = run(&["--json", "--output-bytes", "150"], input);
    assert_eq!(refused.status.code(), Some(1));
    let report = Json::parse(&refused.stdout);
    assert_eq!(report.field("status").text(), "refused");
    assert_eq!(report.field("reason").text(), "bidi-controls@1");
    assert_eq!(
        report
            .field("refusal_location")
            .field("spans")
            .list()
            .first()
            .unwrap()
            .span(),
        0..3
    );

    let refused = run(&["--json", "--output-bytes", "138"], input);
    assert_eq!(refused.status.code(), Some(1));
    let report = Json::parse(&refused.stdout);
    assert_eq!(report.field("reason").text(), "bidi-controls@1");
    let location = report.field("refusal_location");
    assert_eq!(location.field("text").text(), "input");
    assert_eq!(location.field("spans"), &Json::Null);

    let refused = run(&["--json", "--output-bytes", "95"], input);
    assert_eq!(refused.status.code(), Some(1));
    let report = Json::parse(&refused.stdout);
    assert_eq!(report.field("status").text(), "refused");
    assert_eq!(report.field("reason").text(), "bidi-controls@1");
    assert!(report.get("refusal_location").is_none());

    let refused = run(&["--json", "--output-bytes", "75"], input);
    assert_eq!(refused.status.code(), Some(1));
    let report = Json::parse(&refused.stdout);
    assert_eq!(report.field("status").text(), "refused");
    assert!(report.get("reason").is_none());

    let passed = run(&["--output-bytes", "5"], b"a");
    assert_eq!(passed.status.code(), Some(0));
    assert_eq!(passed.stdout, b"pass\n");
    let full = run(&[], b"a");
    assert!(
        full.stdout
            .starts_with(b"profile: pass | 1 byte, 1 scalar, 1 UTF-16 unit, 1 grapheme cluster")
    );
}

#[test]
fn short_mastodon_refusal_keeps_the_deciding_warning_without_a_span() {
    let args = [
        "--dest",
        "mastodon",
        "--content-warning",
        "\r\u{202E}",
        "--repair",
        "cr@1",
        "--reject",
        "bidi-controls@1",
        "--work",
        "17",
        "--output-bytes",
    ];
    let json = pipe(&[args.as_slice(), &["200", "--json"]].concat(), b"a");
    assert_eq!(json.status.code(), Some(1));
    assert!(json.stderr.is_empty());
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("status").text(), "refused");
    assert_eq!(report.field("reason").text(), "bidi-controls@1");
    let location = report.field("refusal_location");
    assert_eq!(location.field("text").text(), "mastodon_warning");
    assert_eq!(location.field("spans"), &Json::Null);
    assert_eq!(report.field("findings_complete"), &Json::Bool(false));

    let text = pipe(&[args.as_slice(), &["74"]].concat(), b"a");
    assert_eq!(text.status.code(), Some(1));
    assert!(text.stderr.is_empty());
    assert_eq!(
        text.stdout,
        b"refused (bidi-controls@1 in content warning) (findings incomplete)\n"
    );
}

#[test]
fn short_target_refusal_keeps_the_deciding_rule_with_no_retained_findings() {
    let output = pipe(
        &[
            "target",
            "code-bidi",
            "-",
            "--json",
            "--findings",
            "0",
            "--output-bytes",
            "140",
        ],
        "\u{202E}".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("status").text(), "refused");
    assert_eq!(report.field("reason").text(), "bidi_control");
    let location = report.field("refusal_location");
    assert_eq!(location.field("text").text(), "input");
    let [span] = location.field("spans").list() else {
        panic!("expected the deciding span");
    };
    assert_eq!(span.span(), 0..3);
}

#[test]
fn refusal_text_reports_that_remaining_findings_are_unavailable() {
    let args = ["--reject", "tag-payloads@1", "--work", "7", "-"];
    let input = "\u{E0061}x".as_bytes();
    let output = pipe(&args, input);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
    let report = std::str::from_utf8(&output.stdout).unwrap();
    assert!(report.contains("refused (tag-payloads@1 matched tag payload"));
    assert!(report.contains("Remaining findings unavailable within the processing budgets."));
    let json = pipe(&[&["--json"], args.as_slice()].concat(), input);
    assert_eq!(json.status.code(), Some(1));
    assert_eq!(
        Json::parse(&json.stdout).field("findings_complete"),
        &Json::Bool(false)
    );
}

#[test]
fn compact_reports_keep_incomplete_findings_at_each_fitting_size() {
    let args = ["--work", "1", "--output-bytes"];
    for (cap, has_location, has_reason, incomplete) in [
        ("200", true, true, true),
        ("125", false, true, true),
        ("110", false, true, false),
        ("75", false, false, false),
    ] {
        let output = pipe(&[args.as_slice(), &[cap, "--json", "-"]].concat(), b"\xFFa");
        assert_eq!(output.status.code(), Some(1), "{cap}");
        assert!(output.stderr.is_empty(), "{cap}");
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("status").text(), "invalid_utf8");
        assert_eq!(report.get("refusal_location").is_some(), has_location);
        assert_eq!(
            report.get("reason").map(Json::text),
            has_reason.then_some("malformed_utf8")
        );
        assert_eq!(
            report.get("findings_complete"),
            incomplete.then_some(&Json::Bool(false))
        );
        assert!(report.get("findings").is_none());
    }

    for (cap, expected) in [
        (
            "80",
            "malformed UTF-8 (malformed_utf8 at source bytes 0..1) (findings incomplete)\n",
        ),
        ("52", "malformed UTF-8 (malformed_utf8 in source)\n"),
        ("20", "malformed UTF-8\n"),
    ] {
        let output = pipe(&[args.as_slice(), &[cap, "-"]].concat(), b"\xFFa");
        assert_eq!(output.status.code(), Some(1), "{cap}");
        assert!(output.stderr.is_empty(), "{cap}");
        assert_eq!(output.stdout, expected.as_bytes());
    }
}

#[test]
fn compact_reports_keep_unavailable_detail_for_a_completed_repair() {
    let args = ["--repair", "cr@1", "--detail", "--work", "6", "-"];
    let input = b"\r";
    let full = pipe(&[args.as_slice(), &["--json"]].concat(), input);
    let compact = pipe(
        &[args.as_slice(), &["--json", "--output-bytes", "130"]].concat(),
        input,
    );
    for output in [&full, &compact] {
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("status").text(), "pass");
        assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
        assert!(report.get("source").is_none() && report.get("output").is_none());
    }
    assert!(Json::parse(&compact.stdout).get("repairs").is_none());

    let compact = pipe(
        &[args.as_slice(), &["--output-bytes", "50"]].concat(),
        input,
    );
    assert_eq!(compact.status.code(), Some(0));
    assert!(compact.stderr.is_empty());
    assert_eq!(compact.stdout, b"pass (text detail unavailable)\n");
}

#[test]
fn compact_reports_can_keep_both_incomplete_findings_and_unavailable_detail() {
    let args = ["--detail", "--work", "1", "--output-bytes"];
    let json = pipe(
        &[args.as_slice(), &["199", "--json", "-"]].concat(),
        b"\xFFa",
    );
    assert_eq!(json.status.code(), Some(1));
    let report = Json::parse(&json.stdout);
    assert_eq!(report.field("reason").text(), "malformed_utf8");
    assert_eq!(report.field("findings_complete"), &Json::Bool(false));
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
    assert!(report.get("findings").is_none());

    let text = pipe(&[args.as_slice(), &["110", "-"]].concat(), b"\xFFa");
    assert_eq!(text.status.code(), Some(1));
    assert_eq!(
        text.stdout,
        b"malformed UTF-8 (malformed_utf8 at source bytes 0..1) (text detail unavailable) (findings incomplete)\n"
    );
}

#[test]
fn mastodon_report_distinguishes_an_unavailable_cutoff_from_no_fitting_prefix() {
    let args = [
        "--dest",
        "mastodon",
        "--content-warning",
        "cw",
        "--work",
        "1002",
        "-",
    ];
    let body = "a".repeat(499);
    let status = pipe(&args, body.as_bytes());
    assert_eq!(status.status.code(), Some(1));
    let report = std::str::from_utf8(&status.stdout).unwrap();
    assert!(report.contains("exceeded by 1. Fitting prefix unavailable within the work budget."));
    let json = pipe(&[&["--json"], args.as_slice()].concat(), body.as_bytes());
    assert_eq!(json.status.code(), Some(1));
    let json = Json::parse(&json.stdout);
    let [limit] = json.field("exceeded_limits").list() else {
        panic!("expected one exceeded limit");
    };
    assert_eq!(limit.field("last_boundary"), &Json::Null);
    assert_eq!(
        limit.field("fitting_boundary_unavailable"),
        &Json::Bool(true)
    );
    let compact = pipe(
        &[args.as_slice(), &["--json", "--output-bytes", "250"]].concat(),
        body.as_bytes(),
    );
    assert_eq!(compact.status.code(), Some(1));
    let compact = Json::parse(&compact.stdout);
    assert!(compact.get("counts").is_none());
    assert_eq!(
        compact.field("exceeded_limits"),
        json.field("exceeded_limits")
    );
    let compact = pipe(
        &[args.as_slice(), &["--output-bytes", "105"]].concat(),
        body.as_bytes(),
    );
    assert_eq!(compact.status.code(), Some(1));
    assert_eq!(
        compact.stdout,
        b"refused (length limit exceeded) (Mastodon weighted grapheme limit of 500, fitting prefix unavailable)\n"
    );
}

#[test]
fn compact_reports_keep_unavailable_limit_counts() {
    let args = ["--dest", "mastodon", "--work", "1020", "-"];
    let body = format!("{} http://a", "a".repeat(501));
    let full = pipe(&[args.as_slice(), &["--json"]].concat(), body.as_bytes());
    let compact = pipe(
        &[args.as_slice(), &["--json", "--output-bytes", "240"]].concat(),
        body.as_bytes(),
    );
    assert_eq!(compact.status.code(), Some(1));
    let compact = Json::parse(&compact.stdout);
    assert!(compact.get("counts").is_none());
    assert_eq!(
        compact.field("unavailable_limit_count"),
        Json::parse(&full.stdout).field("unavailable_limit_count")
    );
    let compact = pipe(
        &[args.as_slice(), &["--output-bytes", "125"]].concat(),
        body.as_bytes(),
    );
    assert_eq!(compact.status.code(), Some(1));
    assert_eq!(
        compact.stdout,
        b"refused (length limit exceeded) (Mastodon weighted grapheme limit of 500, final count and fitting prefix unavailable)\n"
    );
}

#[test]
fn compact_json_keeps_each_fitting_unavailable_boundary() {
    let args = [
        "--dest",
        "youtube-tags",
        "--repair",
        "emoji@1",
        "--limit",
        "bytes=1",
        "--limit",
        "scalars=1",
        "--limit",
        "utf16=1",
        "--json",
        "--work",
        "111",
        "-",
    ];
    let input = "aa😀b\ncccc".as_bytes();
    let full = pipe(&args, input);
    let full = Json::parse(&full.stdout);
    let limits = full.field("exceeded_limits").list();
    assert_eq!(limits.len(), 3);
    assert!(
        limits
            .iter()
            .all(|limit| limit.get("fitting_boundary_unavailable").is_some())
    );
    for (cap, retained) in [("230", 1), ("330", 2), ("450", 3)] {
        let output = pipe(&[args.as_slice(), &["--output-bytes", cap]].concat(), input);
        assert_eq!(output.status.code(), Some(1));
        let compact = Json::parse(&output.stdout);
        assert!(compact.get("counts").is_none());
        assert_eq!(
            compact.field("exceeded_limits").list(),
            limits.get(..retained).unwrap()
        );
    }
}

#[test]
fn full_reports_keep_the_decision_at_zero_findings() {
    let cases = [
        (
            &[][..],
            &b"a\xFF\xFE"[..],
            "invalid_utf8",
            "malformed_utf8",
            1..2,
        ),
        (
            &["--reject", "tag-payloads@1"],
            "\u{E0061}".as_bytes(),
            "refused",
            "tag-payloads@1 matched tag payload outside a flag or legacy language tag",
            0..4,
        ),
        (
            &["--reject", "tag-payloads@1"],
            b"a\xFF",
            "invalid_utf8",
            "malformed_utf8",
            1..2,
        ),
        (
            &["target", "code-bidi"],
            "\u{202E}".as_bytes(),
            "refused",
            "bidi_control matched RIGHT-TO-LEFT OVERRIDE (U+202E)",
            0..3,
        ),
        (
            &["--dest", "youtube-title"],
            b"a<\0",
            "refused",
            "LESS-THAN SIGN (U+003C). YouTube video metadata cannot contain angle brackets",
            1..2,
        ),
        (&["target", "terminal"], b"a\x03", "attention", "etx", 1..2),
        (
            &["target", "hn", "title"],
            b" ",
            "attention",
            "blank_title",
            0..1,
        ),
        (
            &["target", "hn", "url"],
            b"x",
            "unknown",
            "story_url_replacement",
            0..1,
        ),
    ];
    let check = |operation: &[&str], draft: &[u8], status, reason, span: std::ops::Range<usize>| {
        let args = [operation, &["--findings", "0", "-"]].concat();
        let text = pipe(&args, draft);
        assert_eq!(text.status.code(), Some(1), "{args:?}");
        assert!(
            std::str::from_utf8(&text.stdout)
                .unwrap()
                .lines()
                .next()
                .unwrap()
                .contains(&format!(
                    "{reason} at source bytes {}..{}",
                    span.start, span.end
                )),
            "{args:?}: {:?}",
            text.stdout
        );

        let output = pipe(&[&["--json"], args.as_slice()].concat(), draft);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let report = Json::parse(&output.stdout);
        assert_eq!(report.field("status").text(), status, "{args:?}");
        assert_eq!(report.field("reason").text(), reason, "{args:?}");
        let location = report.field("refusal_location");
        assert_eq!(location.field("text").text(), "input", "{args:?}");
        let [recorded] = location.field("spans").list() else {
            panic!("expected one deciding span: {args:?}");
        };
        assert_eq!(recorded.span(), span, "{args:?}");
        assert!(report.field("findings").list().is_empty(), "{args:?}");
        assert!(report.field("omitted_findings").num() > 0, "{args:?}");
    };
    for (operation, draft, status, reason, span) in cases {
        check(operation, draft, status, reason, span);
    }
    for field in ["show-body", "ask-body", "tell-body", "comment", "about"] {
        check(
            &["target", "hn", field],
            b"aa\n\nbb",
            "attention",
            "paragraph_break",
            2..4,
        );
    }

    let file = format!("{FIXTURES}/invalid.input");
    let args = ["compare", "--findings", "0", "-", &file];
    let text = pipe(&args, b"\xFE");
    assert_eq!(text.status.code(), Some(1));
    assert_eq!(text.stdout, b"compare: bytes differ at byte 0\n");
    let output = pipe(&[&["--json"], args.as_slice()].concat(), b"\xFE");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("status").text(), "different");
    assert_eq!(report.field("first_difference").num(), 0);
}

#[test]
fn json_keeps_the_same_reason_when_mapping_runs_out_of_work() {
    let args = [
        "--json",
        "--reject",
        "bidi-controls@1",
        "--repair",
        "cr@1",
        "--findings",
        "0",
    ];
    let draft = "\r\u{202E}".as_bytes();
    let short = pipe(&[&args[..], &["--work", "14"]].concat(), draft);
    let full = pipe(&args, draft);
    assert_eq!(short.status.code(), Some(1));
    assert_eq!(full.status.code(), Some(1));
    let short = Json::parse(&short.stdout);
    let full = Json::parse(&full.stdout);
    assert_eq!(short.field("reason"), full.field("reason"));
    let location = short.field("refusal_location");
    assert_eq!(location.field("text").text(), "input");
    assert_eq!(location.field("spans"), &Json::Null);
    assert_eq!(
        full.field("refusal_location")
            .field("spans")
            .list()
            .first()
            .unwrap()
            .span(),
        1..4
    );
}

#[test]
fn profile_refusal_describes_the_edited_line_or_explains_the_edit_conflict() {
    let line = pipe(
        &[
            "--reject",
            "cr@1",
            "--repair",
            "emoji@1",
            "--reject",
            "non-nfc@1",
            "--detail",
            "--json",
            "--findings",
            "0",
            "-",
        ],
        "\r😀x".as_bytes(),
    );
    assert_eq!(line.status.code(), Some(1));
    let report = Json::parse(&line.stdout);
    assert_eq!(report.field("refused_candidate").text(), "\\u{000D}x");
    assert!(report.get("output").is_none());
    assert_eq!(
        report.field("reason").text(),
        "cr@1 matched CARRIAGE RETURN (CR) (U+000D)"
    );

    for (text, reason, spans) in [
        (
            "😀\u{301}",
            "emoji@1 would split a grapheme cluster",
            std::iter::once(0..6).collect(),
        ),
        (
            "🇫😀🇮",
            "emoji@1 would change grapheme boundaries outside the repaired span",
            vec![0..4, 8..12],
        ),
        (
            "🇦😀🇦",
            "emoji@1 would change grapheme boundaries outside the repaired span",
            vec![0..4, 8..12],
        ),
    ] {
        let response = pipe(
            &["--repair", "emoji@1", "--json", "--findings", "0", "-"],
            text.as_bytes(),
        );
        assert_eq!(response.status.code(), Some(1));
        let report = Json::parse(&response.stdout);
        assert_eq!(report.field("reason").text(), reason);
        assert!(
            report
                .field("refusal_location")
                .field("spans")
                .list()
                .iter()
                .map(Json::span)
                .eq(spans)
        );
    }
}

#[test]
fn the_cli_requires_one_current_operation() {
    let help = command().arg("--help").output().unwrap();
    let text = std::str::from_utf8(&help.stdout).unwrap();
    for legacy in [
        "--packs",
        "--profile",
        "--hn",
        "--compare",
        "--codepoints",
        "strict-readable",
    ] {
        assert!(!text.contains(legacy), "{legacy}");
    }
    for args in [
        &["--profile", "strict-readable-unicode-v5", "-"][..],
        &["--reject", "unknown@1", "-"][..],
        &["--repair", "bidi-controls@1", "-"][..],
        &["--repair", "emoji@1", "--reject", "emoji@1", "-"][..],
        &["target", "hn", "invalid-surface", "-"][..],
        &["--repair", "cr@1", "--json", "--write", "-"][..],
        &["compare", "-", "-"][..],
    ] {
        assert_eq!(
            command().args(args).output().unwrap().status.code(),
            Some(2),
            "{args:?}"
        );
    }
}

#[test]
fn json_reports_preset_and_custom_actions_with_original_ranges() {
    let input = "Cafe\u{301}\u{202E}".as_bytes();
    let text = pipe(&["--dest", "x", "--reject", "bidi-controls@1"], input);
    assert_eq!(text.status.code(), Some(1));
    assert!(
        String::from_utf8(text.stdout)
            .unwrap()
            .ends_with(" | pinned reference implementation for destination checks\n")
    );
    let args = [
        "--json",
        "--detail",
        "--dest",
        "x",
        "--reject",
        "bidi-controls@1",
    ];
    let refused = pipe(&args, input);
    assert_eq!(refused.status.code(), Some(1));
    let report = Json::parse(&refused.stdout);
    assert_eq!(report.field("schema_version").num(), 4);
    assert_eq!(report.field("preset").text(), "x-post@2026-12");
    let [reject, repair] = report.field("rules").list() else {
        panic!("expected both selected rules");
    };
    assert_eq!(reject.field("id").text(), "bidi-controls@1");
    assert_eq!(reject.field("action").text(), "reject");
    assert_eq!(repair.field("id").text(), "non-nfc@1");
    assert_eq!(repair.field("action").text(), "repair");
    let [finding, observation] = report.field("findings").list() else {
        panic!("expected a rule match and a source observation");
    };
    assert_eq!(finding.field("rule").text(), "bidi-controls@1");
    assert_eq!(finding.field("source").span(), 6..9);
    assert_eq!(observation.field("rule"), &Json::Null);
    assert!(report.field("repairs").list().is_empty());

    let passing = pipe(&args, "Cafe\u{301}".as_bytes());
    assert_eq!(passing.status.code(), Some(0));
    let report = Json::parse(&passing.stdout);
    let [repair] = report.field("repairs").list() else {
        panic!("expected the NFC repair");
    };
    assert_eq!(repair.field("id").text(), "non-nfc@1");
    assert_eq!(repair.field("source").span(), 3..6);
    assert_eq!(report.field("output").text(), r"Caf\u{00E9}");

    let tagged = pipe(
        &[
            "--json",
            "--reject",
            "tag-payloads@1",
            "--repair",
            "non-nfc@1",
        ],
        "e\u{0301} \u{E0001}\u{E0065}\u{E006E}".as_bytes(),
    );
    assert_eq!(tagged.status.code(), Some(0));
    let report = Json::parse(&tagged.stdout);
    for kind in ["tag payload", "legacy language tag"] {
        assert_eq!(
            report
                .field("findings")
                .list()
                .iter()
                .filter(|finding| finding.field("name").text() == kind)
                .count(),
            1
        );
    }
}

#[cfg(unix)]
#[test]
fn unsafe_path_names_are_escaped_in_errors() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let path = OsStr::from_bytes(b"missing-\xFF\x1B-\\");
    let output = command().arg(path).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        std::str::from_utf8(&output.stderr)
            .unwrap()
            .contains(r"missing-\xFF\u{001B}-\\")
    );
}

#[test]
fn mastodon_warning_reports_its_own_findings_and_repaired_output() {
    let options = ["--dest", "mastodon", "--content-warning", "é\u{202E}"];
    let reject = ["--reject", "bidi-controls@1"];
    let text = pipe(&[&options[..], &reject[..]].concat(), b"Body");
    assert_eq!(text.status.code(), Some(1));
    assert!(
        String::from_utf8(text.stdout)
            .unwrap()
            .contains("RIGHT-TO-LEFT OVERRIDE (U+202E) at content warning bytes 2..5")
    );
    let json = pipe(
        &[&options[..], &reject[..], &["--json", "--detail"]].concat(),
        b"Body",
    );
    assert_eq!(json.status.code(), Some(1));
    let report = Json::parse(&json.stdout);
    let [finding] = report.field("findings").list() else {
        panic!("expected a warning finding");
    };
    assert_eq!(finding.field("rule").text(), "bidi-controls@1");
    assert_eq!(finding.field("text").text(), "mastodon_warning");
    assert_eq!(finding.field("source").span(), 2..5);
    assert_eq!(report.field("warning_source").text(), r"\u{00E9}\u{202E}");

    let repair = [
        "--dest",
        "mastodon",
        "--content-warning",
        "Cafe\u{301}",
        "--repair",
        "non-nfc@1",
    ];
    let output = pipe(&[&repair[..], &["--json", "--detail"]].concat(), b"Body");
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("warning_output").text(), r"Caf\u{00E9}");
    assert!(report.get("output").is_none());
    let [edit] = report.field("repairs").list() else {
        panic!("expected a warning repair");
    };
    assert_eq!(edit.field("text").text(), "mastodon_warning");
    assert_eq!(edit.field("source").span(), 3..6);
    let refused = pipe(
        &[&repair[..], &["--json", "--detail", "--limit", "bytes=3"]].concat(),
        b"Body",
    );
    assert_eq!(refused.status.code(), Some(1));
    let report = Json::parse(&refused.stdout);
    assert_eq!(
        report.field("refused_candidate_warning").text(),
        r"Caf\u{00E9}"
    );
    assert!(report.get("warning_output").is_none());
    let output = pipe(&[&repair[..], &["--write"]].concat(), b"Body");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("cannot return a repaired content warning")
    );

    for args in [
        &["--dest", "bluesky", "--content-warning", "warning"][..],
        &["--dest", "mastodon-content-warning", "--mastodon-quote"][..],
        &["--mastodon-quote"][..],
    ] {
        let output = pipe(args, b"");
        assert_eq!(output.status.code(), Some(2));
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .contains("requires the Mastodon status preset")
        );
    }
}

#[test]
fn invalid_mastodon_body_omits_the_unexamined_warning() {
    let warning = "w".repeat(64 * 1024);
    let work = (warning.len() + 2).to_string();
    let args = [
        "--dest",
        "mastodon",
        "--detail",
        "--work",
        &work,
        "--content-warning",
        &warning,
    ];
    let output = pipe(&[&args[..], &["--json"]].concat(), b"\xFF");
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("scanned").span(), 0..1);
    assert_eq!(report.field("source").text(), r"\xFF");
    assert!(report.get("warning_source").is_none());
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
    let output = pipe(&args, b"\xFF");
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(r"\xFF"));
    assert!(!text.contains("Content warning"));
}

#[test]
fn youtube_tag_reports_include_tag_local_offsets_and_repaired_boundaries() {
    let output = pipe(
        &[
            "--dest",
            "youtube-tags",
            "--reject",
            "bidi-controls@1",
            "--json",
        ],
        "stars\né\u{202E}sky".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let finding = report
        .field("findings")
        .list()
        .iter()
        .find(|f| f.field("rule") != &Json::Null)
        .unwrap();
    assert_eq!(finding.field("text").text(), "youtube_tag");
    assert_eq!(finding.field("tag_index").num(), 1);
    assert_eq!(finding.field("source").span(), 2..5);

    let args = ["--dest", "youtube-tags", "--repair", "cr@1"];
    let output = pipe(
        &[&args[..], &["--json", "--detail"]].concat(),
        b"stars\na\rb",
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    let [repair] = report.field("repairs").list() else {
        panic!("expected one tag repair");
    };
    assert_eq!(repair.field("text").text(), "youtube_tag");
    assert_eq!(repair.field("tag_index").num(), 1);
    assert_eq!(repair.field("source").span(), 1..2);
    assert_eq!(report.field("output").text(), r"stars\u{000A}a\u{000A}b");
    let ranges: Vec<_> = report
        .field("output_tag_ranges")
        .list()
        .iter()
        .map(Json::span)
        .collect();
    assert_eq!(ranges, [0..5, 6..9]);

    let output = pipe(&[&args[..], &["--write"]].concat(), b"stars\na\rb");
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("cannot preserve the repaired YouTube tag boundaries")
    );
    let output = pipe(
        &["--dest", "youtube-tags", "--repair", "non-nfc@1", "--write"],
        "stars\nCafe\u{301}".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, "stars\nCafé".as_bytes());
}

#[test]
fn mismatched_context_is_reported_before_opening_input() {
    let args = ["--dest", "x", "--content-warning", "CW"];
    let expected_error = b"text-inspect: this context requires the Mastodon status preset\n";
    let missing = command()
        .args(args)
        .arg("no-such-inspector-input")
        .current_dir(FIXTURES)
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert_eq!(missing.stderr, expected_error);

    let output = run_with_stdin_open(&args, b"");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(output.stderr, expected_error);
}

#[test]
fn mastodon_warning_reserves_the_input_budget_before_reading_the_body() {
    let args = ["--dest", "mastodon", "--content-warning", "CW"];
    let oversize = [&args[..], &["--input-bytes", "1", "--json", "--detail"]].concat();
    let output = run_with_stdin_open(&oversize, b"");
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stderr.is_empty());
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("limit").text(), "input_bytes");
    assert_eq!(report.field("scanned").span(), 0..0);
    assert_eq!(report.field("utf8").text(), "undecided");
    assert!(report.get("warning_source").is_none());

    let bounded = [&args[..], &["--input-bytes", "4", "--json"]].concat();
    let output = run_with_stdin_open(&bounded, b"abc");
    assert_eq!(output.status.code(), Some(3));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("limit").text(), "input_bytes");
    assert_eq!(report.field("scanned").span(), 0..2);
    assert_eq!(pipe(&bounded, b"ab").status.code(), Some(0));
}

#[cfg(unix)]
#[test]
fn mastodon_warning_checks_both_budgets_before_decoding() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    let warning = "w".repeat(64 * 1024);
    let output = run_with_stdin_open(
        &[
            "--dest",
            "mastodon",
            "--content-warning",
            &warning,
            "--input-bytes",
            "1",
            "--work",
            "0",
            "--json",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(
        Json::parse(&output.stdout).field("limit").text(),
        "input_bytes"
    );

    for (input, work, expected) in [
        ("1", "0", "input_bytes"),
        ("2", "1", "work"),
        ("2", "2", ""),
    ] {
        let output = command()
            .args([
                "--dest",
                "mastodon",
                "--input-bytes",
                input,
                "--work",
                work,
                "--json",
                "--content-warning",
            ])
            .arg(OsStr::from_bytes(b"w\xFF"))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        if expected.is_empty() {
            assert_eq!(output.status.code(), Some(2));
            assert_eq!(
                output.stderr,
                b"text-inspect: --content-warning requires UTF-8 text\n"
            );
        } else {
            assert_eq!(output.status.code(), Some(3));
            assert_eq!(Json::parse(&output.stdout).field("limit").text(), expected);
        }
    }
    for (work, status) in [("7", 3), ("8", 0)] {
        let output = pipe(
            &[
                "--dest",
                "mastodon",
                "--content-warning",
                "CW",
                "--work",
                work,
            ],
            b"ab",
        );
        assert_eq!(output.status.code(), Some(status));
    }
}

fn run_with_stdin_open(args: &[&str], input: &[u8]) -> Output {
    let mut child = command()
        .args(args)
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !input.is_empty() {
        child.stdin.as_mut().unwrap().write_all(input).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let exited_before_stdin_closed = loop {
        if child.try_wait().unwrap().is_some() {
            break true;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            break false;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let output = child.wait_with_output().unwrap();
    assert!(exited_before_stdin_closed, "{args:?} waited for EOF");
    output
}

#[test]
fn youtube_write_checks_the_exact_candidate_bytes() {
    let args = ["--dest", "youtube-tags", "--repair", "emoji@1"];
    let input = "stars\n😀";
    let detail = pipe(
        &[&args[..], &["--json", "--detail"]].concat(),
        input.as_bytes(),
    );
    assert_eq!(detail.status.code(), Some(0));
    let report = Json::parse(&detail.stdout);
    assert_eq!(report.field("output").text(), r"stars\u{000A}");
    let ranges: Vec<_> = report
        .field("output_tag_ranges")
        .list()
        .iter()
        .map(Json::span)
        .collect();
    assert_eq!(ranges, [0..5, 6..6]);

    let write = [&args[..], &["--write"]].concat();
    let refused = pipe(&write, input.as_bytes());
    assert_eq!(refused.status.code(), Some(2));
    assert!(refused.stdout.is_empty());
    assert!(
        String::from_utf8(refused.stderr)
            .unwrap()
            .contains("cannot preserve the repaired YouTube tag boundaries")
    );

    let accepted = pipe(&write, "stars\n😀\n".as_bytes());
    assert_eq!(accepted.status.code(), Some(0));
    assert_eq!(accepted.stdout, b"stars\n\n");

    let cr = ["--dest", "youtube-tags", "--repair", "cr@1", "--write"];
    let limited = pipe(&[&cr[..], &["--work", "95"]].concat(), b"ab\rcd");
    assert_eq!(limited.status.code(), Some(3));
    assert!(limited.stdout.is_empty());
    let exact = pipe(&[&cr[..], &["--work", "96"]].concat(), b"ab\rcd");
    assert_eq!(exact.status.code(), Some(2));
    assert!(exact.stdout.is_empty());
    assert!(
        String::from_utf8(exact.stderr)
            .unwrap()
            .contains("cannot preserve the repaired YouTube tag boundaries")
    );
}

#[test]
fn youtube_tag_limit_reports_the_fitting_count_and_byte_offset() {
    let tags = ['a', 'b', 'c', 'd', 'e'].map(|letter| letter.to_string().repeat(99));
    let input = format!("{}\n😀\n👍", tags.join("\n"));
    let args = ["--dest", "youtube-tags", "--repair", "emoji@1"];
    let output = pipe(&[&args[..], &["--json"]].concat(), input.as_bytes());
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let [limit] = report.field("exceeded_limits").list() else {
        panic!("expected one tag limit");
    };
    assert_eq!(limit.field("last_boundary").num(), 501);
    assert_eq!(limit.field("fitting_tags").num(), 6);

    let output = pipe(&args, input.as_bytes());
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("A fitting prefix contains 6 tags and ends at candidate byte offset 501.")
    );
}

#[test]
fn destination_and_custom_profiles_report_candidate_limits() {
    // https://github.com/twitter/twitter-text/blob/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/js/src/parseTweet.js#L26-L48
    let output = pipe(
        &["--json", "--detail", "--dest", "x-post@2026-12"],
        "cafe\u{301} https://example.com.".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("preset").text(), "x-post@2026-12");
    assert_eq!(
        report.field("destination_assurance").text(),
        "pinned-reference-implementation"
    );
    let length = report.field("destination_length");
    assert_eq!(length.field("unit").text(), "x-weighted");
    assert_eq!(length.field("count").num(), 29);
    assert_eq!(report.field("counts").field("bytes").num(), 27);
    assert_eq!(report.field("output_counts").field("bytes").num(), 26);
    assert_eq!(
        report.field("output").text(),
        r"caf\u{00E9} https://example.com."
    );

    // https://github.com/bluesky-social/bsky/blob/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/lexicons/app/bsky/feed/post.json
    let too_long = "x".repeat(301);
    let output = pipe(
        &["--json", "--dest", "bluesky-post@2026-12"],
        too_long.as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("preset").text(), "bluesky-post@2026-12");
    let limit = report.field("exceeded_limits").list().first().unwrap();
    assert_eq!(limit.field("unit").text(), "graphemes");
    assert_eq!(limit.field("over_by").num(), 1);
    assert_eq!(limit.field("last_boundary").num(), 300);

    // https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/validators/status_length_validator.rb#L16-L43
    let output = pipe(
        &[
            "--json",
            "--dest",
            "mastodon-status@2026-12",
            "--content-warning",
            "news",
        ],
        b"https://example.com/post",
    );
    assert_eq!(output.status.code(), Some(0));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("preset").text(), "mastodon-status@2026-12");
    assert_eq!(
        report.field("destination_assurance").text(),
        "reference-approximation"
    );
    let count = report.field("destination_length");
    assert_eq!(count.field("unit").text(), "mastodon-weighted");
    assert_eq!(count.field("count").num(), 27);
    assert_eq!(report.field("unicode").text(), text_policy::UNICODE_VERSION);

    // https://github.com/mastodon/mastodon/blob/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b/app/services/post_status_service.rb#L82-L85
    let warning = format!("https://example.com/{}", "a".repeat(482));
    let output = pipe(
        &[
            "--json",
            "--dest",
            "mastodon-status@2026-12",
            "--content-warning",
            &warning,
            "--mastodon-quote",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let limit = report.field("exceeded_limits").list().first().unwrap();
    assert_eq!(limit.field("last_boundary"), &Json::Null);

    let output = pipe(&["--help"], b"");
    assert_eq!(output.status.code(), Some(0));
    let help = String::from_utf8(output.stdout).unwrap();
    for (alias, preset) in text_policy::Profile::presets() {
        assert!(
            help.lines()
                .any(|line| { line.split_whitespace().eq([alias, preset.id]) })
        );
    }

    let output = pipe(
        &[
            "--repair",
            "cr@1",
            "--repair",
            "non-nfc@1",
            "--limit",
            "bytes=3",
            "--write",
        ],
        "e\u{301}\r\n".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, "é\n".as_bytes());

    let output = command()
        .args(["--dest", "bluesky", "--limit", "bytes=3"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}

#[test]
fn interrupted_warning_check_omits_the_warning_source() {
    let warning = format!("\u{202E}{}", "a".repeat(64 * 1024));
    let work = (warning.len() + 3).to_string();
    let args = [
        "--dest",
        "mastodon",
        "--content-warning",
        &warning,
        "--reject",
        "bidi-controls@1",
        "--work",
        &work,
        "--detail",
    ];
    let result = pipe(&[&args[..], &["--json"]].concat(), b"a");
    assert_eq!(result.status.code(), Some(1));
    let report = Json::parse(&result.stdout);
    assert!(
        report
            .field("reason")
            .text()
            .contains("RIGHT-TO-LEFT OVERRIDE")
    );
    assert!(report.get("source").is_none());
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
    assert!(report.get("warning_source").is_none());
    assert!(report.get("refused_candidate_warning").is_none());
}

#[test]
fn detail_omits_unexamined_fields_after_a_refusal() {
    let args = [
        "--dest",
        "mastodon",
        "--limit",
        "bytes=1",
        "--content-warning",
        "unread",
        "--work",
        "8",
        "--detail",
    ];
    let output = pipe(&args, b"ab");
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("text detail is unavailable"));
    assert!(!text.contains("Source \"-\"  ab"));
    assert!(!text.contains("unread"));
    let output = pipe(&[&args[..], &["--json"]].concat(), b"ab");
    let report = Json::parse(&output.stdout);
    assert!(report.get("source").is_none());
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
    assert!(report.get("warning_source").is_none());
    assert!(report.get("refused_candidate_warning").is_none());

    let output = pipe(
        &[
            "--dest",
            "youtube-tags",
            "--reject",
            "bidi-controls@1",
            "--work",
            "32",
            "--detail",
            "--json",
        ],
        "first\u{202E}\nunread".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert!(report.get("source").is_none());
    assert!(report.get("refused_candidate").is_none());
    assert!(report.get("refused_candidate_tag_ranges").is_none());
    assert_eq!(report.field("detail_unavailable"), &Json::Bool(true));
}

#[test]
fn a_zulip_prefix_that_trims_to_empty_is_not_reported_as_fitting() {
    let args = ["--dest", "zulip-message", "--limit", "scalars=2"];
    let output = pipe(&args, b"   a");
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("No fitting prefix found before the limit was exceeded."));
    let output = pipe(&[&args[..], &["--json"]].concat(), b"   a");
    let report = Json::parse(&output.stdout);
    let [limit] = report.field("exceeded_limits").list() else {
        panic!("expected one exceeded limit");
    };
    assert_eq!(limit.field("last_boundary"), &Json::Null);
}

#[test]
fn bluesky_byte_cutoff_keeps_the_combining_mark_with_its_base() {
    let input = format!("{}b\u{0301}", "a".repeat(2999));
    let output = pipe(&["--dest", "bluesky", "--json"], input.as_bytes());
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let bytes = report
        .field("exceeded_limits")
        .list()
        .iter()
        .find(|limit| limit.field("unit").text() == "bytes")
        .unwrap();
    assert_eq!(bytes.field("last_boundary").num(), 2999);
}

#[test]
fn a_discourse_body_prefix_that_trims_to_empty_has_no_boundary() {
    let output = pipe(
        &["--dest", "discourse-first-post", "--limit", "bytes=2"],
        b"   aaaaaaaaaaaaaaaaaaaa",
    );
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("No fitting prefix found before the limit was exceeded."));
}

#[test]
fn youtube_destination_refusals_report_the_original_tag_location() {
    for (input, index, end, reason) in [
        ("ok\nx", 1, 1, "single Latin-1 characters"),
        ("ok\nré\nré", 2, 3, "YouTube drops duplicate tags"),
        ("ok\n😀x", 1, 5, "single Latin-1 characters"),
    ] {
        let args = ["--dest", "youtube-tags", "--repair", "emoji@1"];
        let output = pipe(&args, input.as_bytes());
        assert_eq!(output.status.code(), Some(1));
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains(&format!(
            "{reason} at YouTube tag {} bytes 0..{end}",
            index + 1
        )));

        let output = pipe(&[&args[..], &["--json"]].concat(), input.as_bytes());
        assert_eq!(output.status.code(), Some(1));
        let report = Json::parse(&output.stdout);
        assert!(report.field("reason").text().contains(reason));
        let location = report.field("refusal_location");
        assert_eq!(location.field("text").text(), "youtube_tag");
        assert_eq!(location.field("tag_index").num(), index);
        let [span] = location.field("spans").list() else {
            panic!("expected one tag-local span");
        };
        assert_eq!(span.list(), &[Json::Number(0), Json::Number(end)]);
    }
}

#[test]
fn repaired_discourse_prefix_uses_the_output_coordinates() {
    let args = [
        "--dest",
        "discourse-pm-title",
        "--repair",
        "non-nfc@1",
        "--limit",
        "bytes=6",
        "--input-bytes",
        "4",
        "--detail",
    ];
    let input = "\u{0958}a".as_bytes();
    let output = pipe(&args, input);
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("A fitting prefix ends at candidate byte offset 6."));
    let output = pipe(&[&args[..], &["--json"]].concat(), input);
    let report = Json::parse(&output.stdout);
    let [limit] = report.field("exceeded_limits").list() else {
        panic!("expected one byte limit");
    };
    assert_eq!(limit.field("last_boundary").num(), 6);
    assert_eq!(
        report.field("refused_candidate").text(),
        r"\u{0915}\u{093C}a"
    );
    assert!(report.get("output").is_none());
}

#[test]
fn repaired_youtube_cutoff_requires_returned_candidate() {
    let args = [
        "--dest",
        "youtube-tags",
        "--repair",
        "non-nfc@1",
        "--limit",
        "bytes=5",
        "--detail",
    ];
    let input = "Cafe\u{301}\nstars".as_bytes();
    let output = pipe(&[&args[..], &["--json"]].concat(), input);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let [limit] = report.field("exceeded_limits").list() else {
        panic!("expected one byte limit");
    };
    assert_eq!(limit.field("last_boundary").num(), 5);
    assert_eq!(
        report.field("refused_candidate").text(),
        r"Caf\u{00E9}\u{000A}stars"
    );
    assert!(report.get("output").is_none());
    assert!(report.get("output_tag_ranges").is_none());
    let [first, second] = report.field("refused_candidate_tag_ranges").list() else {
        panic!("expected two tag ranges");
    };
    assert_eq!(first.span(), 0..5);
    assert_eq!(second.span(), 6..11);

    let args = [&args[..], &["--work", "66"]].concat();
    let output = pipe(&args, input);
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Fitting prefix unavailable because no candidate text was returned."));
    assert!(!text.contains("candidate byte offset"));
    let output = pipe(&[&args[..], &["--json"]].concat(), input);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    let [limit] = report.field("exceeded_limits").list() else {
        panic!("expected one byte limit");
    };
    assert_eq!(limit.field("last_boundary"), &Json::Null);
    assert_eq!(
        limit.field("fitting_boundary_unavailable"),
        &Json::Bool(true)
    );
    assert!(report.get("refused_candidate").is_none());
}
