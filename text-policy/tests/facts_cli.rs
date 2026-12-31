//! `text-inspect facts`: batch results, mergeable summaries and exit status.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;

// Each test binary uses part of the shared helpers.
#[allow(dead_code)]
mod support {
    pub mod inspector;
}

use std::path::{Path, PathBuf};

use support::inspector::{Json, command, pipe};

/// JSON Lines records with `\u` escapes, as a preparation script writes them.
const RECORDS: &[(&str, &str, &str)] = &[
    (
        "s01",
        "tha",
        r"\u0e20\u0e32\u0e29\u0e32\u200b\u0e44\u0e17\u0e22",
    ),
    ("s02", "tha", r"\u0e01\u200b\u0e02 \u0e01\u200b\u0e02"),
    ("s03", "lat", r"a\u200bb c\u200bd e\u200bf"),
    ("s04", "lat", r"word  \t"),
    ("s05", "lat", r"5 m\u00b2 and \ud835\udc00"),
    ("s06", "lat", r"pay p\u0430ypal"),
    (
        "s07",
        "fas",
        r"\u0645\u06cc\u200c\u062e\u0648\u0627\u0647\u0645",
    ),
    (
        "s08",
        "lat",
        r"a\u0301\u0301\u0301\u0301\u0301\u0301\u0301\u0301b",
    ),
    ("s09", "lat", r"\ufdd0 0\ufe00"),
    ("s10", "tha", r"\u0e01\u200b\u0e02"),
    ("s11", "lat", r"x\u200by"),
    ("s12", "fas", r"\u200c"),
];

fn dir() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("facts_cli");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_samples(name: &str, records: &[(&str, &str, &str)]) -> PathBuf {
    let mut lines = String::new();
    for (id, lang, text) in records {
        lines.push_str(&format!(
            "{{\"id\":\"{id}\",\"lang\":\"{lang}\",\"text\":\"{text}\"}}\n"
        ));
    }
    let path = dir().join(name);
    std::fs::write(&path, lines).unwrap();
    path
}

fn run(args: &[&str]) -> (i32, Vec<u8>, String) {
    let output = command().args(args).output().unwrap();
    (
        output.status.code().unwrap(),
        output.stdout,
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn summarize(samples: &Path) -> Vec<u8> {
    let (code, stdout, stderr) = run(&[
        "facts",
        "--samples",
        samples.to_str().unwrap(),
        "--by",
        "lang",
        "--spans",
        "2",
        "--witnesses",
        "3",
    ]);
    assert_eq!(code, 0, "{stderr}");
    stdout
}

/// The summary without its `inputs` line, which names the samples files it read.
fn without_inputs(summary: &[u8]) -> String {
    String::from_utf8(summary.to_vec())
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("\"inputs\":"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn partitioned_summaries_merge_to_the_single_run() {
    let all = summarize(&write_samples("all.jsonl", RECORDS));
    let odd: Vec<_> = RECORDS.iter().copied().step_by(2).collect();
    let even: Vec<_> = RECORDS.iter().copied().skip(1).step_by(2).collect();
    let part_a = dir().join("a.json");
    let part_b = dir().join("b.json");
    std::fs::write(&part_a, summarize(&write_samples("odd.jsonl", &odd))).unwrap();
    std::fs::write(&part_b, summarize(&write_samples("even.jsonl", &even))).unwrap();
    let (code, merged, stderr) = run(&[
        "facts",
        "--merge",
        part_a.to_str().unwrap(),
        part_b.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(without_inputs(&merged), without_inputs(&all));
    let (_, reversed, _) = run(&[
        "facts",
        "--merge",
        part_b.to_str().unwrap(),
        part_a.to_str().unwrap(),
    ]);
    assert_eq!(reversed, merged);

    let summary = Json::parse(&merged);
    assert_eq!(summary.field("inputs").list().len(), 2);
    let tha = summary
        .field("strata")
        .list()
        .iter()
        .find(|s| s.field("stratum").text() == "tha")
        .unwrap();
    assert_eq!(tha.field("completed").text(), "3");
    let zwsp = tha
        .field("features")
        .list()
        .iter()
        .find(|f| f.field("id").text() == "exempt/invisibles@1/word-break-zwsp")
        .unwrap();
    assert_eq!(zwsp.field("occurrences").text(), "4");
    assert_eq!(zwsp.field("samples").text(), "3");
    assert_eq!(zwsp.field("max").text(), "2");
    assert_eq!(zwsp.field("max_sample").text(), "s02");
    assert_eq!(zwsp.field("witnesses").list().len(), 3);

    // The same samples cannot be counted twice.
    let (code, _, stderr) = run(&[
        "facts",
        "--merge",
        part_a.to_str().unwrap(),
        part_a.to_str().unwrap(),
    ]);
    assert_eq!(code, 2);
    assert!(stderr.contains("already counted"), "{stderr}");
}

#[test]
fn results_give_one_line_per_sample_and_name_the_input() {
    let samples = write_samples("results.jsonl", RECORDS);
    let results = dir().join("results.out.jsonl");
    // --results writes a new file, so a rerun starts without the last run's.
    let _ = std::fs::remove_file(&results);
    let (code, summary, stderr) = run(&[
        "facts",
        "--samples",
        samples.to_str().unwrap(),
        "--results",
        results.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{stderr}");
    let lines = std::fs::read_to_string(&results).unwrap();
    let lines: Vec<Json> = lines.lines().map(|l| Json::parse(l.as_bytes())).collect();
    assert_eq!(lines.len(), RECORDS.len());
    assert_eq!(lines[2].field("id").text(), "s03");
    assert_eq!(lines[2].field("stratum").text(), "all");
    assert_eq!(lines[2].field("counts").field("rule/invisibles@1").num(), 3);
    let summary = Json::parse(&summary);
    let input = &summary.field("inputs").list()[0];
    assert_eq!(input.field("records").text(), "12");
    assert_eq!(input.field("sha256").text().len(), 64);
}

#[test]
fn record_and_cap_problems_have_distinct_exit_status() {
    let duplicate = write_samples("dup.jsonl", &[RECORDS[0], RECORDS[0]]);
    let (code, _, stderr) = run(&["facts", "--samples", duplicate.to_str().unwrap()]);
    assert_eq!(code, 2);
    assert!(
        stderr.contains("line 2") && stderr.contains("duplicate"),
        "{stderr}"
    );

    let missing = dir().join("missing-text.jsonl");
    std::fs::write(&missing, "{\"id\":\"x\"}\n").unwrap();
    let (code, _, stderr) = run(&["facts", "--samples", missing.to_str().unwrap()]);
    assert_eq!(code, 2);
    assert!(stderr.contains("line 1"), "{stderr}");

    // A sample over the input cap is not inspected, and one that needs more storage than its
    // cap stops. Either way the summary is still written, with exit status 3.
    let samples = write_samples("caps.jsonl", RECORDS);
    let samples = samples.to_str().unwrap();
    let (code, stdout, _) = run(&["facts", "--samples", samples, "--input-bytes", "20"]);
    assert_eq!(code, 3);
    let summary = Json::parse(&stdout);
    let all = &summary.field("strata").list()[0];
    assert_eq!(all.field("completed").text(), "11");
    assert_eq!(all.field("incomplete").field("input_too_large").text(), "1");
    let (code, stdout, _) = run(&["facts", "--samples", samples, "--storage-bytes", "0"]);
    assert_eq!(code, 3);
    let summary = Json::parse(&stdout);
    let all = &summary.field("strata").list()[0];
    assert_eq!(all.field("completed").text(), "0");
    assert_eq!(
        all.field("incomplete").field("storage_capacity").text(),
        "12"
    );

    let output = pipe(&["facts", "--input-bytes", "2", "-"], b"abc");
    assert_eq!(output.status.code(), Some(3));
    let result = Json::parse(&output.stdout);
    assert_eq!(result.field("outcome").text(), "not-evaluated");
    assert_eq!(result.field("limit").num(), 2);
    let output = pipe(&["facts", "--storage-bytes", "0", "-"], b"abc");
    assert_eq!(output.status.code(), Some(3));
    let result = Json::parse(&output.stdout);
    assert_eq!(result.field("outcome").text(), "stopped");
    assert_eq!(result.field("error").text(), "storage_capacity");
    assert_eq!(result.field("limit").num(), 0);

    // Matches are facts, not refusals: a text full of them exits 0.
    let output = pipe(&["facts", "-"], "a\u{200B}b\u{202E}c\u{0007}".as_bytes());
    assert_eq!(output.status.code(), Some(0));
    let result = Json::parse(&output.stdout);
    assert_eq!(result.field("outcome").text(), "complete");
    assert_eq!(
        result
            .field("counts")
            .field("rule/direction-overrides@1")
            .num(),
        1
    );
    let output = pipe(&["facts", "-"], b"a\xFFb");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        Json::parse(&output.stdout).field("outcome").text(),
        "invalid-encoding"
    );
}

#[test]
fn aggregate_bounds_refuse_past_their_limit() {
    // RECORDS[0..3] are three IDs of three bytes each in two strata.
    let samples = write_samples("bounds.jsonl", &RECORDS[..3]);
    let samples = samples.to_str().unwrap();
    for (flag, at, past) in [
        ("--max-ids", "3", "2"),
        ("--max-id-bytes", "9", "8"),
        ("--max-strata", "2", "1"),
    ] {
        let by = ["--by", "lang"];
        let (code, _, stderr) =
            run(&[&["facts", "--samples", samples, flag, at][..], &by].concat());
        assert_eq!(code, 0, "{flag} {at}: {stderr}");
        let (code, stdout, stderr) =
            run(&[&["facts", "--samples", samples, flag, past][..], &by].concat());
        assert_eq!(code, 2, "{flag} {past}");
        assert!(stdout.is_empty(), "{flag} {past}");
        assert!(stderr.contains(&format!("{flag} {past}")), "{stderr}");
        assert!(stderr.contains("line 3"), "{stderr}");
    }

    // Merging counts strata too.
    let tha = dir().join("bounds-tha.json");
    let lat = dir().join("bounds-lat.json");
    std::fs::write(&tha, summarize(&write_samples("tha.jsonl", &RECORDS[..2]))).unwrap();
    std::fs::write(&lat, summarize(&write_samples("lat.jsonl", &RECORDS[2..4]))).unwrap();
    let merge = [
        "facts",
        "--merge",
        tha.to_str().unwrap(),
        lat.to_str().unwrap(),
    ];
    let (code, _, stderr) = run(&[&merge[..], &["--max-strata", "2"]].concat());
    assert_eq!(code, 0, "{stderr}");
    let (code, stdout, stderr) = run(&[&merge[..], &["--max-strata", "1"]].concat());
    assert_eq!(code, 2);
    assert!(stdout.is_empty());
    assert!(stderr.contains("--max-strata 1"), "{stderr}");
}

#[test]
fn manifest_names_the_vocabulary_its_digest_covers() {
    let (code, stdout, _) = run(&["facts", "--manifest"]);
    assert_eq!(code, 0);
    let manifest = Json::parse(&stdout);
    assert_eq!(manifest.field("format").text(), "inspection-experimental-3");
    let rules: Vec<&str> = manifest
        .field("features")
        .list()
        .iter()
        .map(|f| f.field("id").text())
        .filter(|id| id.starts_with("rule/"))
        .collect();
    assert_eq!(rules.len(), 37);
    let result = pipe(&["facts", "-"], b"x");
    let digest = Json::parse(&result.stdout)
        .field("feature_digest")
        .text()
        .to_owned();
    let mut hashed = b"text-policy-inspection-features-experimental-2\0".to_vec();
    hashed.extend_from_slice(stdout.strip_suffix(b"\n").unwrap());
    assert_eq!(digest, sha256::sha256_hex(&hashed));
}
