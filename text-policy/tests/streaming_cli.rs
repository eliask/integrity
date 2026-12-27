//! End-to-end CLI tests for streaming `measure`, `inspect`, and policy checks, atomic staged
//! writing, `--jobs N` determinism, and opt-in 1 GiB peak-RSS (`ru_maxrss`) checks.
//!
//! Temporary files are created under `target/` and removed on drop. All non-ASCII characters use
//! `\u{XXXX}` escapes.
#![allow(clippy::panic, clippy::unwrap_used, clippy::indexing_slicing)]

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

const BIN: &str = env!("CARGO_BIN_EXE_text-inspect");
const ONE_GIB: u64 = 1024 * 1024 * 1024;
const MAX_ONE_GIB_RSS_KIB: u64 = 32 * 1024;
static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("target")
            .join(format!("streaming-cli-{label}-{pid}-{id}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self { path: root }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_repeated(path: &Path, pattern: &[u8], total_bytes: u64) -> u64 {
    let mut file = File::create(path).unwrap();
    let chunk_reps = (64 * 1024 / pattern.len().max(1)).max(1);
    let mut buf = Vec::with_capacity(chunk_reps * pattern.len());
    for _ in 0..chunk_reps {
        buf.extend_from_slice(pattern);
    }
    let mut written = 0u64;
    while written < total_bytes {
        let rem = total_bytes - written;
        let take = usize::try_from(rem.min(buf.len() as u64)).unwrap();
        file.write_all(&buf[..take]).unwrap();
        written += take as u64;
    }
    file.flush().unwrap();
    written
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().unwrap()
}

fn pipe_cli(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(BIN)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn has_temp_files(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().any(|entry| {
        let name = entry.unwrap().file_name();
        name.to_string_lossy().contains(".text-inspect-")
    })
}

#[test]
fn large_file_measure_streaming() {
    let dir = TempDir::new("measure");

    // 9 MiB UTF-8 file (above the old 8 MiB whole-input cap).
    let line = b"hello streaming world line\n"; // 27 B
    let utf8_path = dir.path().join("big.txt");
    let total = write_repeated(&utf8_path, line, 9 * 1024 * 1024);

    let out = run_cli(&["measure", utf8_path.to_str().unwrap()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains(&format!("{total} bytes")), "{stdout}");

    let json = run_cli(&["measure", "--format=json", utf8_path.to_str().unwrap()]);
    assert_eq!(json.status.code(), Some(0));
    let j = String::from_utf8_lossy(&json.stdout);
    assert!(j.contains("\"outcome\":\"pass\""), "{j}");
    assert!(j.contains(&format!("\"bytes\":{total}")), "{j}");
    assert!(j.contains(&format!("\"scalars\":{total}")), "{j}");

    // 9 MiB UTF-16LE file.
    let utf16_unit: Vec<u8> = "abcdefghij\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect(); // 22 bytes = 11 UTF-8 bytes
    let u16_path = dir.path().join("big-u16.txt");
    let u16_reps = 440_000u64;
    let u16_total = write_repeated(&u16_path, &utf16_unit, u16_reps * utf16_unit.len() as u64);
    assert!(u16_total > 9 * 1024 * 1024);
    let expected_utf8 = u16_reps * 11;

    let u16_json = run_cli(&[
        "measure",
        "--encoding",
        "utf16le",
        "--format=json",
        u16_path.to_str().unwrap(),
    ]);
    assert_eq!(u16_json.status.code(), Some(0));
    let uj = String::from_utf8_lossy(&u16_json.stdout);
    assert!(uj.contains("\"outcome\":\"pass\""), "{uj}");
    assert!(uj.contains(&format!("\"bytes\":{expected_utf8}")), "{uj}");

    // Invalid UTF-8 past 64 KiB reports exact line/col and bounded excerpt with --detail.
    let bad_path = dir.path().join("bad.txt");
    {
        let mut f = File::create(&bad_path).unwrap();
        for _ in 0..4_000 {
            f.write_all(b"01234567890123456789\n").unwrap(); // 21 B * 4000 = 84,000 B
        }
        f.write_all(b"abc\xffxyz\n").unwrap();
    }
    let bad = run_cli(&["measure", "--detail", bad_path.to_str().unwrap()]);
    assert_eq!(bad.status.code(), Some(1));
    let bstdout = String::from_utf8_lossy(&bad.stdout);
    assert!(bstdout.contains(":4001:4: warning[encoding]:"), "{bstdout}");
    assert!(bstdout.contains("abc[[\\xFF]]xyz"), "{bstdout}");

    // --full-source on > 64 KiB notes omission clearly.
    let fs_out = run_cli(&["measure", "--full-source", utf8_path.to_str().unwrap()]);
    assert_eq!(fs_out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&fs_out.stdout).contains("full source omitted"),
        "{}",
        String::from_utf8_lossy(&fs_out.stdout)
    );

    // Explicit --input-bytes stops reading past cap with exit 3.
    let capped = run_cli(&[
        "measure",
        "--input-bytes",
        "1048576",
        "--format=json",
        utf8_path.to_str().unwrap(),
    ]);
    assert_eq!(capped.status.code(), Some(3));
    let cj = String::from_utf8_lossy(&capped.stdout);
    assert!(cj.contains("\"outcome\":\"not-evaluated\""), "{cj}");
}

#[test]
fn large_file_inspect_streaming() {
    let dir = TempDir::new("inspect");

    // 9 MiB clean ASCII file.
    let clean_path = dir.path().join("clean.txt");
    write_repeated(&clean_path, b"ordinary clean ascii line\n", 9 * 1024 * 1024);
    let clean_out = run_cli(&["inspect", clean_path.to_str().unwrap()]);
    assert_eq!(clean_out.status.code(), Some(0));
    let cs = String::from_utf8_lossy(&clean_out.stdout);
    assert!(cs.contains("no inspection warnings"), "{cs}");

    // > 64 KiB file with a direction override near EOF.
    let warn_path = dir.path().join("warn.txt");
    {
        let mut f = File::create(&warn_path).unwrap();
        for _ in 0..4_000 {
            f.write_all(b"clean text line here\n").unwrap(); // 84,000 B
        }
        f.write_all("pre \u{202E}txt.exe\n".as_bytes()).unwrap();
    }
    let warn_out = run_cli(&["inspect", "--detail", warn_path.to_str().unwrap()]);
    assert_eq!(warn_out.status.code(), Some(1));
    let ws = String::from_utf8_lossy(&warn_out.stdout);
    assert!(ws.contains("direction-override"), "{ws}");
    assert!(ws.contains("[[\\u{202E}]]"), "{ws}");
    assert!(ws.contains("displays as"), "{ws}");

    // --final-newline=one catches missing final LF on > 64 KiB file.
    let nonl_path = dir.path().join("nonl.txt");
    let mut f = File::create(&nonl_path).unwrap();
    f.write_all(&vec![b'a'; 70_000]).unwrap();
    drop(f);
    let fnl = run_cli(&[
        "inspect",
        "--final-newline=one",
        nonl_path.to_str().unwrap(),
    ]);
    assert_eq!(fnl.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&fnl.stdout).contains("final-newline"),
        "{}",
        String::from_utf8_lossy(&fnl.stdout)
    );

    // JSON, SARIF, and GitHub formats all work on > 64 KiB inputs.
    for fmt in ["json", "jsonl", "github", "sarif"] {
        let out = run_cli(&["inspect", "--format", fmt, warn_path.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(1), "fmt={fmt}");
        assert!(!out.stdout.is_empty(), "fmt={fmt}");
    }

    // Explicit --input-bytes stops with exit 3.
    let capped = run_cli(&[
        "inspect",
        "--input-bytes",
        "1048576",
        "--format=json",
        clean_path.to_str().unwrap(),
    ]);
    assert_eq!(capped.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&capped.stdout).contains("\"outcome\":\"not-evaluated\""),
        "{}",
        String::from_utf8_lossy(&capped.stdout)
    );
}

#[test]
fn large_file_policy_streaming() {
    let dir = TempDir::new("policy");

    // 9 MiB clean file passes source@1, prose@1, and --reject invisibles@1.
    let clean_path = dir.path().join("clean.txt");
    write_repeated(&clean_path, b"clean policy line\n", 9 * 1024 * 1024);
    for args in [
        &["--policy", "source@1"][..],
        &["--policy", "prose@1"][..],
        &["--reject", "invisibles@1"][..],
    ] {
        let out = run_cli(&[args, &[clean_path.to_str().unwrap()]].concat());
        assert_eq!(
            out.status.code(),
            Some(0),
            "args={args:?} stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // > 64 KiB file with bidi override at end: prose@1 refuses with excerpt in all 5 formats.
    let bad_path = dir.path().join("bad.txt");
    {
        let mut f = File::create(&bad_path).unwrap();
        for _ in 0..4_000 {
            f.write_all(b"clean text line here\n").unwrap();
        }
        f.write_all("boom\u{202E}end\n".as_bytes()).unwrap();
    }
    for fmt in ["text", "json", "jsonl", "github", "sarif"] {
        let out = run_cli(&[
            "--policy",
            "prose@1",
            "--detail",
            "--format",
            fmt,
            bad_path.to_str().unwrap(),
        ]);
        assert_eq!(out.status.code(), Some(1), "fmt={fmt}");
        let s = String::from_utf8_lossy(&out.stdout);
        if fmt == "text" {
            assert!(s.contains("boom[[\\u{202E}]]end"), "{s}");
            assert!(s.contains("omitted for streamed input"), "{s}");
        }
    }

    // > 64 KiB file with ZWSP at end: --reject invisibles@1 refuses.
    let inv_path = dir.path().join("inv.txt");
    {
        let mut f = File::create(&inv_path).unwrap();
        for _ in 0..4_000 {
            f.write_all(b"clean text line here\n").unwrap();
        }
        f.write_all("boom\u{200B}end\n".as_bytes()).unwrap();
    }
    let inv_out = run_cli(&[
        "--reject",
        "invisibles@1",
        "--detail",
        inv_path.to_str().unwrap(),
    ]);
    assert_eq!(inv_out.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&inv_out.stdout).contains("boom[[\\u{200B}]]end"),
        "{}",
        String::from_utf8_lossy(&inv_out.stdout)
    );

    // --full-source on > 64 KiB notes omission clearly.
    let fs_out = run_cli(&[
        "--policy",
        "prose@1",
        "--full-source",
        clean_path.to_str().unwrap(),
    ]);
    assert_eq!(fs_out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&fs_out.stdout).contains("full source omitted"),
        "{}",
        String::from_utf8_lossy(&fs_out.stdout)
    );

    // --changed-lines filters violations outside added lines on > 64 KiB file.
    // Use source@1 (no repairs, no limits) so a candidate refusal is decided, not undecided.
    let diff_path = dir.path().join("diff.patch");
    fs::write(
        &diff_path,
        format!(
            "diff --git a/{p} b/{p}\n--- a/{p}\n+++ b/{p}\n@@ -0,0 +1,1 @@\n+clean text line here\n",
            p = bad_path.display()
        ),
    )
    .unwrap();
    let cl = run_cli(&[
        "--policy",
        "source@1",
        "--changed-lines",
        diff_path.to_str().unwrap(),
    ]);
    assert_eq!(
        cl.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&cl.stdout),
        String::from_utf8_lossy(&cl.stderr)
    );

    // Streamed stdin > 64 KiB works for pass and refuse.
    let big_stdin = "clean stdin line\n".repeat(5_000);
    let pass_in = pipe_cli(&["--policy", "prose@1"], big_stdin.as_bytes());
    assert_eq!(pass_in.status.code(), Some(0));

    let mut bad_stdin = big_stdin;
    bad_stdin.push_str("oops\u{202E}end\n");
    let ref_in = pipe_cli(&["--policy", "prose@1", "--detail"], bad_stdin.as_bytes());
    assert_eq!(ref_in.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&ref_in.stdout).contains("excerpts unavailable"),
        "{}",
        String::from_utf8_lossy(&ref_in.stdout)
    );

    // Single-line > 64 KiB label@1 check passes.
    let single_path = dir.path().join("label.txt");
    write_repeated(&single_path, b"a", 100_000);
    let lbl = run_cli(&["--policy", "label@1", single_path.to_str().unwrap()]);
    assert_eq!(lbl.status.code(), Some(0));
}

#[test]
fn falsifier7_staged_writing_publishes_nothing_on_refusal_or_stop() {
    let dir = TempDir::new("writing");

    let clean_path = dir.path().join("clean.txt");
    let clean_len = write_repeated(&clean_path, b"clean line of text\n", 90_000);

    // -o on pass writes exact bytes and leaves no temp files.
    let out_file = dir.path().join("out.txt");
    let pass = run_cli(&[
        "--policy",
        "prose@1",
        "-o",
        out_file.to_str().unwrap(),
        clean_path.to_str().unwrap(),
    ]);
    assert_eq!(pass.status.code(), Some(0));
    assert_eq!(fs::metadata(&out_file).unwrap().len(), clean_len);
    assert!(!has_temp_files(dir.path()));

    // --line-endings crlf across 64 KiB boundary writes CRLF exact output.
    let crlf_out = dir.path().join("out-crlf.txt");
    let lf_path = dir.path().join("lf.txt");
    let lf_reps = 4_000u64;
    let lf_len = write_repeated(&lf_path, b"01234567890123456789\n", lf_reps * 21);
    let crlf_pass = run_cli(&[
        "--policy",
        "prose@1",
        "--line-endings",
        "crlf",
        "-o",
        crlf_out.to_str().unwrap(),
        lf_path.to_str().unwrap(),
    ]);
    assert_eq!(crlf_pass.status.code(), Some(0));
    assert_eq!(fs::metadata(&crlf_out).unwrap().len(), lf_len + lf_reps);

    // UTF-16LE pass with --write writes exact UTF-16LE bytes.
    let u16_unit: Vec<u8> = "hello\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let u16_path = dir.path().join("u16.txt");
    let u16_len = write_repeated(&u16_path, &u16_unit, 80_000);
    let u16_write = run_cli(&[
        "--policy",
        "prose@1",
        "--encoding",
        "utf16le",
        "--write",
        "--quiet",
        u16_path.to_str().unwrap(),
    ]);
    assert_eq!(u16_write.status.code(), Some(0));
    assert_eq!(u16_write.stdout.len() as u64, u16_len);

    // Refusal file > 64 KiB with bidi override at end.
    let bad_path = dir.path().join("bad.txt");
    {
        let mut f = File::create(&bad_path).unwrap();
        for _ in 0..4_500 {
            f.write_all(b"clean line of text\n").unwrap();
        }
        f.write_all("boom\u{202E}end\n".as_bytes()).unwrap();
    }
    let bad_out = dir.path().join("never.txt");

    // -o on refusal publishes nothing and leaves no temp files.
    let ref_o = run_cli(&[
        "--policy",
        "prose@1",
        "-o",
        bad_out.to_str().unwrap(),
        bad_path.to_str().unwrap(),
    ]);
    assert_eq!(ref_o.status.code(), Some(1));
    assert!(!bad_out.exists());
    assert!(!has_temp_files(dir.path()));

    // --write on refusal emits 0 bytes to stdout.
    let ref_w = run_cli(&["--policy", "prose@1", "--write", bad_path.to_str().unwrap()]);
    assert_eq!(ref_w.status.code(), Some(1));
    assert!(ref_w.stdout.is_empty());

    // --require-unchanged on > 64 KiB repaired file publishes nothing.
    let crlf_path = dir.path().join("crlf.txt");
    let crlf_reps = 5_000u64;
    let crlf_len = write_repeated(&crlf_path, b"line of text here\r\n", crlf_reps * 19);
    let req_out = dir.path().join("req-never.txt");
    let req = run_cli(&[
        "--policy",
        "prose@1",
        "--require-unchanged",
        "-o",
        req_out.to_str().unwrap(),
        crlf_path.to_str().unwrap(),
    ]);
    assert_eq!(req.status.code(), Some(1));
    assert!(!req_out.exists());
    assert!(!has_temp_files(dir.path()));

    // --input-bytes and --output-bytes stops publish nothing.
    let cap_out = dir.path().join("cap-never.txt");
    let cap_in = run_cli(&[
        "--policy",
        "prose@1",
        "--input-bytes",
        "70000",
        "-o",
        cap_out.to_str().unwrap(),
        clean_path.to_str().unwrap(),
    ]);
    assert_eq!(cap_in.status.code(), Some(3));
    assert!(!cap_out.exists());
    assert!(!has_temp_files(dir.path()));

    let cap_o = run_cli(&[
        "--policy",
        "prose@1",
        "--output-bytes",
        "70000",
        "-o",
        cap_out.to_str().unwrap(),
        clean_path.to_str().unwrap(),
    ]);
    assert_eq!(cap_o.status.code(), Some(3));
    assert!(!cap_out.exists());
    assert!(!has_temp_files(dir.path()));

    let cap_w = run_cli(&[
        "--policy",
        "prose@1",
        "--output-bytes",
        "70000",
        "--write",
        clean_path.to_str().unwrap(),
    ]);
    assert_eq!(cap_w.status.code(), Some(3));
    assert!(cap_w.stdout.is_empty());

    // Off Unix the build cannot see a file's other names, so --in-place refuses before checking
    // and leaves the file as it was.
    #[cfg(not(unix))]
    {
        let before = fs::read(&crlf_path).unwrap();
        let refused = run_cli(&[
            "--policy",
            "prose@1",
            "--in-place",
            crlf_path.to_str().unwrap(),
        ]);
        assert_eq!(refused.status.code(), Some(2), "{refused:?}");
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("cannot see a file's other names")
        );
        assert_eq!(fs::read(&crlf_path).unwrap(), before);
        assert_eq!(before.len() as u64, crlf_len);
        assert!(!has_temp_files(dir.path()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        // --in-place on refusal leaves file untouched.
        let bad_before = fs::read(&bad_path).unwrap();
        let ref_ip = run_cli(&[
            "--policy",
            "prose@1",
            "--in-place",
            bad_path.to_str().unwrap(),
        ]);
        assert_eq!(ref_ip.status.code(), Some(1));
        assert_eq!(fs::read(&bad_path).unwrap(), bad_before);
        assert!(!has_temp_files(dir.path()));

        // --in-place unchanged on > 64 KiB file preserves exact inode and mtime.
        let m = fs::metadata(&clean_path).unwrap();
        let (ino_before, mtime_before) = (m.ino(), m.modified().unwrap());
        let ip_same = run_cli(&[
            "--policy",
            "source@1",
            "--in-place",
            clean_path.to_str().unwrap(),
        ]);
        assert_eq!(ip_same.status.code(), Some(0));
        let m = fs::metadata(&clean_path).unwrap();
        assert_eq!(m.ino(), ino_before);
        assert_eq!(m.modified().unwrap(), mtime_before);

        // --in-place with CRLF repair replaces atomically with exact repaired length.
        let ip_rep = run_cli(&[
            "--policy",
            "prose@1",
            "--in-place",
            crlf_path.to_str().unwrap(),
        ]);
        assert_eq!(ip_rep.status.code(), Some(0));
        assert_eq!(
            fs::metadata(&crlf_path).unwrap().len(),
            crlf_len - crlf_reps
        );
        assert!(!has_temp_files(dir.path()));

        // Symlink and hard-link refusals preserved for --in-place.
        let sym = dir.path().join("sym.txt");
        std::os::unix::fs::symlink(&clean_path, &sym).unwrap();
        let sym_res = run_cli(&["--policy", "source@1", "--in-place", sym.to_str().unwrap()]);
        assert_eq!(sym_res.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&sym_res.stderr).contains("symbolic link"));

        let h1 = dir.path().join("hard1.txt");
        let h2 = dir.path().join("hard2.txt");
        fs::write(&h1, b"hello\n").unwrap();
        fs::hard_link(&h1, &h2).unwrap();
        let h_res = run_cli(&["--policy", "source@1", "--in-place", h1.to_str().unwrap()]);
        assert_eq!(h_res.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&h_res.stderr).contains("hard links"));
    }
}

#[test]
fn falsifier7_jobs_determinism() {
    let dir = TempDir::new("jobs");
    let mut paths = Vec::new();
    for i in 0..60usize {
        let name = format!("f{i:02}.txt");
        let p = dir.path().join(&name);
        match i % 7 {
            0 => fs::write(&p, format!("clean file {i}\n")).unwrap(),
            1 => fs::write(&p, format!("warn {i} \u{202E}end\n")).unwrap(),
            2 => fs::write(&p, format!("repair {i}\r\nline2\r\n")).unwrap(),
            3 => fs::write(&p, [b'a', 0xFF, b'\n']).unwrap(),
            4 => fs::write(&p, [b'b', 0x00, b'c', b'\n']).unwrap(),
            5 => {
                // Missing path on purpose (do not create).
            }
            _ => {
                let mut content = "streamed line for jobs determinism\n".repeat(2_200);
                if i % 2 == 0 {
                    content.push_str("tail\u{200B}mark\n");
                }
                fs::write(&p, content).unwrap();
            }
        }
        paths.push(p.to_string_lossy().into_owned());
    }
    let list_path = dir.path().join("files.txt");
    fs::write(&list_path, paths.join("\n") + "\n").unwrap();

    let modes: &[&[&str]] = &[
        &["measure"],
        &["inspect"],
        &["--policy", "prose@1"],
        &["--policy", "source@1", "--skip-binary"],
    ];
    for mode in modes {
        for fmt in ["text", "json", "jsonl", "github", "sarif"] {
            let mut base = mode.to_vec();
            base.extend(["--format", fmt, "--files-from", list_path.to_str().unwrap()]);
            let mut args1 = base.clone();
            args1.extend(["--jobs", "1"]);
            let mut args8 = base;
            args8.extend(["--jobs", "8"]);
            let out1 = run_cli(&args1);
            let out8 = run_cli(&args8);
            assert_eq!(out1.status.code(), out8.status.code(), "{mode:?} {fmt}");
            assert_eq!(
                out1.stdout, out8.stdout,
                "stdout differs for {mode:?} {fmt}"
            );
            assert_eq!(
                out1.stderr, out8.stderr,
                "stderr differs for {mode:?} {fmt}"
            );
        }
    }

    // --jobs 0 and non-batch --jobs 2 exit 2.
    let f0 = &paths[0];
    assert_eq!(run_cli(&["--jobs", "0", f0]).status.code(), Some(2));
    assert_eq!(
        run_cli(&["--jobs", "2", "anatomy", f0]).status.code(),
        Some(2)
    );
    assert_eq!(
        run_cli(&["--jobs", "2", "explain", "--policy", "prose@1", f0])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        run_cli(&["--jobs", "2", "compare", f0, f0]).status.code(),
        Some(2)
    );
}

#[test]
fn skewed_sizes_jobs_determinism() {
    let dir = TempDir::new("jobs-skewed");
    let mut paths = Vec::new();
    let big = dir.path().join("000_big.txt");
    write_repeated(
        &big,
        b"ordinary skewed batch line of ascii text\n",
        2 * 1024 * 1024,
    );
    paths.push(big.to_string_lossy().into_owned());
    for i in 0..200usize {
        let p = dir.path().join(format!("tiny_{i:03}.txt"));
        if i % 19 == 0 {
            fs::write(&p, format!("tiny warn {i}\u{200B}\n")).unwrap();
        } else {
            fs::write(&p, format!("tiny clean line {i}\n")).unwrap();
        }
        paths.push(p.to_string_lossy().into_owned());
    }
    let list_path = dir.path().join("skewed.nul");
    fs::write(&list_path, paths.join("\0") + "\0").unwrap();
    for fmt in ["jsonl", "text"] {
        let out1 = run_cli(&[
            "--policy",
            "source@1",
            "--format",
            fmt,
            "--files-from",
            list_path.to_str().unwrap(),
            "--null",
            "--jobs",
            "1",
        ]);
        let out4 = run_cli(&[
            "--policy",
            "source@1",
            "--format",
            fmt,
            "--files-from",
            list_path.to_str().unwrap(),
            "--null",
            "--jobs",
            "4",
        ]);
        assert_eq!(out1.status.code(), out4.status.code(), "fmt={fmt}");
        assert_eq!(out1.stdout, out4.stdout, "stdout differs for fmt={fmt}");
        assert_eq!(out1.stderr, out4.stderr, "stderr differs for fmt={fmt}");
    }
}

/// Run `args` in `dir` with standard output and error in files, so a large report never fills a
/// pipe, and fail if it has not ended after two minutes, as a deadlock would not. With `fifo`, a
/// named pipe among the inputs, a line is written to it after a pause.
#[cfg(target_os = "linux")]
fn run_bounded(dir: &Path, args: &[&str], fifo: Option<&Path>) -> (Option<i32>, Vec<u8>, Vec<u8>) {
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let (out_path, err_path) = (dir.join(format!("out-{id}")), dir.join(format!("err-{id}")));
    let mut child = Command::new(BIN)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(File::create(&out_path).unwrap())
        .stderr(File::create(&err_path).unwrap())
        .spawn()
        .unwrap();
    let ended = std::thread::scope(|scope| {
        if let Some(fifo) = fifo {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(1_500));
                fs::write(fifo, "written late \u{202E}\n").unwrap();
            });
        }
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut ended = true;
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                ended = false;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // A reader of the pipe, held until the writer is done, so it never waits for one that
        // has gone. O_NONBLOCK: open at once, writer or not.
        let _reader = fifo.map(|fifo| {
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(0o4000)
                .open(fifo)
        });
        ended
    });
    assert!(ended, "text-inspect {args:?} did not end in two minutes");
    let code = child.wait().unwrap().code();
    (
        code,
        fs::read(out_path).unwrap(),
        fs::read(err_path).unwrap(),
    )
}

/// The reorder buffer of `--jobs` at its limits, with the output of `--jobs 1` each time: a
/// first input that is not ready while the 9,000 after it finish, so the buffer fills its 8,192
/// slots; one result over its 16 MiB byte budget behind it; and a huge first input followed by
/// thousands of tiny ones. The first input is a named pipe that is written only after a pause,
/// so the slots fill whatever the machine's speed.
#[cfg(target_os = "linux")]
#[test]
fn jobs_reorder_buffer_at_its_limits() {
    let dir = TempDir::new("jobs-limits");
    // 46,000 warnings, each listed with its excerpt and what to do: over 16 MiB of report.
    let line = format!("{}\u{200B}{}\n", "a".repeat(60), "b".repeat(60));
    fs::write(dir.path().join("huge.txt"), line.repeat(46_000)).unwrap();
    fs::write(dir.path().join("tiny.txt"), "ok\n").unwrap();
    fs::write(dir.path().join("warn.txt"), "x\u{200B}\n").unwrap();
    let mut slots = String::from("pending.fifo\n");
    slots.push_str(&"tiny.txt\nwarn.txt\n".repeat(4_500));
    slots.push_str("huge.txt\n");
    slots.push_str(&"tiny.txt\n".repeat(10));
    fs::write(dir.path().join("slots.txt"), slots).unwrap();
    let mut first = String::from("huge.txt\n");
    first.push_str(&"warn.txt\ntiny.txt\n".repeat(1_500));
    fs::write(dir.path().join("first.txt"), first).unwrap();
    let fifo = dir.path().join("pending.fifo");

    let flags = ["--detail", "--findings", "100000", "--files-from"];
    let mut reference = None;
    for jobs in ["1", "4"] {
        let _ = fs::remove_file(&fifo);
        assert!(
            Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let mut args = flags.to_vec();
        args.extend(["slots.txt", "--jobs", jobs]);
        let run = run_bounded(dir.path(), &args, Some(&fifo));
        assert_eq!(
            run.0,
            Some(1),
            "--jobs {jobs}: {}",
            String::from_utf8_lossy(&run.2)
        );
        let huge = run
            .1
            .split(|&b| b == b'\n')
            .filter(|l| l.starts_with(b"huge.txt:"))
            .count();
        assert_eq!(huge, 46_001, "--jobs {jobs}: the huge report is whole");
        assert!(
            run.1.len() > 16 << 20,
            "the huge report passes the byte budget"
        );
        match &reference {
            None => reference = Some(run),
            Some(reference) => assert!(*reference == run, "--jobs {jobs} differs from --jobs 1"),
        }
    }
    let mut args = flags.to_vec();
    args.extend(["first.txt", "--format", "jsonl"]);
    let one = run_bounded(dir.path(), &[&args[..], &["--jobs", "1"]].concat(), None);
    let four = run_bounded(dir.path(), &[&args[..], &["--jobs", "4"]].concat(), None);
    assert_eq!(
        one.1
            .split(|&b| b == b'\n')
            .filter(|l| !l.is_empty())
            .count(),
        3_001
    );
    assert!(
        one == four,
        "a huge first input: --jobs 4 differs from --jobs 1"
    );
}

fn run_reorder_stats(
    dir: &Path,
    stats_path: &Path,
    args: &[&str],
) -> (Option<i32>, std::collections::BTreeMap<String, usize>) {
    let status = Command::new(BIN)
        .args(args)
        .env("INTEGRITY_REORDER_STATS_FILE", stats_path)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    let text = fs::read_to_string(stats_path).unwrap();
    let mut map = std::collections::BTreeMap::new();
    for line in text.lines() {
        let (k, v) = line.split_once('=').unwrap();
        map.insert(k.to_owned(), v.parse::<usize>().unwrap());
    }
    (status.code(), map)
}

fn assert_reorder_bounds(
    label: &str,
    stats: &std::collections::BTreeMap<String, usize>,
    expected_slots: usize,
) {
    let max_pending_bytes = stats["max_pending_bytes"];
    let max_pending_slots = stats["max_pending_slots"];
    let local_result_bytes = stats["local_result_bytes"];
    let batch_max = stats["batch_max"];
    let jobs = stats["jobs"];
    let peak_pending_bytes = stats["peak_pending_bytes"];
    let peak_buffered_bytes = stats["peak_buffered_bytes"];
    let peak_held_bytes = stats["peak_held_bytes"];
    let peak_pending_slots = stats["peak_pending_slots"];
    let max_slot_bytes = stats["max_slot_bytes"];
    let total_slots = stats["total_slots"];
    assert_eq!(total_slots, expected_slots, "{label}: slot count mismatch");
    let max_buffered = max_pending_bytes + jobs * (max_slot_bytes + local_result_bytes);
    let max_held = max_pending_bytes + jobs * (max_slot_bytes + local_result_bytes);
    let max_slots = max_pending_slots + jobs * batch_max;
    assert!(
        peak_pending_slots <= max_slots,
        "{label}: peak_pending_slots={peak_pending_slots} > {max_slots} ({stats:?})"
    );
    assert!(
        peak_pending_bytes <= max_buffered,
        "{label}: peak_pending_bytes={peak_pending_bytes} > {max_buffered} ({stats:?})"
    );
    assert!(
        peak_buffered_bytes <= max_buffered,
        "{label}: peak_buffered_bytes={peak_buffered_bytes} > {max_buffered} ({stats:?})"
    );
    assert!(
        peak_held_bytes <= max_held,
        "{label}: peak_held_bytes={peak_held_bytes} > {max_held} ({stats:?})"
    );
}

/// `--jobs` holds what its reorder budget allows, whatever the number of large reports: the
/// reorder buffer plus the writer's drained batch never exceeds the budget plus one in-flight
/// result per worker. Measured deterministically with the binary's internal byte counters rather
/// than process RSS, which depends on allocator arena retention and concurrent host load. The
/// counters are compiled into test builds only.
#[test]
fn jobs_memory_stays_within_the_reorder_budget() {
    // The binary reports its reorder counters only when built with debug assertions.
    if !cfg!(debug_assertions) {
        return;
    }
    let dir = TempDir::new("jobs-memory");
    fs::write(dir.path().join("large.txt"), "a\u{200B}b\n".repeat(8_000)).unwrap();
    fs::write(dir.path().join("slow.txt"), "a\u{00E9}b ".repeat(400_000)).unwrap();
    fs::write(dir.path().join("tiny.txt"), "ok\n").unwrap();

    // Case 1: Original mixed list of 48 large reports interleaved with tiny files.
    let list_mixed = format!("large.txt\n{}", "tiny.txt\n".repeat(20)).repeat(48);
    fs::write(dir.path().join("list-mixed.txt"), list_mixed).unwrap();
    let stats_mixed = dir.path().join("stats-mixed.txt");
    let (code_mixed, sm) = run_reorder_stats(
        dir.path(),
        &stats_mixed,
        &[
            "--format",
            "jsonl",
            "--findings",
            "100000",
            "--jobs",
            "4",
            "--files-from",
            "list-mixed.txt",
        ],
    );
    assert_eq!(code_mixed, Some(1));
    assert_reorder_bounds("mixed", &sm, 48 * 21);

    // Case 2: Adversarial slow-first file followed by 32 consecutive large reports (> 60 MiB
    // total output, well above the 16 MiB reorder budget).
    let list_adv = format!("slow.txt\n{}", "large.txt\n".repeat(32));
    fs::write(dir.path().join("list-adv.txt"), list_adv).unwrap();
    let stats_adv = dir.path().join("stats-adv.txt");
    let (code_adv, sa) = run_reorder_stats(
        dir.path(),
        &stats_adv,
        &[
            "--format",
            "jsonl",
            "--findings",
            "100000",
            "--jobs",
            "4",
            "--files-from",
            "list-adv.txt",
        ],
    );
    assert_eq!(code_adv, Some(1));
    assert_reorder_bounds("adversarial", &sa, 33);
}

/// Spawn `timeout 120 <cmd>` via Python `os.wait4` to capture exact child `ru_maxrss` (KiB).
fn run_with_peak_rss_kib(args: &[&str]) -> (i32, u64, String, String) {
    let py = r#"
import os, subprocess, sys
timeout_s = sys.argv[1]
cmd = ["timeout", timeout_s] + sys.argv[2:]
proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
try:
    pid, status, rusage = os.wait4(proc.pid, 0)
except Exception:
    proc.kill()
    raise
out = proc.stdout.read()
err = proc.stderr.read()
code = os.waitstatus_to_exitcode(status)
sys.stdout.buffer.write(f"{code}\n{rusage.ru_maxrss}\n{len(out)}\n".encode("ascii"))
sys.stdout.buffer.write(out)
sys.stdout.buffer.write(err)
"#;
    let mut cmd = Command::new("uv");
    cmd.args([
        "run",
        "--offline",
        "--no-project",
        "python",
        "-I",
        "-c",
        py,
        "120",
        BIN,
    ]);
    cmd.args(args);
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "runner stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut rest = out.stdout.as_slice();
    let mut next_line = || -> String {
        let pos = rest.iter().position(|&b| b == b'\n').unwrap();
        let line = String::from_utf8(rest[..pos].to_vec()).unwrap();
        rest = &rest[pos + 1..];
        line
    };
    let code: i32 = next_line().parse().unwrap();
    let rss: u64 = next_line().parse().unwrap();
    let out_len: usize = next_line().parse().unwrap();
    let stdout = String::from_utf8_lossy(&rest[..out_len]).into_owned();
    let stderr = String::from_utf8_lossy(&rest[out_len..]).into_owned();
    (code, rss, stdout, stderr)
}

#[test]
#[ignore = "generates a 1 GiB file under target/ and measures peak RSS"]
fn one_gib_ordinary_text_vmhwm() {
    let dir = TempDir::new("1gib-ordinary");
    let path = dir.path().join("ordinary-1gib.txt");
    let line = b"ordinary streaming text line of ASCII characters.\n"; // 50 B
    // Round up to an exact multiple of line length so the file ends with LF.
    let target = ONE_GIB.div_ceil(line.len() as u64) * line.len() as u64;
    let total = write_repeated(&path, line, target);
    assert!(total >= ONE_GIB);
    let p = path.to_str().unwrap();

    for (label, args) in [
        ("measure", vec!["measure", "--format=json", p]),
        ("inspect", vec!["inspect", "--format=json", p]),
        ("prose@1", vec!["--policy", "prose@1", "--format=json", p]),
        (
            "prose@1+final-newline",
            vec![
                "--policy",
                "prose@1",
                "--final-newline=one",
                "--format=json",
                p,
            ],
        ),
    ] {
        let (code, rss_kib, stdout, stderr) = run_with_peak_rss_kib(&args);
        println!(
            "1GiB ordinary {label}: exit={code} ru_maxrss={rss_kib} KiB ({}.{:02} MiB)",
            rss_kib / 1024,
            (rss_kib % 1024) * 100 / 1024
        );
        assert_eq!(code, 0, "{label}: stdout={stdout} stderr={stderr}");
        assert!(
            rss_kib <= MAX_ONE_GIB_RSS_KIB,
            "{label}: ru_maxrss={rss_kib} KiB exceeded {MAX_ONE_GIB_RSS_KIB} KiB"
        );
    }
}

#[test]
#[ignore = "generates a 1 GiB single-line file under target/ and measures peak RSS"]
fn one_gib_single_line_vmhwm() {
    let dir = TempDir::new("1gib-single-line");
    let path = dir.path().join("single-line-1gib.txt");
    let total = write_repeated(&path, b"a", ONE_GIB);
    assert_eq!(total, ONE_GIB);
    let p = path.to_str().unwrap();

    for (label, args) in [
        ("measure", vec!["measure", "--format=json", p]),
        ("inspect", vec!["inspect", "--format=json", p]),
        ("prose@1", vec!["--policy", "prose@1", "--format=json", p]),
    ] {
        let (code, rss_kib, stdout, stderr) = run_with_peak_rss_kib(&args);
        println!(
            "1GiB single-line {label}: exit={code} ru_maxrss={rss_kib} KiB ({}.{:02} MiB)",
            rss_kib / 1024,
            (rss_kib % 1024) * 100 / 1024
        );
        assert_eq!(code, 0, "{label}: stdout={stdout} stderr={stderr}");
        assert!(
            rss_kib <= MAX_ONE_GIB_RSS_KIB,
            "{label}: ru_maxrss={rss_kib} KiB exceeded {MAX_ONE_GIB_RSS_KIB} KiB"
        );
    }
}

#[test]
#[ignore = "compares invisibles@1 parity and peak RSS against rg"]
fn invisibles_parity_against_rg() {
    let dir = TempDir::new("rg-parity");
    let path = dir.path().join("invis.txt");
    let mut f = File::create(&path).unwrap();
    let clean_line = b"plain clean ascii line for scanning benchmark purposes\n";
    let mut expected_lines = 0u64;
    for i in 0..200_000u64 {
        if i % 10_000 == 42 {
            f.write_all("hit \u{200B} marker\n".as_bytes()).unwrap();
            expected_lines += 1;
        } else {
            f.write_all(clean_line).unwrap();
        }
    }
    f.flush().unwrap();
    let p = path.to_str().unwrap();

    let (ti_code, ti_rss, ti_out, _) =
        run_with_peak_rss_kib(&["--reject", "invisibles@1", "--format=json", p]);
    assert_eq!(ti_code, 1);
    assert!(
        ti_out.contains(&format!("\"count\":{expected_lines}")),
        "expected {expected_lines} in {ti_out}"
    );
    let rg_out = Command::new("rg")
        .args(["-c", "\u{200B}", p])
        .output()
        .unwrap();
    assert_eq!(rg_out.status.code(), Some(0));
    let rg_count: u64 = String::from_utf8(rg_out.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(rg_count, expected_lines);
    println!(
        "invisibles@1 parity vs rg: lines={expected_lines} text-inspect ru_maxrss={ti_rss} KiB ({}.{:02} MiB)",
        ti_rss / 1024,
        (ti_rss % 1024) * 100 / 1024
    );
}
