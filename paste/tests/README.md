# Check paste routes and the shell guards

To measure the fault classes along a route, run the conformance suite. After changing a guard, run its installation and input-discard checks. On Linux, use the handoff probe to see whether a later pasted line runs as a foreground command ends.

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
