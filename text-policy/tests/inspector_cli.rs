#![allow(clippy::panic, clippy::unwrap_used)]

mod support {
    pub mod inspector;
}
use support::inspector::{Json, command, pipe};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/inspector");

#[test]
fn report_headlines_and_json_match_golden_output() {
    for (name, args, code) in [
        ("arabic", &["arabic.input"][..], 0),
        (
            "tags",
            &["--profile", "hidden-content@1", "tags.input"][..],
            1,
        ),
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
    let source = b"\x00literal \\u{202E}\xFF\xC3\xA9\xE2\x80\xAE!";
    let output = pipe(&["--json", "--detail"], source);
    assert_eq!(output.status.code(), Some(1));
    let json = Json::parse(&output.stdout);
    assert_eq!(json.field("schema_version").num(), 1);
    assert_eq!(json.field("status").text(), "invalid_utf8");
    assert_eq!(json.field("scanned").span(), 0..source.len());
    assert_eq!(
        json.field("source").text(),
        r"\u{0000}literal \\u{202E}\xFF\u{00E9}\u{202E}!"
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
fn code_bidi_refuses_all_literal_controls_including_balanced_isolates() {
    for c in [
        '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}',
        '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
    ] {
        let text = format!("// é{c}x");
        assert_eq!(pipe(&[], text.as_bytes()).status.code(), Some(0));
        assert_eq!(
            pipe(&["--profile", "hidden-content@1", "-"], text.as_bytes())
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
}

#[test]
fn incomplete_json_omits_detailed_source_for_every_report_operation() {
    let file = format!("{FIXTURES}/invalid.input");
    let input = "a\u{0003}😀".as_bytes();
    for (operation, args, input_scanned) in [
        ("inspect", &[][..], Some(2)),
        ("profile", &["--profile", "hidden-content@1"][..], Some(2)),
        ("code-bidi", &["target", "code-bidi"][..], Some(0)),
        ("hn/title", &["target", "hn", "title"][..], Some(0)),
        ("terminal", &["target", "terminal"][..], Some(0)),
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
            assert_eq!(json.field("schema_version").num(), 1);
            assert_eq!(json.field("operation").text(), operation);
            assert_eq!(json.field("status").text(), "incomplete");
            assert_eq!(json.field("limit").text(), limit);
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
                if end > 0 {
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
fn edits_check_before_writing_and_report_budgets_are_visible() {
    let s = "hello 😀\u{0301}";
    let conflict = pipe(
        &["--profile", "remove-emoji@1", "--write", "-"],
        s.as_bytes(),
    );
    assert_eq!(conflict.status.code(), Some(1));
    assert!(conflict.stdout.is_empty());
    assert!(
        String::from_utf8(conflict.stderr)
            .unwrap()
            .contains("would split a grapheme cluster at source bytes 6..12")
    );
    let malformed = pipe(&["--profile", "to-nfc@1", "--write", "-"], b"hello\xFF");
    assert_eq!(malformed.status.code(), Some(1));
    assert!(malformed.stdout.is_empty());
    let expanding = pipe(
        &[
            "--profile",
            "to-nfc@1",
            "--write",
            "--output-bytes",
            "3",
            "-",
        ],
        "\u{0344}".as_bytes(),
    );
    assert_eq!(expanding.status.code(), Some(3));
    assert!(expanding.stdout.is_empty());
    let success = pipe(&["--profile", "to-lf@1", "--write", "-"], b"x\r\n\r");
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
    assert_eq!(tiny_report.status.code(), Some(3));
    assert!(tiny_report.stdout.is_empty());
    assert_eq!(
        tiny_report.stderr,
        b"text-inspect: incomplete (output byte budget exhausted)\n"
    );
    let tiny_refusal = pipe(
        &[
            "--profile",
            "to-lf@1",
            "--limit",
            "bytes=0",
            "--output-bytes",
            "1",
            "--write",
            "-",
        ],
        b"\r",
    );
    assert_eq!(tiny_refusal.status.code(), Some(3));
    assert!(tiny_refusal.stdout.is_empty());
    assert_eq!(tiny_refusal.stderr, tiny_report.stderr);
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
fn incomplete_text_marks_retained_refusals() {
    let args = ["--profile", "hidden-content@1", "--work", "7", "-"];
    let input = "\u{E0061}x".as_bytes();
    let expected = concat!(
        "profile: incomplete (work budget exhausted) | 5 bytes, 2 scalars, ",
        "3 UTF-16 units, 2 grapheme clusters | Unicode 18.0.0\n",
        "  bytes 0..4  tag payload (refusal)\n",
    );
    let output = pipe(&args, input);
    assert_eq!(output.status.code(), Some(3));
    assert!(output.stderr.is_empty());
    assert_eq!(output.stdout, expected.as_bytes());

    let detail = pipe(&[&["--detail"], args.as_slice()].concat(), input);
    assert_eq!(detail.status.code(), Some(3));
    assert!(detail.stderr.is_empty());
    assert_eq!(
        std::str::from_utf8(&detail.stdout)
            .unwrap()
            .strip_prefix(expected),
        Some(concat!(
            "  bytes 0..4  TAG LATIN SMALL LETTER A (U+E0061, Cf, Default_Ignorable_Code_Point, Tag_Payload)\n",
            "  Source \"-\"  \\u{E0061}x\n",
        ))
    );
}

#[test]
fn check_refusal_explains_the_source_with_no_retained_findings() {
    let args = ["--profile", "hidden-content@1", "--findings", "0", "-"];
    let draft = "\u{E0061}".as_bytes();
    let output = pipe(&args, draft);
    let reason = "hidden-content@1 check failed for tag payload outside a flag or legacy language tag at source bytes 0..4";
    assert_eq!(output.status.code(), Some(1));
    assert!(
        std::str::from_utf8(&output.stdout)
            .unwrap()
            .contains(reason)
    );

    let output = pipe(&[&["--json"], args.as_slice()].concat(), draft);
    assert_eq!(output.status.code(), Some(1));
    let report = Json::parse(&output.stdout);
    assert_eq!(report.field("reason").text(), reason);
    assert!(report.field("findings").list().is_empty());
}

#[test]
fn profile_refusal_describes_the_edited_line_or_explains_the_edit_conflict() {
    let line = pipe(
        &[
            "--profile",
            "lf@1",
            "--profile",
            "remove-emoji@1",
            "--profile",
            "nfc@1",
            "--detail",
            "--json",
            "--findings",
            "0",
            "-",
        ],
        "\r😀\n".as_bytes(),
    );
    assert_eq!(line.status.code(), Some(1));
    let report = Json::parse(&line.stdout);
    assert_eq!(report.field("output").text(), "\\u{000D}\\u{000A}");
    assert_eq!(
        report.field("reason").text(),
        "lf@1 check failed for CRLF at source bytes 0..6"
    );

    for (text, reason) in [
        (
            "😀\u{301}",
            "remove-emoji@1 would split a grapheme cluster at source bytes 0..6",
        ),
        (
            "🇫😀🇮",
            "remove-emoji@1 would create a new emoji match across the deletion at source bytes 0..4, 8..12",
        ),
    ] {
        let response = pipe(
            &[
                "--profile",
                "remove-emoji@1",
                "--json",
                "--findings",
                "0",
                "-",
            ],
            text.as_bytes(),
        );
        assert_eq!(response.status.code(), Some(1));
        assert_eq!(Json::parse(&response.stdout).field("reason").text(), reason);
    }
}

#[test]
fn the_cli_requires_one_current_operation() {
    let help = command().arg("--help").output().unwrap();
    let text = std::str::from_utf8(&help.stdout).unwrap();
    for legacy in [
        "--field",
        "--packs",
        "--hn",
        "--compare",
        "--codepoints",
        "strict-readable",
    ] {
        assert!(!text.contains(legacy), "{legacy}");
    }
    for args in [
        &["--profile", "strict-readable-unicode-v5", "-"][..],
        &["--profile", "latin-v1", "-"][..],
        &["--profile", "title", "-"][..],
        &["--profile", "clean-import", "-"][..],
        &["target", "hn", "invalid-surface", "-"][..],
        &["--profile", "to-lf@1", "--json", "--write", "-"][..],
        &["compare", "-", "-"][..],
    ] {
        assert_eq!(
            command().args(args).output().unwrap().status.code(),
            Some(2),
            "{args:?}"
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
        report.field("assurance").text(),
        "pinned-reference-implementation"
    );
    assert_eq!(report.field("x_weighted_length").num(), 29);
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
    assert_eq!(report.field("assurance").text(), "reference-approximation");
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
            "--profile",
            "to-lf@1",
            "--profile",
            "to-nfc@1",
            "--limit",
            "bytes=3",
            "--write",
        ],
        "e\u{301}\r\n".as_bytes(),
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, "é\n".as_bytes());

    let output = command()
        .args(["--dest", "x", "--limit", "bytes=3"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}
