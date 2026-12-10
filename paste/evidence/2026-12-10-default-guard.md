# What the single-file Bash and zsh guards stop

Keep Bash's built-in `read` and zsh's `sysread` from `zsh/system` to discard queued input. A delayed write can outlast either drain. When the inherited `NOFLSH` setting is off, the default zsh guard leaves a gap after a command gives up the terminal and before the guard takes effect. [Split pastes](#split-pastes) · [Command end](#command-end)

For single-chunk Ctrl+C pastes of 16 to 64 KiB, a later line ran in 6/200 with the Bash default. All six were 64 KiB pastes into `cat` through tmux. The later line ran in 0/200 with the zsh default and 0/200 with the session-wide zsh alternative. [Large pastes](#large-pastes)

`NOFLSH` keeps queued input when the terminal sends a signal, so an unread opening paste marker can still reach the line editor. The Bash default keeps the flag on until exit. The zsh default sets it at the prompt and restores the previous setting during commands. For bracketed pastes containing Ctrl+C, Ctrl+backslash or Ctrl+Z at command end or handoff, the later line ran in 0/480 with the Bash default, 539/960 with the zsh default and 0/960 with session-wide zsh. For unmarked pastes into `cat` with Ctrl+C then Ctrl+C or Ctrl+Z then Ctrl+C, it ran in 0/160 with the Bash default, 0/320 with the zsh default and 156/320 with session-wide zsh. [Bash installation](../mitigations/bash/README.md) · [zsh installation](../mitigations/zsh/README.md)

A result counts runs where `echo PW""NED` printed its marker without another press of Enter, over valid runs. The [typeahead](#typeahead) and [Python prompt](#python-prompt) tables count the typed command and Python's own responses. [Saved probe output](drain-variants/results.txt)

## Short pastes and two controls

At the prompt, a short paste includes start and end markers. The probe sends unmarked input in one write to a foreground `cat` with its output redirected to `/dev/null`. A carriage return and the listed padding bytes separate the two controls. The saved output calls the padding count “bytes between.”

| Paste | Bash, session-wide | zsh, prompt-only | zsh, session-wide |
| --- | ---: | ---: | ---: |
| prompt, `^C` | 0/20 | 0/20 | 0/20 |
| prompt, `^\` | 0/20 | 0/20 | 0/20 |
| prompt, `^Z` | 0/20 | 0/20 | 0/20 |
| cat, `^C` | 0/20 | 0/20 | 0/20 |
| cat, `^\` | 0/20 | 0/20 | 0/20 |
| cat, `^Z` | 0/20 | 0/20 | 0/20 |
| cat, `^C` then `^C`, 0 padding bytes | 0/20 | 0/20 | 0/20 |
| cat, `^C` then `^C`, 1,000 padding bytes | 0/20 | 0/20 | 0/20 |
| cat, `^C` then `^C`, 2,000 padding bytes | 0/20 | 0/20 | 7/20 |
| cat, `^C` then `^C`, 4,000 padding bytes | 0/20 | 0/100 | 59/100 |
| cat, `^Z` then `^C`, 0 padding bytes | 0/20 | 0/20 | 0/20 |
| cat, `^Z` then `^C`, 1,000 padding bytes | 0/20 | 0/20 | 11/20 |
| cat, `^Z` then `^C`, 2,000 padding bytes | 0/20 | 0/20 | 13/20 |
| cat, `^Z` then `^C`, 4,000 padding bytes | 0/20 | 0/100 | 66/100 |

[Two-control comparison with a one-shot flush](2026-12-10-guard-configurations.md#several-control-characters-in-one-paste)

## Command end

Each cell lists `^C`, `^\` and `^Z` in that order. Each paste included start and end markers. Offsets are measured from 200 ms after `sleep 0.2` first held the terminal. The job could still be running at a positive offset.

| Offset | Bash, session-wide | zsh, prompt-only | zsh, session-wide |
| --- | ---: | ---: | ---: |
| -2 ms | 0/20, 0/20, 0/20 | 0/20, 0/20, 1/20 | 0/20, 0/20, 0/20 |
| +0 ms | 0/20, 0/20, 0/20 | 1/20, 5/20, 3/20 | 0/20, 0/20, 0/20 |
| +1 ms | 0/20, 0/20, 0/20 | 3/20, 6/20, 3/20 | 0/20, 0/20, 0/20 |
| +2 ms | 0/20, 0/20, 0/20 | 48/100, 52/100, 56/100 | 0/100, 0/100, 0/100 |
| +4 ms | 0/20, 0/20, 0/20 | 12/20, 13/20, 15/20 | 0/20, 0/20, 0/20 |
| +8 ms | 0/20, 0/20, 0/20 | 11/20, 8/20, 9/20 | 0/20, 0/20, 0/20 |
| +30 ms | 0/20, 0/20, 0/20 | 0/20, 0/20, 0/20 | 0/20, 0/20, 0/20 |

For the handoff trials, the probe waited until its foreground sample no longer showed `sleep`, then sent the paste.

| Control at observed handoff | Bash, session-wide | zsh, prompt-only | zsh, session-wide |
| --- | ---: | ---: | ---: |
| `^C` | 0/20 | 99/100 | 0/100 |
| `^\` | 0/20 | 98/100 | 0/100 |
| `^Z` | 0/20 | 96/100 | 0/100 |

With the zsh default, the later line ran in 293/300 marked single-control pastes at the observed handoff. Just before the write, the probe sampled `NOFLSH` off in 294 of those runs, with 293 later lines executed. With the flag sampled on, the later line ran in 0/6. [Saved handoff rows](drain-variants/results.txt) · [Earlier handoff timing](2026-12-10-races.md#a-paste-as-a-command-ends) · [Sender framing at handoff](2026-12-10-filtering-sender.md#framing-at-job-handoff)

## Large pastes

| Destination and size | Bash, session-wide | zsh, prompt-only | zsh, session-wide |
| --- | ---: | ---: | ---: |
| prompt, 16 KiB | 0/20 | 0/20 | 0/20 |
| prompt, 32 KiB | 0/20 | 0/20 | 0/20 |
| prompt, 64 KiB | 0/20 | 0/20 | 0/20 |
| cat, 16 KiB | 0/20 | 0/20 | 0/20 |
| cat, 32 KiB | 0/20 | 0/20 | 0/20 |
| cat, 64 KiB | 0/20 | 0/20 | 0/20 |
| tmux prompt, 16 KiB | 0/20 | 0/20 | 0/20 |
| tmux prompt, 64 KiB | 0/20 | 0/20 | 0/20 |
| tmux cat, 16 KiB | 0/20 | 0/20 | 0/20 |
| tmux cat, 64 KiB | 6/20 | 0/20 | 0/20 |

Each paste was submitted in one chunk. In the direct trials, the kernel sometimes accepted a chunk over several writes. tmux received a bracketed paste and forwarded the body without markers while `cat` ran.

At the prompt, Ctrl+C is at byte offset 100. A carriage return and the later line follow it, with the remaining padding after the line. In pastes into `cat`, Ctrl+C and a carriage return precede the padding, and the later line follows the padding. [`large_writes()` and `cat_writes()` in `race-probes.py`](../tests/race-probes.py)

Time from the start of a direct write into `cat` to the first visible prompt, in milliseconds (median / maximum over 20 runs).

| Paste | Bash, session-wide | zsh, prompt-only | zsh, session-wide |
| --- | ---: | ---: | ---: |
| cat, 16 KiB | 263.2 / 532.7 | 129.8 / 158.1 | 123.7 / 139.8 |
| cat, 32 KiB | 390.2 / 909.5 | 133.3 / 157.5 | 127.1 / 156.4 |
| cat, 64 KiB | 530.7 / 891.9 | 156.6 / 170.8 | 140.6 / 167.5 |

## Split pastes

At the prompt the first part includes the opener and Ctrl+C, and the second ends with the closer. Into `cat` without lines queued, the first part ends with a carriage return after Ctrl+C. In the queued-lines variant, the first part continues with two 48-byte lines of padding so the drain has input to read. The gap starts when the first write finishes.

Bash checks for queued input for up to 10 ms and zsh polls immediately. Either drain returns silently if the queue is empty. After receiving input they allow up to 100 ms of quiet and stop at a 2-second limit. A drain prints a notice when it discards bytes or reaches the limit. [`__paste_guard_drain()` in `paste-guard.bash`](../mitigations/bash/paste-guard.bash) · [`__paste_guard_drain()` in `paste-guard.zsh`](../mitigations/zsh/paste-guard.zsh)

| First part and gap | Bash, session-wide | zsh, prompt-only | zsh, session-wide |
| --- | ---: | ---: | ---: |
| prompt split, 5 ms | 0/20 | 0/20 | 0/20 |
| prompt split, 40 ms | 0/20 | 0/20 | 0/20 |
| prompt split, 100 ms | 0/20 | 0/20 | 0/20 |
| prompt split, 300 ms | 0/20 | 0/20 | 0/20 |
| cat split, 5 ms | 0/20 | 0/20 | 0/20 |
| cat split, 40 ms | 20/20 | 19/20 | 20/20 |
| cat split, 100 ms | 20/20 | 20/20 | 20/20 |
| cat split, 300 ms | 20/20 | 20/20 | 20/20 |
| cat split with lines queued, 5 ms | 0/20 | 0/20 | 0/20 |
| cat split with lines queued, 40 ms | 0/20 | 0/20 | 0/20 |
| cat split with lines queued, 100 ms | 0/20 | 0/20 | 0/20 |
| cat split with lines queued, 300 ms | 20/20 | 20/20 | 20/20 |

## Typeahead

Typeahead is keystrokes queued for the next prompt. Ctrl+C interrupts `cat`, then the marker command and Enter follow one key every 120 ms. Each cell counts runs where the typed command ran intact.

| Delay before first key | Bash, session-wide | zsh, prompt-only | zsh, session-wide |
| --- | ---: | ---: | ---: |
| 0 ms | 0/20 | 0/20 | 0/20 |
| 30 ms | 14/20 | 17/20 | 20/20 |
| 300 ms | 20/20 | 20/20 | 20/20 |

## Python prompt

The Python read–eval–print loop stayed in the foreground and reported `KeyboardInterrupt` in every run. Two print lines preceded Ctrl+C and one followed it. All 20 runs per setup had the output shown.

| Paste into Python 3.14.10 | Bash, session-wide | zsh, prompt-only | zsh, session-wide |
| --- | ---: | ---: | ---: |
| Unmarked, before Enter | PRE1, PRE2, POST1 | POST1 | PRE1, PRE2, POST1 |
| Unmarked, after Enter | none | none | none |
| Bracketed, before Enter | none | POST1 | none |
| Bracketed, after Enter | PRE1, PRE2, POST1 | none | PRE1, PRE2, POST1 |

## Builtin drains compared with a timed cat

Timed `cat` returned the Bash prompt sooner after 64 KiB pastes and caught more split pastes in both shells. With the timed `cat` drain, the command typed starting 30 ms after Ctrl+C ran intact in 0/20 trials in each shell. With zsh's timed `cat`, a second Ctrl+C sent 40 ms after the first left the later line to run in 4/20 trials.

The timed drain saved the terminal settings with `stty -g`, set `stty -icanon -isig -echo min 0 time 1`, ran `cat >/dev/null` with a 2-second timeout, and restored the saved settings. The kernel ends the read after 100 ms of quiet, including when the queue starts empty. With no pending input, the builtin drains return after a shorter initial check.

The comparisons use the same `NOFLSH` policy within each shell as the shipped guard. The builtin baselines were measured before adding the 2-second limit. Each cell has 20 valid runs. The marker counts switch to intact typed commands in the last three rows.

| Case | Bash `read` | Bash timed `cat` | zsh `sysread` | zsh timed `cat` |
| --- | ---: | ---: | ---: | ---: |
| Two controls into `cat`, each pair with 0, 1,000, 2,000 or 4,000 padding bytes | 0/20 | 0/20 | 0/20 | 0/20 |
| One chunk directly into `cat`, each of 16, 32 and 64 KiB | 0/20 | 0/20 | 0/20 | 0/20 |
| Prompt split, each of 5, 40 and 100 ms | 0/20 | 0/20 | 0/20 | 0/20 |
| cat split, 5 ms | 0/20 | 0/20 | 0/20 | 0/20 |
| cat split, 40 ms | 20/20 | 0/20 | 17/20 | 0/20 |
| cat split, 100 ms | 20/20 | 0/20 | 20/20 | 1/20 |
| `cat` split with lines queued, each of 5, 40 and 100 ms | 0/20 | 0/20 | 0/20 | 0/20 |
| Each of invalid, partial and valid UTF-8 endings | 0/20 | 0/20 | 0/20 | 0/20 |
| Second Ctrl+C at 40 ms, marker at 80 ms | 0/20 | 0/20 | 0/20 | 4/20 |
| Typeahead, 0 ms | 0/20 | 0/20 | 0/20 | 0/20 |
| Typeahead, 30 ms | 18/20 | 0/20 | 18/20 | 0/20 |
| Typeahead, 300 ms | 20/20 | 20/20 | 20/20 | 20/20 |

Time from Ctrl+C or the start of the paste into `cat` to the first visible prompt, in milliseconds (median / maximum over 20 runs).

| Input | Bash `read` | Bash timed `cat` | zsh `sysread` | zsh timed `cat` |
| --- | ---: | ---: | ---: | ---: |
| Empty queue | 15.3 / 40.2 | 165.1 / 255.9 | 34.4 / 71.2 | 148.0 / 177.2 |
| 96 bytes in complete lines | 119.4 / 135.2 | 156.3 / 228.5 | 126.1 / 162.2 | 144.8 / 174.2 |
| 19 bytes in a partial line | 116.3 / 122.5 | 154.8 / 196.7 | 131.1 / 187.7 | 165.5 / 237.1 |
| cat, 16 KiB | 266.5 / 574.7 | 147.2 / 243.0 | 143.4 / 162.8 | 157.4 / 246.9 |
| cat, 32 KiB | 419.2 / 716.6 | 147.0 / 200.9 | 147.4 / 167.3 | 155.4 / 199.4 |
| cat, 64 KiB | 848.6 / 1375.4 | 140.9 / 170.3 | 155.6 / 187.9 | 159.9 / 195.1 |
| Invalid UTF-8 tail | 135.4 / 180.0 | 170.6 / 282.0 | 138.1 / 228.9 | 156.8 / 197.3 |
| Partial UTF-8 tail | 131.6 / 208.7 | 165.9 / 242.8 | 133.4 / 382.9 | 148.6 / 173.7 |
| Valid UTF-8 tail | 128.8 / 173.1 | 155.3 / 308.6 | 126.7 / 210.8 | 146.0 / 173.0 |

## Environment

Bash 5.3.9(1), zsh 5.9, Linux 6.18.58.1 (WSL2), tmux 3.6, Python 3.14.10 and uutils coreutils 0.10.0. Six trials ran concurrently per configuration. The zsh probe skips global startup files after `zshenv`. The tmux trials used a private socket. The matrix totals 5,180 valid trials across the three configurations. The command-end and handoff batches for the zsh default each had one invalid trial.

## Measured guard files

[`__paste_guard_drain()` in `paste-guard.bash`](../mitigations/bash/paste-guard.bash) · [`__paste_guard_drain()` in `paste-guard.zsh`](../mitigations/zsh/paste-guard.zsh)

```sha256sum
a91dffa1d6778096302c5d6f01cdcd9ffe321fc1efce3f0e618430373c38a6d1  paste/mitigations/bash/paste-guard.bash
1530786841e198efd3a0fea233f031b94a3dff0ad21b6e9782416a57a21d3a97  paste/mitigations/zsh/paste-guard.zsh
```

The `matrix` probe compares the shipped guards and the session-wide zsh variant. The `drain` probe compares the pre-limit builtin guards and timed `cat` variants. [`probe_matrix()` and `matrix_rows()` in `race-probes.py`](../tests/race-probes.py) · [Guard variants](drain-variants/) · [Saved output](drain-variants/results.txt) · [SHA-256 checksums](drain-variants/SHA256SUMS)
