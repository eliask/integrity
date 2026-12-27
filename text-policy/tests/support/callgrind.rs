//! Deterministic Callgrind instruction-count (`Ir`) helper for growth and budget tests.
//!
//! Runs a command under `valgrind --tool=callgrind --cache-sim=no --branch-sim=no` and reads
//! `summary: <Ir>` from the generated callgrind output file. When `valgrind` is not installed
//! (e.g. off Linux or on a minimal runner), returns `None` unless `INTEGRITY_REQUIRE_CALLGRIND=1`
//! is set, in which case it panics so missing instrumentation cannot silently hide a regression.
#![allow(clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Locate the `valgrind` binary from `VALGRIND` or `PATH`.
pub fn find_valgrind() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("VALGRIND") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    let path_var = std::env::var_os("PATH")?;
    let exe_name = if cfg!(windows) {
        "valgrind.exe"
    } else {
        "valgrind"
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Whether callgrind is strictly required in this environment.
pub fn callgrind_required() -> bool {
    matches!(
        std::env::var("INTEGRITY_REQUIRE_CALLGRIND").as_deref(),
        Ok("1" | "true" | "yes")
    )
}

/// Return a usable `valgrind` path, or `None` when optional and missing.
#[allow(dead_code)]
pub fn valgrind_or_skip() -> Option<PathBuf> {
    match find_valgrind() {
        Some(path) => Some(path),
        None if callgrind_required() => {
            panic!("INTEGRITY_REQUIRE_CALLGRIND=1 is set but `valgrind` was not found on PATH");
        }
        None => None,
    }
}

/// Parse the `summary: <Ir>` line emitted by callgrind.
pub fn parse_summary_ir(contents: &str) -> Result<u64, String> {
    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix("summary:") {
            let token = rest
                .split_whitespace()
                .next()
                .ok_or_else(|| format!("empty summary line in callgrind output: {line:?}"))?;
            return token
                .parse::<u64>()
                .map_err(|err| format!("invalid Ir count {token:?}: {err}"));
        }
    }
    Err("callgrind output did not contain a `summary:` line".to_owned())
}

/// Run `program` with `args` and `envs` under Callgrind and return the collected `Ir` count.
///
/// If `toggle_collect` is `Some(pattern)`, Callgrind starts with collection off and toggles on
/// entering functions matching `pattern`, isolating the workload from process/harness startup.
///
/// Returns `Ok(None)` when `valgrind` is not available and `INTEGRITY_REQUIRE_CALLGRIND` is unset.
pub fn measure_ir(
    program: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    toggle_collect: Option<&str>,
    stdin_bytes: Option<&[u8]>,
    timeout: Duration,
    allowed_exit_codes: &[i32],
) -> Result<Option<u64>, String> {
    let Some(valgrind) = valgrind_or_skip() else {
        return Ok(None);
    };

    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let out_path = std::env::temp_dir().join(format!(
        "integrity-callgrind-{}-{seq}.out",
        std::process::id()
    ));
    let _cleanup = TempFile(&out_path);

    let mut cmd = Command::new(valgrind);
    cmd.arg("--tool=callgrind")
        .arg("--cache-sim=no")
        .arg("--branch-sim=no")
        .arg("--quiet")
        .arg(format!("--callgrind-out-file={}", out_path.display()));
    if let Some(pattern) = toggle_collect {
        cmd.arg("--collect-atstart=no")
            .arg(format!("--toggle-collect={pattern}"));
    }
    cmd.arg(program)
        .args(args)
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for &(key, val) in envs {
        cmd.env(key, val);
    }

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("failed to spawn valgrind: {err}"))?;
    if let Some(bytes) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        use std::io::Write;
        let _ = stdin.write_all(bytes);
    }

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "callgrind timed out after {:.1}s running {}",
                        timeout.as_secs_f64(),
                        program.display()
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => return Err(format!("wait failed: {err}")),
        }
    };

    let code = status.code().unwrap_or(-1);
    if !allowed_exit_codes.contains(&code) {
        let mut stderr = String::new();
        if let Some(mut err_pipe) = child.stderr.take() {
            use std::io::Read;
            let _ = err_pipe.read_to_string(&mut stderr);
        }
        return Err(format!(
            "callgrind child {} exited with {code} (allowed {allowed_exit_codes:?}): {stderr}",
            program.display()
        ));
    }

    let contents = std::fs::read_to_string(&out_path).map_err(|err| {
        format!(
            "failed to read callgrind output {}: {err}",
            out_path.display()
        )
    })?;
    parse_summary_ir(&contents).map(Some)
}

struct TempFile<'a>(&'a Path);

impl Drop for TempFile<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0);
    }
}
