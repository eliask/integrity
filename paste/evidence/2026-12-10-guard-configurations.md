# What changed with each earlier paste guard configuration

With `NOFLSH`, the terminal flag that preserves queued input on a signal, kept on through command exit, the later line ran in 0/520 marked Ctrl+C pastes per shell. With the earlier one-shot flush installed, typed keys were lost after an exit with a matching status. After an ordinary exit, later lines reached the next reader.

## Comparison

The earlier prompt guard set `NOFLSH` while editing. The optional flush cleared the queue once, after interrupt, quit or suspend statuses. [Repeat the ordinary-exit trial](#repeat-the-ordinary-exit-trial) · [Current single-file guard results](2026-12-10-default-guard.md)

| Earlier setup | Marked Ctrl+C paste around command exit | Short unmarked pastes into `cat` |
|---|---|---|
| `NOFLSH` kept on, prompt guard, no flush | Later line ran in 0/520 per shell | Later line ran in 100/100 per control and shell for Ctrl+C, Ctrl+backslash and Ctrl+Z |
| Prompt guard and flush, `NOFLSH` off during commands | Later line ran in 96/149 Bash and 178/178 zsh trials in the sampled gap after exit and before prompt protection | Later line ran in 0/100 per control and shell for the same three controls |

[Short-paste baseline](2026-12-10-guards.md#baseline-prompt-guard-and-one-shot-flush) · [Command-exit phases and timing](2026-12-10-races.md#a-paste-as-a-command-ends)

With session-wide `NOFLSH`, a separate buffer check counted how often the later line stayed available for editing. With `sleep 0.2` still in the foreground at the paste, the line stayed in the buffer in 19/19 Bash and 24/24 zsh trials without the flush and 6/19 Bash and 3/25 zsh trials with it. With `sleep` already out of the foreground, the counts were 19/41 Bash and 16/36 zsh without the flush. Neither shell ran the later line in these trials.

### `NOFLSH` without the prompt guard

With `stty noflsh` alone in Bash and zsh, the later line ran in 0/20 marked pastes at the prompt and 20/20 unmarked pastes into `cat` per shell and control (Ctrl+C, Ctrl+backslash and Ctrl+Z). At command end it ran in 0/260 marked Ctrl+C pastes per shell with the same setting. In Bash, adding the one-shot flush brought the short prompt and `cat` results to 0/20 per control and the marked Ctrl+C command-end result stayed at 0/260. For two controls into `cat` under Bash with only `stty noflsh` and the flush, it ran in 0/40 per pair across 1,000 and 4,000 bytes of padding.

## When the program ends without a signal

When `cat` or `head` ended with status 0, the rest of the paste reached the next reader. Foreground samples showed the one-shot flush process in 0/200 trials per shell, including 80 trials per shell with the flush installed. Each reader had 20 runs per shell and setup across the five configurations from no guard through session-wide `NOFLSH` with both historical files.

| First reader | Input that ended the command | What the first reader got | What the shell ran |
|---|---|---|---|
| `cat > A` | `one\r` then Ctrl+D at the start of the next line | `one` and its line break in every run | Both later lines, 100/100 per shell |
| `head -n1 > A` | A line ending in CR | Exactly the first line in every run | Both later lines, 100/100 per shell |

When a second `cat` was already part of the command, it received both remaining lines in all 40 trials per shell. The shell ran neither line. The setups were `cat > A; cat > B` and `head -n1 > A; cat > B`, with 10 runs per reader without a guard and 10 with session-wide `NOFLSH` and both files. Removing Ctrl+D before delivery would remove the trigger in the first case. `head -n1` exits after one line of ordinary text.

## Programs that catch `^C` and keep reading

A foreground reader that catches Ctrl+C and keeps reading still receives input after it. The terminal's `NOFLSH` setting also preserves bytes that were already queued at the signal. Each paste arrived in one write, with 10 trials per cell, shell and reader variant. The shell ran none of the later lines.

| Reader and paste | `NOFLSH` off during the command | `NOFLSH` kept on |
|---|---|---|
| Subshell `read` loop trapping interrupt, with `PRE1` and `PRE2` before Ctrl+C and `POST1` after | An empty line and `POST1` in 10/10. One zsh run also read `PRE1` before the interrupt took effect. | `PRE1`, `PRE2` and `POST1` in 10/10 |
| Python 3.14 interactive prompt, regular and `PYTHON_BASIC_REPL=1`, with two print lines before Ctrl+C and one after | The last line ran at once in 10/10 | All three lines ran at once in 10/10 |
| Same Python prompts, with start and end paste markers | The last line ran at once in 10/10. Enter ran nothing more. | Nothing ran until Enter, then all three lines in 10/10 |
| `less` 668, `j50g` before Ctrl+C, `j250g` after | Showed row 250 only, 10/10 | Showed rows 50 and 250, 10/10 |

Both Python prompts enabled bracketed paste, where the editor uses start and end markers to treat the enclosed text as a single paste. With `NOFLSH` off, immediate execution of the last marked line is consistent with Ctrl+C clearing the opening marker. With the flag on, all three lines ran only after Enter.

## When the discard runs, and when it does not

The earlier flush keyed off statuses 130, 131 and 148. It treated an explicit exit with one of those statuses the same as a command interrupted by the corresponding signal. The probe counted trials where the flush's Perl process appeared in a foreground sample. A short-lived process can fall between samples.

- A child shell slept for 300 ms and then exited with a preset status. With the flush installed, all six typed letters were lost for statuses 130, 131 and 148 in 240/240 trials, 20 per shell, setting and status. All keys survived for statuses 129, 1 and 0 in 240/240 trials. For status 130 without the flush, all keys survived in 80/80 trials with the prompt guard alone (A) or with the guard and session-wide `NOFLSH` (C), 20 per shell and setting.
- A Perl reader that caught `SIGINT` and exited with status 0 or 1 left the later line to run in 160/160 trials, 20 per shell, setting and status. The probe observed the flush process in 0/160 trials. With `cat` in its place, the probe observed the flush process in 80/80 trials and the later line ran in 0/80.
- After Ctrl+C interrupted `cat`, keys already queued for the next prompt survived in 20/20 trials per shell with session-wide `NOFLSH` and no flush. They were lost with the prompt guard alone and in both configurations with the flush. After a separate Ctrl+D ended `cat`, all six letters survived in 20/20 trials per shell and configuration, and the flush process never appeared in the foreground samples.

## Several control characters in one paste

For unmarked two-control pastes into `cat` under zsh with the earlier prompt guard and flush, the later line ran in 90/320 trials with session-wide `NOFLSH` and 0/240 with `NOFLSH` off during commands, across the shared padding sizes of 0, 1,000, 2,000 and 4,000 bytes. At 500 bytes of padding, zsh with session-wide `NOFLSH` and both files gave 0/20 for Ctrl+C then Ctrl+C and 3/20 for Ctrl+Z then Ctrl+C. With all five padding sizes, the session-wide zsh setup with both files gave 93/360 for the two control pairs.

Each paste arrived unmarked in one write to `cat > /dev/null`. A carriage return and the listed padding separated the two controls. The second control was followed by a carriage return, the later line and another carriage return. Cells show Ctrl+C then Ctrl+C first, followed by Ctrl+Z then Ctrl+C. A dash means no trials. The letters identify the archived probe configurations.

| Shell and setup | 0 bytes | 500 bytes | 1,000 bytes | 2,000 bytes | 4,000 bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bash, guard + flush (B) | 0/20, 0/20 | — | 0/20, 0/20 | 0/60, 0/60 | 0/20, 0/20 |
| Bash, session-wide `NOFLSH` + guard + flush (D) | 0/20, 0/20 | — | 0/20, 0/20 | 0/60, 0/60 | 0/20, 0/20 |
| Bash, `stty noflsh` + flush (E) | — | — | 0/20, 0/20 | — | 0/20, 0/20 |
| zsh, guard + flush (B) | 0/20, 0/20 | — | 0/20, 0/20 | 0/60, 0/60 | 0/20, 0/20 |
| zsh, session-wide `NOFLSH` + guard + flush (D) | 0/20, 0/20 | 0/20, 3/20 | 0/40, 22/40 | 3/60, 12/60 | 18/40, 35/40 |
| zsh, `stty noflsh` + flush (E) | — | — | 0/20, 15/20 | — | 8/20, 13/20 |

| Configurations | Padding in bytes | Runs per shell, control pair and padding |
| --- | --- | ---: |
| B and D, both shells | 0, 2,000 | 20 |
| B and D, both shells | 2,000 | 40 |
| D, zsh only | 500, 1,000, 4,000 | 20 |
| B and D, both shells | 1,000, 4,000 | 20 |
| E, both shells | 1,000, 4,000 | 20 |

At 4,000 bytes, zsh with session-wide `NOFLSH` and both files ran the line after two Ctrl+C characters in 3/20 in one batch and 15/20 in the other. At 1,000 bytes with Ctrl+Z then Ctrl+C, the batches gave 9/20 and 13/20. Foreground samples showed the flush process in some trials where the later line ran. Which process received each signal is unknown.

## Keys typed around a discard

Six letters arrived 50 ms apart. At a ready zsh prompt with the earlier prompt guard and flush, at least one key was lost in 20/20 trials when typing began immediately after a pasted Ctrl+C, 12/20 when it began at 10 ms and 5/20 at 30 ms. With session-wide `NOFLSH` and both files the counts were 20/20, 15/20 and 1/20.

At the Bash prompt, the probe observed the flush process in 0/40 trials with both files. Key loss occurred in 0/80 trials across the prompt guard alone and both files. Typing began immediately or 50 ms after the paste, with 20 runs per delay and setup.

After a separate Ctrl+C ended `cat`, at least one key was lost with the flush installed in 20/20 trials per shell and setting when typing started immediately. At 40 ms the counts were 0/20 in each Bash setup, 1/20 with prompt-only zsh and 5/20 with session-wide zsh. At the tested delays from 75 to 250 ms no key was lost (0/60 per setup). Without the flush, no key typed immediately after Ctrl+C was lost (0/20 per shell and setting).

## Test conditions

The configuration trials used Bash 5.3.9(1), zsh 5.9 (Ubuntu `5.9-8ubuntu3`), Linux `6.18.58.1-microsoft-standard-WSL2`, Perl 5.40.1 and Python 3.14.10. A valid configuration-probe run reached a prompt with bracketed paste enabled and ended with the shell in the foreground and 0.4 seconds of quiet. Tests that started a foreground command waited for it to take the terminal. The completion wait was up to eight seconds, or 15 seconds when closing a Python prompt that caught the interrupt. [`trial()` and `quiet()` in `guard_config.py`](historical-guards/guard_config.py)

## Repeat the ordinary-exit trial

Run from the repository root in Bash on Linux with `stty`, Perl and uv with a local Python 3.11 or newer. Put zsh 5.9 on `PATH`. If its module files are outside the installed default location, use `export PASTE_ZSH_MODULES=/path/to/modules` with your module directory. The command adjusts the archived probe's path settings in a temporary copy. [`base()` in `guard_config.py`](historical-guards/guard_config.py)

`none` loads neither file. `A` loads the prompt guard, `B` loads the prompt guard and flush, `C` keeps `NOFLSH` on with the prompt guard, and `D` keeps it on with both files. `N` sets `stty noflsh` alone and `E` pairs that setting with the flush.

`TAG2 ran` and `TAG3 ran` count later commands. `A=` and `B=` list the input captured by the first and second readers. `perl` counts trials that saw the flush process in the foreground. Expect 20 valid trials per row, both later commands in 20/20 and the flush process in 0/20. Any invalid trial makes the command exit nonzero.

```bash
(
    set -e
    mkdir -p target
    scratch=$(mktemp -d "$PWD/target/guard-config.XXXXXX")
    trap 'rm -r -- "$scratch"' EXIT
    export TMPDIR="$scratch" UV_NO_CACHE=1
    historic=paste/evidence/historical-guards
    sha256sum --strict -c "$historic/SHA256SUMS"
    mkdir -p "$scratch"/{harness,mitigations/bash,mitigations/zsh}
    cp "$historic/race-probes.py" "$scratch/harness/"
    sed -e 's@/tmp/zshpkg/root/usr/bin:@@g' \
        -e 's@"/tmp/zshpkg/root/usr/lib/x86_64-linux-gnu/zsh/5.9"@os.environ.get("PASTE_ZSH_MODULES")@' \
        "$historic/guard_config.py" > "$scratch/harness/guard_config.py"
    for shell in bash zsh; do
        cp "$historic"/{paste-guard,discard-after-signal}."$shell" "$scratch/mitigations/$shell/"
    done
    uv run --offline --no-project python -I "$scratch/harness/guard_config.py" \
        recipient --configs none,A,B,C,D --variants cat-eof:shell,head:shell \
        --runs 20 --jobs 3
)
```

[`main()` in the archived `guard_config.py`](historical-guards/guard_config.py) · [Source checksums](historical-guards/SHA256SUMS) · [Short-paste test](2026-12-10-guards.md#historical-commands) · [Command-end timing](2026-12-10-races.md#test-conditions-and-historical-commands)
