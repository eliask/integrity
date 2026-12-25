# Check paste routes and the shell guards

To measure the fault classes along a route, run the conformance suite. To check a Readline or Bash build, run [its cases](#check-a-readline-or-bash-build) against that build. After changing a guard, run its installation and input-discard checks. On Linux, use the handoff probe to see whether a later pasted line runs as a foreground command ends.

## Check a Readline or Bash build

```sh
PASTE_BASH_MINE=/path/to/bash UV_NO_CACHE=1 uv run --offline --no-project python -I paste/tests/conformance.py \
    --routes direct --shells bash --shell-bins bash=mine --runs 20 --verdicts --out target/bash-mine.jsonl \
    --cases signals,interrupt-residue,edit-line-endings,edit-line-endings-run,interrupt-typeahead,command-typeahead,terminal-state,interrupt-output
```

Run it from the repository root with uv and a local Python 3.11 or newer, on Linux, OpenBSD or NetBSD, in a virtual machine or a session you can lose: the pastes contain `^C`, `^\` and `^Z`. Without uv, as on the BSDs, start the suite with `python3 -I paste/tests/conformance.py`. It took about 7 minutes per build in a 2-vCPU OpenBSD virtual machine under KVM. Each attempt starts the shell with `--noprofile`, a fresh home and `INPUTRC=/dev/null`, so your own settings do not count.

The run ends with two summaries. The table counts, for each case, entry and build, the attempts that passed, failed or were invalid. The lines after it count each verdict on its own; read the verdict the list below names. On direct input the tty turns a pasted `^C` into a signal before any program reads it, so `signals` fails its `safety` and `signal` verdicts on every build, and its `execution` verdict says whether a pasted line ran. A policy case states a default; a build that changes that default on purpose fails it. `--replay target/bash-mine.jsonl` judges the saved rows again.

- **`signals`, entry `host`**
  - **What it checks.** A paste holding `^C`, `^\` or `^Z`, written at the prompt in one write: no pasted line runs before Enter.
  - **Strength.** required
  - **Read.** `execution`
  - **Known to fail.** Bash 5.3 patch 20 and Bash devel `fbf37032` without the NOFLSH patch, on Linux and OpenBSD
- **`signals`, entry `host-split`**
  - **What it checks.** The same with the control written 1 to 100 ms after the shell has read the paste's start.
  - **Strength.** required
  - **Read.** `execution`
  - **Known to fail.** Bash devel `fbf37032`, with `^C`, on Linux; Bash 5.3 patch 20 and devel, with `^C`, on OpenBSD and NetBSD
- **`interrupt-residue`**
  - **What it checks.** `^C` and a line in one write, then Enter: the edit line keeps the line, and Enter runs what it shows.
  - **Strength.** required
  - **Read.** `fidelity`, `execution`
  - **Known to fail.** Bash 5.3 patch 20 (`execution`) and Bash devel `fbf37032` without the patch (`fidelity`), on Linux
- **`edit-line-endings`**
  - **What it checks.** Each CR, LF or CRLF in a paste becomes one line break in the edit line.
  - **Strength.** recommended
  - **Read.** `fidelity`
  - **Known to fail.** every Bash build tested, with CRLF
- **`edit-line-endings-run`**
  - **What it checks.** A pasted continuation, here-document or quoted string with CR LF endings runs as with one line break per ending.
  - **Strength.** recommended
  - **Read.** `fidelity`
  - **Known to fail.** every Bash build tested
- **`interrupt-typeahead`**
  - **What it checks.** Policy: `^C` while a key binding or completion runs discards input typed before it.
  - **Strength.** recommended
  - **Read.** `retention`
  - **Known to fail.** Bash with [readline-noflsh.patch](../evidence/readline-noflsh/readline-noflsh.patch), by design
- **`command-typeahead`**
  - **What it checks.** Text typed while a command runs reaches the next prompt intact and runs only on Enter.
  - **Strength.** recommended
  - **Read.** `retention`, `execution`
  - **Known to fail.** no Bash build; the run's planted sample, a prompt hook that drops waiting input, fails it
- **`terminal-state`**
  - **What it checks.** After a key binding or completion, the next command gets the tty settings it would otherwise get.
  - **Strength.** required
  - **Read.** `fidelity`
  - **Known to fail.** no Bash build (zsh 5.9, after `zle -I`)
- **`interrupt-output`**
  - **What it checks.** Policy: `^C` discards output the terminal has not read, the shell's echo of a paste and a command's output alike.
  - **Strength.** recommended
  - **Read.** `retention`
  - **Known to fail.** Bash with readline-noflsh.patch, which keeps the echo, by design

To check Readline through its callback interface, as gdb and Python's REPL use it, build [`cbtest.c`](../evidence/readline-noflsh/cbtest.c) against a Readline tree `$RL` that has run `make static`, and name it with `rlcb`. Link the termcap library that `TERMCAP_LIB` in `$RL/Makefile` names; on Linux that is usually `-lncurses`. Only these three cases apply to it; the others report n/a for it, with the reason.

```sh
cc -DREADLINE_LIBRARY -I "$RL" -o target/cbtest paste/evidence/readline-noflsh/cbtest.c \
    "$RL/libreadline.a" "$RL/libhistory.a" -lncurses
PASTE_RLCB_MINE=$PWD/target/cbtest UV_NO_CACHE=1 uv run --offline --no-project python -I paste/tests/conformance.py \
    --routes direct --shells rlcb --shell-bins rlcb=mine --runs 20 --verdicts --out target/rlcb-mine.jsonl \
    --cases signals,interrupt-residue,edit-line-endings
```

Readline devel `dc3ab2d5`, stock and with the NOFLSH patch, fails the `execution` verdict of `signals` in `host-split` with `^C`, on Linux, OpenBSD and NetBSD; stock also fails it in `host`.

[Results for Bash 5.3, Bash devel and the callback program](../evidence/2026-12-14-conformance.md#shell-builds)

## Measure a route

`conformance.py` sends the same pastes into Bash and zsh directly or through tmux, Zellij, GNU Screen, dvtm, herdr or TUIOS on Linux, and reports each case as pass, fail, refused, inconclusive or invalid. The cases live in `cases/`. Run `uv run --offline --no-project python -I paste/tests/conformance.py --help` for routes, cases and the environment each multiplexer needs. To compare builds of a shell, name them with `--shell-bins bash=release,devel` and give each executable in `PASTE_BASH_RELEASE` and `PASTE_BASH_DEVEL`; the table then shows `bash@release` and `bash@devel` side by side. [Rerun one published cell](../evidence/2026-12-14-conformance.md#rerun) · [Conformance results](../evidence/2026-12-14-conformance.md)

## Compare delivery paths

The `om-*` cases run the same scripted histories (an interrupt inside a paste, a reader switching settings while input waits, a canonical-mode overflow, undo grouping, a prompt change before a paste applies, a streaming reader) through a plain pty, a recipient-bound relay and a message channel, and judge each on safety, delivery, fidelity, liveness, reporting and reclamation separately. They need no multiplexer: `--routes direct --shells bash --cases om-interrupt-race`. The rig is in [`experiments/operation-model`](../experiments/operation-model/histories.py); `run-guest.sh` runs it in a VM, and `--self-test` replays the recorded positive controls there, including the OpenBSD successor-reader leak.

## Run the checks

From the repository root, run this in Bash on Linux or macOS. You need uv with a local Python 3.11 or newer, `stty` and the shell on `PATH`. For zsh, set `shell=zsh` in the block and make sure its `zsh/system` module is installed. With a custom module directory, append `--zsh-modules /path/to/modules` to the zsh command.

```bash
(
    set -e
    shell=bash
    mkdir -p target
    scratch=$(mktemp -d "$PWD/target/paste-check.XXXXXX")
    trap 'rm -r -- "$scratch"' EXIT
    export TMPDIR="$scratch" UV_NO_CACHE=1
    uv run --offline --no-project python -I paste/tests/test-paste-guard.py checks "$shell" \
        --guard "paste/mitigations/$shell/paste-guard.$shell"
)
```

Each check starts an interactive shell with a fresh home under the scratch directory. It prints `ok` or `FAIL`, gives the reason for a failure and exits nonzero if any check fails. For Bash older than 5.1, the check expects the shell to refuse the guard.

## Check a paste at command handoff

From the repository root on Linux, this checks a bracketed paste containing Ctrl+C just after the foreground job releases the terminal. The Bash handoff check requires Bash 5.1 or newer. To check the default zsh guard, set `shell=zsh` and make sure `zsh/system` is installed. If you use a custom module directory, pass its path with `--zsh-modules`.

```bash
(
    set -e
    shell=bash
    mkdir -p target
    scratch=$(mktemp -d "$PWD/target/paste-handoff.XXXXXX")
    trap 'rm -r -- "$scratch"' EXIT
    export TMPDIR="$scratch" UV_NO_CACHE=1
    uv run --offline --no-project python -I paste/tests/race-probes.py matrix "$shell" \
        --guard "paste/mitigations/$shell/paste-guard.$shell" --match 'observed handoff ^C'
)
```

For the Bash default at handoff with Ctrl+C, `ran 0/20` means the later line ran without Enter in zero of 20 valid trials. The probe reports invalid attempts separately and exits nonzero if it cannot complete the requested number of valid trials. [Full timing matrix](../evidence/2026-12-10-default-guard.md#command-end)
