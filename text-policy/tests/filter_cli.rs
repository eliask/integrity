//! `text-inspect filter`: exit status, the summary on standard error, files and standard input,
//! option errors, and output that keeps pace with its input. The filter's own rules (what it
//! replaces, reading in any pieces, agreement with `target`) are tested beside it, in
//! `src/bin/inspector/filter.rs`. Every control in an input is written as an escape.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_precision_loss
)]

mod support {
    #[allow(dead_code)]
    pub mod callgrind;
    #[allow(dead_code)]
    pub mod inspector;
}

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use support::inspector::command;

/// Run text-inspect with `args` and `input` on standard input, written from a thread of its
/// own, since a filter writes output while it reads and would stop on a full pipe.
fn pipe(args: &[&str], input: &[u8]) -> Output {
    let mut child = command()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    // A usage error exits before reading standard input, which closes the pipe.
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    output
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

/// A directory under `target/` for one test, removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("target")
            .join(format!("filter-cli-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_str().unwrap().to_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn clean_text_passes_unchanged_and_exits_0() {
    let mut clean = Vec::new();
    for i in 0..40_000 {
        clean.extend_from_slice(format!("line {i}\tcaf\u{e9} \u{4e2d}\r\n").as_bytes());
    }
    for direction in ["terminal-output", "terminal-paste"] {
        let output = pipe(&["filter", direction], &clean);
        assert_eq!(output.status.code(), Some(0), "{direction}");
        assert!(output.stdout == clean, "{direction}");
        assert_eq!(text(&output.stderr), "", "{direction}");
    }
}

#[test]
fn a_replacement_exits_1_with_a_summary_by_kind() {
    let input = b"ok\x1b[?1049h\x1b[6n\x1b[?1000h\rdone\n";
    let output = pipe(&["filter", "terminal-output"], input);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output.stdout),
        "ok\\u{001B}[?1049h\\u{001B}[6n\\u{001B}[?1000h\\u{000D}done\n"
    );
    assert_eq!(
        text(&output.stderr),
        "text-inspect: filter replaced query 1, mode 2, lone-cr 1\n"
    );
    let quiet = pipe(&["filter", "terminal-output", "--quiet"], input);
    assert_eq!(quiet.status.code(), Some(1));
    assert_eq!(quiet.stdout, output.stdout);
    assert_eq!(text(&quiet.stderr), "");

    let paste = pipe(
        &["filter", "terminal-paste"],
        b"ls\x03\nrm -rf ~\x1b[201~\n",
    );
    assert_eq!(paste.status.code(), Some(1));
    assert_eq!(text(&paste.stdout), "ls\\u{0003}\nrm -rf ~\\u{001B}[201~\n");
    assert_eq!(
        text(&paste.stderr),
        "text-inspect: filter replaced paste-end-marker 1, interrupt 1\n"
    );
    let one_line = pipe(&["filter", "terminal-paste", "--one-line", "-q"], b"a\nb\n");
    assert_eq!(one_line.status.code(), Some(1));
    assert_eq!(text(&one_line.stdout), "a\\u{000A}b\\u{000A}");
}

#[test]
fn allowed_classes_pass_and_count_as_unchanged() {
    let coloured = b"\x1b[01;31m\x1b[Kmatch\x1b[m\x1b[K rest\n";
    let output = pipe(
        &["filter", "terminal-output", "--allow", "colour"],
        coloured,
    );
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, coloured);
    // Cut short, colour is reset, and the run says so.
    let cut = pipe(
        &["filter", "terminal-output", "--allow=colour"],
        b"\x1b[31mred",
    );
    assert_eq!(cut.status.code(), Some(1));
    assert_eq!(cut.stdout, b"\x1b[31mred\x1b[m");
    assert_eq!(
        text(&cut.stderr),
        "text-inspect: filter reset a style left on at the end\n"
    );
    let bar = b"10%\r50%\r\x1b[K100%\n";
    let progress = pipe(
        &["filter", "terminal-output", "--allow", "progress,colour"],
        bar,
    );
    assert_eq!(progress.status.code(), Some(0));
    assert_eq!(progress.stdout, bar);
}

#[test]
fn each_file_is_filtered_on_its_own_and_a_missing_one_exits_2() {
    let scratch = Scratch::new("files");
    // An unfinished sequence at the end of one file does not swallow the start of the next.
    let first = scratch.file("first.log", b"a\x1b[3");
    let second = scratch.file("second.log", b"1mb\n");
    let missing = scratch.0.join("missing.log");
    let missing = missing.to_str().unwrap();
    let output = command()
        .args(["filter", "terminal-output", &first, missing, &second])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "a\\u{001B}[31mb\n");
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with("text-inspect: cannot read \"") && stderr.contains("missing.log\" ("),
        "{stderr}"
    );
    assert!(
        stderr.ends_with("text-inspect: filter replaced escape-unfinished 1\n"),
        "{stderr}"
    );
}

#[test]
fn usage_errors_exit_2_before_reading() {
    for (args, message) in [
        (
            &["filter"][..],
            "text-inspect: filter needs terminal-output or terminal-paste: text-inspect filter \
             terminal-output [FILE...]",
        ),
        (
            &["filter", "terminal"][..],
            "text-inspect: filter needs terminal-output or terminal-paste first, not \"terminal\"",
        ),
        (
            &["filter", "terminal-output", "--allow", "title"][..],
            "text-inspect: --allow takes colour, links or progress, not \"title\"",
        ),
        (
            &["filter", "terminal-paste", "--allow", "colour"][..],
            "text-inspect: --allow applies to terminal-output",
        ),
        (
            &["filter", "terminal-output", "--one-line"][..],
            "text-inspect: --one-line applies to terminal-paste",
        ),
        (
            &["--quiet", "filter", "terminal-output"][..],
            "text-inspect: filter takes its options after it: text-inspect help filter",
        ),
    ] {
        let output = pipe(args, b"x\x1b[2J");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&output.stdout), "", "{args:?}");
        assert!(
            text(&output.stderr).starts_with(message),
            "{args:?}: {}",
            text(&output.stderr)
        );
    }
}

#[test]
fn the_help_page_is_one_page_and_the_reference_names_filter() {
    let page = command().args(["help", "filter"]).output().unwrap();
    assert_eq!(page.status.code(), Some(0));
    for args in [
        &["filter", "--help"][..],
        &["filter", "terminal-paste", "-h"],
        &["filter", "terminal-output", "--allow", "colour", "--help"],
    ] {
        let again = command().args(args).output().unwrap();
        assert_eq!(again.stdout, page.stdout, "{args:?}");
    }
    let reference = command().arg("--help").output().unwrap();
    let reference = text(&reference.stdout);
    assert!(reference.contains("text-inspect filter terminal-output [FILE...]"));
    assert!(reference.contains("\n  replaced "));
}

/// The output so far of a child reading its standard output on a thread, waiting until it
/// holds `expected` or the timeout passes.
fn wait_for(rx: &mpsc::Receiver<Vec<u8>>, got: &mut Vec<u8>, expected: &[u8]) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while got.as_slice() != expected {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(chunk) => got.extend_from_slice(&chunk),
            Err(error) => panic!(
                "waited for {:?}, got {:?} ({error})",
                String::from_utf8_lossy(expected),
                String::from_utf8_lossy(got)
            ),
        }
    }
}

#[test]
fn output_keeps_pace_with_its_input() {
    let mut child = command()
        .args(["filter", "terminal-output"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        while let Ok(n) = stdout.read(&mut buffer) {
            if n == 0 || tx.send(buffer[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut got = Vec::new();
    // A line arrives while the input stays open.
    stdin.write_all(b"first line\n").unwrap();
    stdin.flush().unwrap();
    wait_for(&rx, &mut got, b"first line\n");
    // An unfinished sequence is held back, and the text before it is not.
    stdin.write_all(b"a\x1b[3").unwrap();
    stdin.flush().unwrap();
    wait_for(&rx, &mut got, b"first line\na");
    stdin.write_all(b"1mb\n").unwrap();
    stdin.flush().unwrap();
    wait_for(&rx, &mut got, b"first line\na\\u{001B}[31mb\n");
    drop(stdin);
    let status = child.wait().unwrap();
    reader.join().unwrap();
    assert_eq!(status.code(), Some(1));
}

/// When the reader of standard output leaves, as `head -c1` does, the filter stops quietly with
/// exit status 2, since the rest of the output was not delivered.
#[cfg(unix)]
#[test]
fn a_reader_that_leaves_stops_the_filter_quietly() {
    let mut child = command()
        .args(["filter", "terminal-output"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    stdin.write_all(b"first\n").unwrap();
    stdin.flush().unwrap();
    let mut byte = [0u8; 1];
    stdout.read_exact(&mut byte).unwrap();
    drop(stdout);
    // Writing until the filter has gone: each write it makes after this one fails.
    let line = vec![b'x'; 65_536];
    let deadline = Instant::now() + Duration::from_secs(60);
    while stdin.write_all(&line).is_ok() && Instant::now() < deadline {}
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stderr), "");
}

/// The Callgrind instructions `filter terminal-output` spends per byte of `input`, less those of
/// an empty run, or `None` without valgrind.
fn instructions_per_byte(input: &[u8]) -> Option<f64> {
    let bin = Path::new(env!("CARGO_BIN_EXE_text-inspect"));
    let run = |bytes: &[u8]| {
        support::callgrind::measure_ir(
            bin,
            &["filter", "terminal-output"],
            &[],
            None,
            Some(bytes),
            Duration::from_secs(300),
            &[0, 1],
        )
        .unwrap()
    };
    let empty = run(b"")?;
    let full = run(input)?;
    Some(full.saturating_sub(empty) as f64 / input.len() as f64)
}

/// Instructions per byte of clean log text: the scanner's two, and its call for each read.
/// Measured 2.35 in the test build; the budget adds 10%.
const CLEAN_BUDGET: f64 = 2.6;
/// Instructions per byte of dense hostile text. Measured 119 in the test build; the budget adds
/// 10%.
const HOSTILE_BUDGET: f64 = 131.0;

/// Absolute budgets, from what the work needs. Clean text costs the SIMD span scanner, about
/// two instructions a byte, and is written without a copy. Dense hostile text, one replacement
/// every four or five bytes, costs a fixed amount for each: reading the sequence, counting it and
/// writing about eight bytes of rendering for each byte it replaces.
#[test]
fn clean_text_costs_the_scanner_and_each_replacement_a_bounded_amount() {
    let mut clean = Vec::new();
    while clean.len() < 1 << 20 {
        clean.extend_from_slice(b"2026-12-27T08:00:00Z INFO worker GET /api/v1/items 200 OK\n");
    }
    let pieces: [&[u8]; 8] = [
        b"\x1b[31m",
        b"\x1b[?1049h",
        b"\x1b]0;t\x07",
        b"\x0e",
        b"\r",
        "\u{9b}".as_bytes(),
        b"\xff",
        b"ab",
    ];
    let mut hostile = Vec::new();
    while hostile.len() < 1 << 18 {
        hostile.extend_from_slice(pieces[hostile.len() % pieces.len()]);
    }
    let (Some(clean_cost), Some(hostile_cost)) = (
        instructions_per_byte(&clean),
        instructions_per_byte(&hostile),
    ) else {
        eprintln!("skipped: valgrind not available");
        return;
    };
    eprintln!("filter: clean {clean_cost:.2} Ir/byte, hostile {hostile_cost:.1} Ir/byte");
    assert!(
        clean_cost <= CLEAN_BUDGET,
        "clean text: {clean_cost:.2} Ir/byte"
    );
    assert!(
        hostile_cost <= HOSTILE_BUDGET,
        "hostile text: {hostile_cost:.1} Ir/byte"
    );
}
