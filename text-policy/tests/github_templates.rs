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
    // binary, one that is not UTF-8, a fixture, and a clean line to the old file.
    let permissive = Command::new(env!("CARGO_BIN_EXE_text-inspect"))
        .args(["--print-policy-string", "--policy", "source@1"])
        .args(["--permit", "bidi-controls@1", "--permit", "invisibles@1"])
        .output()
        .unwrap();
    std::fs::write(dir.join(".text-policy"), &permissive.stdout).unwrap();
    std::fs::write(dir.join("a.c"), "int a;\nint b; // x\u{202E}y\n").unwrap();
    std::fs::write(dir.join("nul.c"), b"a\0b\xE2\x80\xAE\n").unwrap();
    std::fs::write(dir.join("latin1.c"), b"caf\xE9 \xE2\x80\xAE\n").unwrap();
    std::fs::create_dir_all(dir.join("tests/fixtures")).unwrap();
    std::fs::write(dir.join("tests/fixtures/f.txt"), "\u{202E}\n").unwrap();
    std::fs::write(dir.join("old.txt"), "x\u{202E}y\nclean\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "pr"]);
    // The workflow, and the composite action with the same pathspec as its exclude input.
    let left_outs = [
        "Changed files the workflow's pathspecs left out, not checked: 1",
        "Changed files the exclude input left out, not checked: 1",
    ];
    for (step, left_out) in check_steps().into_iter().zip(left_outs) {
        let env = [
            ("BASE", base.as_str()),
            ("POLICY", ""),
            ("EXCLUDE", "tests/fixtures"),
        ];
        let out = bash(&dir, &step, &env);
        assert_checkout_untouched(&dir);
        let log = String::from_utf8(out.stdout.clone()).unwrap();
        assert_eq!(out.status.code(), Some(1), "{log}");
        for annotation in [
            "::notice file=.text-policy::This pull request changes .text-policy",
            "::error file=a.c,line=2,col=12,title=bidi-controls@1 invisibles@1::",
            "::error file=latin1.c,line=1,col=4,title=encoding::",
            "::warning file=nul.c,title=not checked::git diff records it as binary",
        ] {
            assert!(log.contains(annotation), "{annotation}\n{log}");
        }
        let summary = std::fs::read_to_string(dir.join("runner/summary.md")).unwrap();
        for line in [
            "checked 5 inputs under `source@1` (3 annotations): 2 refused, 1 not checked, 1 \
             passed with places refused on other lines, 1 passed",
            "- refused: `a.c`",
            "- refused: `latin1.c`",
            "- not checked: `nul.c` (git diff records it as binary, so it has no lines to check)",
            "- passed with places refused on other lines: `old.txt`",
            left_out,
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

/// A scratch repository whose base commit has `.text-policy`, holding `source@1`, and `old.txt`
/// with a direction control; returns it and the base commit.
fn repository_with_a_policy(name: &str) -> (PathBuf, String) {
    let dir = scratch(name);
    git(&dir, &["init", "-q"]);
    let policy = Command::new(env!("CARGO_BIN_EXE_text-inspect"))
        .args(["--print-policy-string", "--policy", "source@1"])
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
        let env = [("BASE", base.as_str()), ("POLICY", ""), ("EXCLUDE", "")];
        let out = bash(&dir, &step, &env);
        assert_checkout_untouched(&dir);
        let log = String::from_utf8(out.stdout.clone()).unwrap();
        assert_eq!(out.status.code(), Some(1), "{log}");
        for annotation in [
            "::notice file=.text-policy::This pull request changes .text-policy",
            "::error file=.text-policy,line=2,col=4,title=bidi-controls@1 invisibles@1::U+202E",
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
        let env = [("BASE", base.as_str()), ("POLICY", ""), ("EXCLUDE", "")];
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

/// A file that two lines of the action's `exclude` input match is counted once as left out.
#[test]
fn the_action_counts_each_left_out_file_once() {
    if !tool_present("git") || !tool_present("bash") {
        return;
    }
    let (dir, base) = repository_with_a_policy("left-out");
    std::fs::create_dir_all(dir.join("tests/fixtures")).unwrap();
    std::fs::write(dir.join("tests/fixtures/f.txt"), "\u{202E}\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "pr"]);
    let step = &check_steps()[1];
    let env = [
        ("BASE", base.as_str()),
        ("POLICY", ""),
        ("EXCLUDE", "tests\ntests/fixtures"),
    ];
    let out = bash(&dir, step, &env);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let summary = std::fs::read_to_string(dir.join("runner/summary.md")).unwrap();
    assert!(
        summary
            .lines()
            .any(|line| line == "Changed files the exclude input left out, not checked: 1"),
        "{summary}"
    );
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
        log.contains("::error file=body.txt,line=1,col=1,title=invisibles@1::U+FEFF"),
        "{log}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let clean = bash(&dir, &step, &[("BODY", "Summarize this.")]);
    assert_eq!(clean.status.code(), Some(0), "{clean:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// The text of the `## HEADING` section of the recipes page, up to the next section.
fn recipe_section(heading: &str) -> String {
    let page =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/recipes.md")).unwrap();
    let start = page
        .find(&format!("\n## {heading}\n"))
        .unwrap_or_else(|| panic!("recipes.md has no section {heading}"));
    let rest = &page[start + 1..];
    let end = rest[3..].find("\n## ").map_or(rest.len(), |at| at + 3);
    rest[..end].to_owned()
}

/// Recipes meant to be combined leave out the same files: adopting the commit hook or the
/// localization recipe must not undo the pathspecs of the pull-request check.
#[test]
fn the_recipes_leave_out_what_the_pull_request_check_leaves_out() {
    let workflow = std::fs::read_to_string(Path::new(EXAMPLES).join("text-inspect.yml")).unwrap();
    let skip = workflow
        .lines()
        .find_map(|line| line.trim().strip_prefix("skip=("))
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or_else(|| panic!("the workflow lists its pathspecs in skip=(...)"));
    let patterns: Vec<&str> = skip
        .split(' ')
        .map(|word| word.trim_matches('\''))
        .collect();
    assert!(!patterns.is_empty(), "{skip}");
    for heading in [
        "Refuse hidden characters in a commit",
        "Check localization data with direction marks",
    ] {
        let section = recipe_section(heading);
        for pattern in &patterns {
            let wanted = format!("':(exclude,glob){pattern}'");
            assert!(
                section.contains(&wanted),
                "{heading} does not leave out {pattern} as the workflow does:\n{section}"
            );
        }
    }
    // The pre-commit hook's `exclude` is a regular expression over the path, so it names the
    // folders.
    let hook = recipe_section("Check files before each commit");
    for pattern in &patterns {
        let folder = pattern.trim_matches('*').trim_matches('/');
        assert!(
            hook.contains(folder),
            "the pre-commit hook does not leave out {folder} as the workflow does:\n{hook}"
        );
    }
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
