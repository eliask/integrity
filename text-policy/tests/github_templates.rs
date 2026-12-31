//! The GitHub workflow templates in `examples/github`, run as a runner would run their check
//! steps: in a scratch git repository, with bash without `pipefail` and this build's
//! `text-inspect` on `PATH`. A template is what adopters copy, so its promises are held here.
#![cfg(unix)]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const EXAMPLES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/github");

/// The `run: |` block of the step whose name starts with `step` in `workflow`.
fn run_block(workflow: &str, step: &str) -> String {
    let text = std::fs::read_to_string(Path::new(EXAMPLES).join(workflow)).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let named = lines
        .iter()
        .position(|line| line.trim_start().starts_with(&format!("- name: {step}")))
        .unwrap_or_else(|| panic!("{workflow} has no step {step}"));
    let run = (named..lines.len())
        .find(|&at| lines[at].trim() == "run: |")
        .unwrap();
    let mut indent = None;
    let mut block = String::new();
    for line in &lines[run + 1..] {
        if line.trim().is_empty() {
            block.push('\n');
            continue;
        }
        let depth = line.len() - line.trim_start().len();
        let indent = *indent.get_or_insert(depth);
        if depth < indent {
            break;
        }
        block.push_str(&line[indent..]);
        block.push('\n');
    }
    block
}

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("integrity-templates-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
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
    String::from_utf8(out.stdout).unwrap()
}

/// `PATH` with this build's `text-inspect` first.
fn path_with_text_inspect() -> String {
    let bin = Path::new(env!("CARGO_BIN_EXE_text-inspect"))
        .parent()
        .unwrap();
    format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

/// Run `script` with plain bash in `dir`, as a step whose shell sets no `pipefail`.
fn bash(dir: &Path, script: &str, env: &[(&str, &str)]) -> Output {
    let runner = dir.join("runner");
    std::fs::create_dir_all(&runner).unwrap();
    let summary = runner.join("summary.md");
    std::fs::write(&summary, "").unwrap();
    Command::new("bash")
        .current_dir(dir)
        .args(["--noprofile", "--norc", "-c", script])
        .env("PATH", path_with_text_inspect())
        .env("RUNNER_TEMP", &runner)
        .env("GITHUB_STEP_SUMMARY", &summary)
        .envs(env.iter().copied())
        .output()
        .unwrap()
}

fn tool_present(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

/// The pull-request check reads its policy from the base commit, names every changed file it
/// could not check, refuses a file that is not UTF-8, takes its status from text-inspect in a
/// shell without `pipefail`, and writes a summary that names the policy and the files.
#[test]
fn the_pull_request_check_cannot_be_weakened_by_the_change_and_names_what_it_skips() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let dir = scratch("pr");
    git(&dir, &["init", "-q"]);
    std::fs::write(dir.join("a.c"), "int a;\n").unwrap();
    std::fs::write(dir.join("old.txt"), "x\u{202E}y\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    let base = git(&dir, &["rev-parse", "HEAD"]).trim().to_owned();
    git(&dir, &["checkout", "-q", "-b", "pr"]);
    // The pull request permits what it then adds, adds a file with a NUL byte that git calls
    // binary, one that is not UTF-8, and a clean line to the old file.
    let permissive = Command::new(env!("CARGO_BIN_EXE_text-inspect"))
        .args(["--print-policy-string", "--policy", "source"])
        .args(["--permit", "bidi-controls", "--permit", "invisibles"])
        .output()
        .unwrap();
    std::fs::write(dir.join(".text-policy"), &permissive.stdout).unwrap();
    std::fs::write(dir.join("a.c"), "int a;\nint b; // x\u{202E}y\n").unwrap();
    std::fs::write(dir.join("nul.c"), b"a\0b\xE2\x80\xAE\n").unwrap();
    std::fs::write(dir.join("latin1.c"), b"caf\xE9 \xE2\x80\xAE\n").unwrap();
    std::fs::write(dir.join("old.txt"), "x\u{202E}y\nclean\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "pr"]);
    for step in check_steps() {
        let env = [("BASE", base.as_str()), ("POLICY", "")];
        let out = bash(&dir, &step, &env);
        assert_checkout_untouched(&dir);
        let log = String::from_utf8(out.stdout.clone()).unwrap();
        assert_eq!(out.status.code(), Some(1), "{log}");
        for annotation in [
            "::notice file=.text-policy::This pull request changes .text-policy",
            "::error file=a.c,line=2,col=12,title=bidi-controls invisibles::",
            "::error file=latin1.c,line=1,col=4,title=encoding::",
            "::warning file=nul.c,title=not checked::not text (a NUL byte at byte 1)",
        ] {
            assert!(log.contains(annotation), "{annotation}\n{log}");
        }
        let summary = std::fs::read_to_string(dir.join("runner/summary.md")).unwrap();
        for line in [
            "checked 5 inputs under `source` (3 annotations): 2 refused, 1 not checked, 1 \
             passed with places refused on other lines, 1 passed",
            "- refused: `a.c`",
            "- refused: `latin1.c`",
            "- not checked: `nul.c` (not text (a NUL byte at byte 1))",
            "- passed with places refused on other lines: `old.txt`",
            "This pull request changes .text-policy; the check used the base commit's policy, and \
             the new one takes effect after merge.",
        ] {
            assert!(
                summary.lines().any(|found| found == line),
                "{line}\n{summary}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The check steps of the workflow and of the composite action, which must behave alike.
fn check_steps() -> [String; 2] {
    [
        run_block("text-inspect.yml", "Check the lines this pull request adds"),
        run_block(
            "text-inspect-action/action.yml",
            "Check the lines this pull request adds",
        ),
    ]
}

/// A check step writes only outside the checkout it checks, so what it reads is what the pull
/// request holds.
fn assert_checkout_untouched(dir: &Path) {
    let status = git(dir, &["status", "--porcelain", "--untracked-files=no"]);
    assert!(
        status.is_empty(),
        "the check changed the checkout:\n{status}"
    );
}

/// A scratch repository whose base commit has `.text-policy`, holding `source`, and `old.txt`
/// with a direction control; returns it and the base commit.
fn repository_with_a_policy(name: &str) -> (PathBuf, String) {
    let dir = scratch(name);
    git(&dir, &["init", "-q"]);
    let policy = Command::new(env!("CARGO_BIN_EXE_text-inspect"))
        .args(["--print-policy-string", "--policy", "source"])
        .output()
        .unwrap();
    std::fs::write(dir.join(".text-policy"), &policy.stdout).unwrap();
    std::fs::write(dir.join("old.txt"), "x\u{202E}y\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    let base = git(&dir, &["rev-parse", "HEAD"]).trim().to_owned();
    git(&dir, &["checkout", "-q", "-b", "pr"]);
    (dir, base)
}

/// A pull request that adds a direction control to `.text-policy` itself is checked against
/// the base commit's policy and fails on that line.
#[test]
fn a_pull_request_cannot_hide_a_character_in_the_policy_file() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let (dir, base) = repository_with_a_policy("policy-line");
    let mut policy = std::fs::read_to_string(dir.join(".text-policy")).unwrap();
    policy.push_str("# x\u{202E}y\n");
    std::fs::write(dir.join(".text-policy"), policy).unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "pr"]);
    for step in check_steps() {
        let env = [("BASE", base.as_str()), ("POLICY", "")];
        let out = bash(&dir, &step, &env);
        assert_checkout_untouched(&dir);
        let log = String::from_utf8(out.stdout.clone()).unwrap();
        assert_eq!(out.status.code(), Some(1), "{log}");
        for annotation in [
            "::notice file=.text-policy::This pull request changes .text-policy",
            "::error file=.text-policy,line=2,col=4,title=bidi-controls invisibles::U+202E",
        ] {
            assert!(log.contains(annotation), "{annotation}\n{log}");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// When the pull request leaves `.text-policy` as the base has it, the commands the check prints
/// name `.text-policy`, which runs in a clone, not the runner's copy.
#[test]
fn the_printed_commands_name_the_policy_file_a_clone_has() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let (dir, base) = repository_with_a_policy("policy-name");
    std::fs::write(dir.join("old.txt"), "x\u{202E}y\nclean\n").unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "pr"]);
    for step in check_steps() {
        let env = [("BASE", base.as_str()), ("POLICY", "")];
        let out = bash(&dir, &step, &env);
        let log = String::from_utf8(out.stdout.clone()).unwrap();
        assert_eq!(out.status.code(), Some(0), "{log}");
        assert!(
            log.contains("check the whole file: text-inspect --policy .text-policy old.txt"),
            "{log}"
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The base commit's path lines leave a fixture out and give localization data its own policy,
/// and a path line the pull request adds does not judge it: what it leaves out is still checked.
#[test]
fn path_lines_come_from_the_base_commit_too() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let pin = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_text-inspect"))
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
    let dir = scratch("path-lines");
    git(&dir, &["init", "-q"]);
    let policy = format!("{source}\ntests/fixtures/** skip\nlocales/** {marks}\n");
    std::fs::write(dir.join(".text-policy"), &policy).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    let base = git(&dir, &["rev-parse", "HEAD"]).trim().to_owned();
    git(&dir, &["checkout", "-q", "-b", "pr"]);
    for (path, text) in [
        ("tests/fixtures/f.txt", "\u{202E}\n"),
        ("locales/he.txt", "a\u{200F}b\n"),
        ("src/a.c", "// a\u{200F}b\n"),
    ] {
        std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.join(path), text).unwrap();
    }
    std::fs::write(dir.join(".text-policy"), format!("{policy}src/** skip\n")).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "pr"]);
    for step in check_steps() {
        let out = bash(&dir, &step, &[("BASE", base.as_str()), ("POLICY", "")]);
        let log = String::from_utf8(out.stdout.clone()).unwrap();
        assert_eq!(out.status.code(), Some(1), "{log}");
        for annotation in [
            "::error file=src/a.c,line=1,col=5,title=direction-marks::",
            "::warning file=tests/fixtures/f.txt,title=not checked::left out by ",
        ] {
            assert!(log.contains(annotation), "{annotation}\n{log}");
        }
        assert!(!log.contains("file=locales/he.txt"), "{log}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A pull request that changes the policy file is judged by the base commit's copy, which the
/// summary and the printed commands name as such rather than by its place on the runner, and a
/// policy file given to the action as `policy:` is read from the base commit the same way.
#[test]
fn the_base_commits_policy_is_named_and_read_from_the_base_for_the_action_too() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let (dir, base) = repository_with_a_policy("base-label");
    let policy = std::fs::read_to_string(dir.join(".text-policy")).unwrap();
    std::fs::write(dir.join("ci.policy"), &policy).unwrap();
    git(&dir, &["add", "ci.policy"]);
    git(&dir, &["commit", "-q", "-m", "ci policy"]);
    let base_with_ci = git(&dir, &["rev-parse", "HEAD"]).trim().to_owned();
    let permissive = Command::new(env!("CARGO_BIN_EXE_text-inspect"))
        .args(["--print-policy-string", "--policy", "source"])
        .args(["--permit", "bidi-controls", "--permit", "invisibles"])
        .output()
        .unwrap();
    for name in [".text-policy", "ci.policy"] {
        std::fs::write(dir.join(name), &permissive.stdout).unwrap();
    }
    std::fs::write(dir.join("old.txt"), "x\u{202E}y\nclean\n").unwrap();
    std::fs::write(dir.join("new.rs"), "a\u{202E}b\n").unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "pr"]);
    git(&dir, &["add", "new.rs"]);
    git(&dir, &["commit", "-q", "-m", "pr2"]);
    for step in check_steps() {
        let out = bash(&dir, &step, &[("BASE", base.as_str()), ("POLICY", "")]);
        let log = String::from_utf8(out.stdout.clone()).unwrap();
        assert_eq!(out.status.code(), Some(1), "{log}");
        assert!(!log.contains("base.text-policy"), "{log}");
        assert!(
            log.contains("check the whole file: text-inspect --policy .text-policy old.txt"),
            "{log}"
        );
        assert_commands_run(&dir, &log);
        let summary = std::fs::read_to_string(dir.join("runner/summary.md")).unwrap();
        assert!(
            summary.contains("checked 4 inputs under `.text-policy (base commit)`"),
            "{summary}"
        );
        assert!(!summary.contains("base.text-policy"), "{summary}");
    }
    let action = &check_steps()[1];
    let out = bash(
        &dir,
        action,
        &[("BASE", base_with_ci.as_str()), ("POLICY", "ci.policy")],
    );
    let log = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(out.status.code(), Some(1), "{log}");
    for line in [
        "::notice file=ci.policy::This pull request changes ci.policy",
        "::error file=new.rs,line=1,col=2,title=bidi-controls invisibles::",
    ] {
        assert!(log.contains(line), "{line}\n{log}");
    }
    // A policy file the base commit lacks cannot judge the pull request that adds it.
    let out = bash(
        &dir,
        action,
        &[("BASE", base.as_str()), ("POLICY", "ci.policy")],
    );
    let log = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(out.status.code(), Some(2), "{log}");
    assert!(
        log.contains("::error file=ci.policy::The policy file ci.policy is not in the base commit"),
        "{log}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// The commands a check's output prints: from each `text-inspect ` or `git show `, to where the
/// sentence around it goes on.
fn printed_commands(log: &str) -> Vec<String> {
    let mut found = Vec::new();
    for start in ["text-inspect ", "git show "] {
        for (at, _) in log.match_indices(start) {
            let rest = &log[at..];
            let end = ["; ", ", and give", " prints", ")", "`", "\n", "%0A"]
                .iter()
                .filter_map(|stop| rest.find(stop))
                .min()
                .unwrap_or(rest.len());
            found.push(rest[..end].to_owned());
        }
    }
    found
}

/// Every command `log` prints parses as shell and names no file of the runner, so it runs as
/// typed in a clone; the `git show` lines and the whole-file checks are run there.
fn assert_commands_run(dir: &Path, log: &str) {
    let commands = printed_commands(log);
    assert!(!commands.is_empty(), "{log}");
    let runner = dir.join("runner");
    for command in &commands {
        assert!(
            !command.contains(runner.to_str().unwrap()) && !command.contains("(base commit)"),
            "{command}\n{log}"
        );
        let parsed = Command::new("bash")
            .args(["-n", "-c", command])
            .output()
            .unwrap();
        assert!(parsed.status.success(), "{command}: {parsed:?}");
    }
    // The `git show` lines first, as a reader runs them before the commands they write for.
    let fetches = commands
        .iter()
        .filter(|command| command.starts_with("git show "));
    let checks = commands
        .iter()
        .filter(|command| command.ends_with(" old.txt"));
    for command in fetches.chain(checks) {
        let out = Command::new("bash")
            .current_dir(dir)
            .args(["--noprofile", "--norc", "-c", command])
            .env("PATH", path_with_text_inspect())
            .output()
            .unwrap();
        assert!(
            matches!(out.status.code(), Some(0 | 1)),
            "{command}: {out:?}"
        );
    }
}

/// A pull request that deletes `.text-policy` is judged by the base commit's copy, and the
/// commands the check prints run in a clone after the one that writes that copy.
#[test]
fn printed_commands_run_in_a_clone_when_only_the_base_has_the_policy() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let (dir, base) = repository_with_a_policy("base-only");
    git(&dir, &["rm", "-q", ".text-policy"]);
    std::fs::write(dir.join("old.txt"), "x\u{202E}y\nclean\n").unwrap();
    std::fs::write(dir.join("new.rs"), "a\u{202E}b\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "pr"]);
    for step in check_steps() {
        let out = bash(&dir, &step, &[("BASE", base.as_str()), ("POLICY", "")]);
        let log = String::from_utf8(out.stdout.clone()).unwrap();
        assert_eq!(out.status.code(), Some(1), "{log}");
        assert!(
            log.contains(&format!(
                "first write the base commit's policy: git show {base}:.text-policy > \
                 base.text-policy"
            )),
            "{log}"
        );
        assert!(
            log.contains("check the whole file: text-inspect --policy base.text-policy old.txt"),
            "{log}"
        );
        assert!(log.contains("under `.text-policy (base commit)`"), "{log}");
        assert_commands_run(&dir, &log);
        let _ = std::fs::remove_file(dir.join("base.text-policy"));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// A diff git cannot write, as from a base the clone lacks, fails the check rather than leave
/// nothing to check, in a shell without `-e` or `pipefail`.
#[test]
fn a_failing_git_diff_fails_the_check() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let (dir, _) = repository_with_a_policy("no-base");
    let missing = "0123456789abcdef0123456789abcdef01234567";
    for step in check_steps() {
        let out = bash(&dir, &step, &[("BASE", missing), ("POLICY", "")]);
        assert_ne!(out.status.code(), Some(0), "{out:?}");
        assert!(
            !String::from_utf8_lossy(&out.stdout).contains("checked 0 inputs"),
            "{out:?}"
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The agent gate hands on exactly what it checked: a leading U+FEFF, which the agent reads as
/// text, is refused, not read as the file's signature and passed on.
#[test]
fn the_agent_gate_refuses_a_leading_byte_order_mark() {
    if !tool_present("bash") {
        return;
    }
    let dir = scratch("agent");
    let step = run_block("agent-input-gate.yml", "Check the title, body and comment");
    let env = [
        ("TITLE", "Fix the bug"),
        ("BODY", "\u{FEFF}Summarize this."),
        ("COMMENT", ""),
    ];
    let out = bash(&dir, &step, &env);
    let log = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(out.status.code(), Some(1), "{log}");
    assert!(
        log.contains("::error file=body.txt,line=1,col=1,title=invisibles::U+FEFF"),
        "{log}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let clean = bash(&dir, &step, &[("BODY", "Summarize this.")]);
    assert_eq!(clean.status.code(), Some(0), "{clean:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The fenced block of `language` that follows the heading `heading` in recipes.md.
fn recipe_block(heading: &str, language: &str) -> String {
    let page =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/recipes.md"))
            .unwrap();
    let section = page
        .split_once(&format!("\n{heading}\n"))
        .unwrap_or_else(|| panic!("recipes.md has no {heading}"))
        .1;
    let block = section.split_once(&format!("```{language}\n")).unwrap().1;
    block.split_once("```\n").unwrap().0.to_owned()
}

/// A repository whose index holds what a commit would hold and whose working tree differs: a
/// staged direction control in `bad.rs`, cleaned in the working copy; one in a file a `-diff`
/// attribute marks, in a UTF-16 file and in a name; a clean file and a binary one.
fn staged_repository(name: &str) -> PathBuf {
    let dir = scratch(name);
    git(&dir, &["init", "-q"]);
    std::fs::write(dir.join("clean.txt"), "clean\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    std::fs::write(dir.join("bad.rs"), "let s = \"a\u{202E}b\";\n").unwrap();
    std::fs::write(dir.join(".gitattributes"), "*.lock -diff\n").unwrap();
    std::fs::write(dir.join("deps.lock"), "dep x\u{202E}y\n").unwrap();
    let utf16: Vec<u8> = "int a; // x\u{202E}y\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(dir.join("u16.c"), utf16).unwrap();
    std::fs::write(dir.join("n\u{202E}.rs"), "clean\n").unwrap();
    std::fs::write(dir.join("logo.png"), b"\x89PNG\r\n\x1a\n\0\0").unwrap();
    std::fs::write(dir.join("clean.txt"), "clean\nstill clean\n").unwrap();
    git(&dir, &["add", "."]);
    std::fs::write(dir.join("bad.rs"), "let s = \"ab\";\n").unwrap();
    dir
}

/// The commit hook of recipes.md checks what the commit holds, with the probe the pull-request
/// check makes: the staged blob, not a cleaned working copy; a file git calls binary only by a
/// `-diff` attribute; a UTF-16 file; and each name. It prints only the problems and a summary,
/// reads the staged `.text-policy`, and falls back to `source` without one.
#[test]
fn the_commit_hook_checks_the_staged_files_names_and_policy() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let hook = recipe_block("## Refuse hidden characters in a commit", "bash");
    let dir = staged_repository("hook");
    let out = bash(&dir, &hook, &[]);
    let log = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(out.status.code(), Some(1), "{log}");
    for line in [
        "bad.rs:1:11: error[bidi-controls, invisibles]: U+202E",
        "deps.lock:1:6: error[bidi-controls, invisibles]: U+202E",
        "u16.c:1:12: error[bidi-controls, invisibles]: U+202E",
        "n\\u{202E}.rs: source: refused: the file name holds U+202E",
        "logo.png: not checked: not text",
    ] {
        assert!(log.contains(line), "{line}\n{log}");
    }
    // Files that pass print nothing.
    assert!(
        !log.contains("clean.txt") && !log.contains(".gitattributes"),
        "{log}"
    );
    assert!(
        log.ends_with("text-inspect: checked 7 staged files; 4 did not pass\n"),
        "{log}"
    );
    // The staged .text-policy decides; with unstaged edits to it the hook stops.
    let permissive = Command::new(env!("CARGO_BIN_EXE_text-inspect"))
        .args(["--print-policy-string", "--policy", "source"])
        .args(["--permit", "bidi-controls", "--permit", "invisibles"])
        .output()
        .unwrap();
    std::fs::write(dir.join(".text-policy"), &permissive.stdout).unwrap();
    git(&dir, &["add", ".text-policy"]);
    let out = bash(&dir, &hook, &[]);
    let log = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(out.status.code(), Some(0), "{log}");
    std::fs::write(dir.join(".text-policy"), "").unwrap();
    let out = bash(&dir, &hook, &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(".text-policy has unstaged changes"),
        "{out:?}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// The lefthook recipe checks the staged version of each file too, so a staged direction
/// control in a file cleaned in the working tree still stops the commit. lefthook substitutes
/// the staged files, each quoted for the shell, for `{staged_files}`.
#[test]
fn the_lefthook_recipe_checks_the_staged_blobs() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let yaml = recipe_block("### lefthook", "yaml");
    let run = yaml.split_once("run: |\n").unwrap().1;
    let indent = run.len() - run.trim_start().len();
    let script: String = run
        .lines()
        .map(|line| format!("{}\n", line.get(indent..).unwrap_or("")))
        .collect();
    let dir = staged_repository("lefthook");
    let policy = Command::new(env!("CARGO_BIN_EXE_text-inspect"))
        .args(["--print-policy-string", "--policy", "source"])
        .output()
        .unwrap();
    std::fs::write(dir.join(".text-policy"), &policy.stdout).unwrap();
    git(&dir, &["add", ".text-policy"]);
    let script = script.replace("{staged_files}", "'bad.rs' 'clean.txt'");
    let out = bash(&dir, &script, &[]);
    let log = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(out.status.code(), Some(1), "{log}");
    assert!(
        log.contains("bad.rs:1:11: error[bidi-controls, invisibles]"),
        "{log}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Every Markdown file of the repository, except build output and dependencies.
fn markdown_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            if !matches!(&*name, "target" | "node_modules" | "notes_internal")
                && !name.starts_with('.')
            {
                markdown_files(&path, found);
            }
        } else if name.ends_with(".md") {
            found.push(path);
        }
    }
}

/// The commands a Markdown page shows: each code span and each line of a fenced block.
fn commands(page: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut fenced = false;
    for line in page.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if fenced {
            found.push(line);
        } else {
            found.extend(line.split('`').skip(1).step_by(2));
        }
    }
    found
}

/// A pull-request check must catch files with a NUL byte in their first 8,000 bytes, which
/// `--skip-binary` leaves unchecked, so no page, help text or template shows it with
/// `--changed-lines`.
#[test]
fn no_command_checks_a_change_with_skip_binary() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let both = |text: &str| text.contains("--skip-binary") && text.contains("--changed-lines");
    let mut pages = Vec::new();
    markdown_files(root, &mut pages);
    assert!(pages.len() > 10, "{pages:?}");
    let mut found = Vec::new();
    for page in &pages {
        let text = std::fs::read_to_string(page).unwrap();
        found.extend(
            commands(&text)
                .into_iter()
                .filter(|command| both(command))
                .map(|command| format!("{}: {command}", page.display())),
        );
    }
    for file in [
        "text-policy/src/bin/inspector/help.rs",
        "examples/github/text-inspect.yml",
        "examples/github/text-inspect-action/action.yml",
        "examples/github/agent-input-gate.yml",
    ] {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        found.extend(
            text.lines()
                .filter(|line| both(line))
                .map(|line| format!("{file}: {line}")),
        );
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}
