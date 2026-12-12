# Holding a paste for the foreground job

Use line-by-line paste delivery as a Linux-only mitigation if exposure to a partly read line is acceptable. Only the version with both `/proc` checks stopped every later line in the measured full-line exit cases. The remainder of a partly read line still reached the shell, and no macOS equivalent to the `/proc` checks was found.

When `head -n1` reads its line and exits, Bash should wait for fresh input. To keep the rest of the paste out of Bash, the terminal or multiplexer holds it in memory, sends one line at a time, and waits for evidence of a read before sending again. It checks the pseudoterminal’s foreground process group before each write and drops the unsent lines if the group changes or the wait times out. [Delivery in `Broker.paste` in `broker.py`](recipient-bound/scripts/broker.py)

## What reached the next reader

Each cell gives attempts with the stated outcome out of total attempts, Bash then zsh. The exit and sleep cases used three-line unmarked pastes and counted a line only when its marker command produced output at the returning shell. The two readers that stayed read 20 lines, with bracketed-paste markers around the raw reader’s input. The trials used Bash 5.3 and zsh 5.9 on Linux 6.18.58.1 under WSL2, with a 0.5 s wait limit.

`plain` sends the entire paste. `gated` waits for the readable-byte count to rise and return to zero, or assumes a fast read if it stays at zero for 0.5 ms. `+5ms` and `+20ms` add a wait before the next write. `+parked` also uses `/proc` to check for a process in the group blocked in a read or poll wait. `+proc` keeps that check and replaces the 0.5 ms assumption with evidence that a group member’s voluntary context-switch count rose and the group is waiting again.

| Outcome | plain | gated | gated+5ms | gated+20ms | gated+parked | gated+proc |
| --- | --- | --- | --- | --- | --- | --- |
| After `head -n1`, line 2 or 3 ran | 20/20 · 20/20 | 35/80 · 27/80 | 5/80 · 6/80 | 1/80 · 0/80 | 0/80 · 1/80 | 0/80 · 0/80 |
| After Bash `read` then exit, line 2 or 3 ran | 20/20 · 20/20 | 21/80 · 21/80 | 4/80 · 3/80 | 0/80 · 0/80 | 1/80 · 0/80 | 0/80 · 0/80 |
| After `sleep 0.3`, line 1 ran | 20/20 · 20/20 | 9/20 · 7/20 | 12/20 · 9/20 | 15/20 · 13/20 | 0/20 · 0/20 | 0/20 · 0/20 |
| After `sleep 0.3`, line 2 or 3 ran | 20/20 · 20/20 | 0/20 · 2/20 | 0/20 · 1/20 | 1/20 · 1/20 | 0/20 · 0/20 | 0/20 · 0/20 |
| After `sleep 1.2`, any line ran | 20/20 · 20/20 | 0/20 · 0/20 | 0/20 · 0/20 | 0/20 · 0/20 | 0/20 · 0/20 | 0/20 · 0/20 |
| After Bash `read -n1` then exit, the rest of line 1 ran | 20/20 · 20/20 | 15/20 · 7/20 | 11/20 · 12/20 | 11/20 · 9/20 | 13/20 · 10/20 | 13/20 · 12/20 |
| After Bash `read -n1` then exit, line 2 or 3 ran | 20/20 · 20/20 | 0/20 · 0/20 | 0/20 · 0/20 | 0/20 · 0/20 | 0/20 · 0/20 | 0/20 · 0/20 |
| Raw-mode reader got all bytes in order | 20/20 · 20/20 | 20/20 · 20/20 | 20/20 · 20/20 | 20/20 · 20/20 | 20/20 · 20/20 | 20/20 · 20/20 |
| `cat` got all bytes in order | 20/20 · 20/20 | 20/20 · 20/20 | 20/20 · 20/20 | 20/20 · 20/20 | 20/20 · 20/20 | 20/20 · 20/20 |

`gated+proc` leaked a later line in 0/320 full-line exit attempts. The 20 ms wait still leaked in 1/320. After a write to `head -n1`, the shell took up to 20 ms in Bash and 62 ms in zsh to regain the foreground, in 100 attempts per shell. [Initial trials](recipient-bound/results/trials.jsonl) · [Additional exit trials](recipient-bound/results/trials-exit-race-60.jsonl) · [Handoff timings](recipient-bound/results/exit-window.jsonl) · [Table generator `main` in `make_tables.py`](recipient-bound/scripts/make_tables.py)

## Throughput

For 60-byte lines plus newline, the `gated+proc` median was 0.13–0.20 s for 100 lines across the four readers. At 1,000 lines it took 1.15 s for a raw reader, 1.74 s for `cat`, 1.09 s at a bracketed Bash prompt and 2.33 s at a bracketed zsh prompt. Plain writes measured 0.005 s, 0.050 s, 0.633 s and 1.105 s in the same order. Gating with a 5 ms wait took 6.2–7.6 s for 1,000 lines. These are medians of five attempts per reader and mode on the loaded Linux host. The timer ended when the write loop finished and the slave reported zero readable bytes, so a plain write could finish timing before all bytes arrived. [Throughput rows](recipient-bound/results/throughput.jsonl) · [Timing in `one` in `throughput.py`](recipient-bound/scripts/throughput.py)

## What the PTY exposes

On Linux, use `tcgetpgrp` on the master file descriptor to track the foreground group. Open the slave by path and query `FIONREAD` there for the reader’s available bytes. Canonical mode, which delivers input by line, counts only completed lines. The master’s `FIONREAD` counts the opposite direction and `TIOCOUTQ` reported zero on both ends. Bytes can still be on the way to the slave’s input processor when the count is zero. In 5,000 writes per mode, the longest observed wait for a positive count was 4.05 ms in canonical mode and 1.10 ms in raw mode. [Linux kernel probe rows](recipient-bound/results/kernel-probe.jsonl)

Flush with `tcflush(slave_fd, TCIFLUSH)`. In both modes it cleared readable input and bytes still on the way, including when the master had accepted 19,712 bytes. `TCIFLUSH` on the master left the slave’s readable input queued. [Flush trials in `flush_probe` in `kernel_probe.py`](recipient-bound/scripts/kernel_probe.py) · [Linux kernel probe rows](recipient-bound/results/kernel-probe.jsonl)

## macOS as read from source

With the slave open, both ends share a tty. The master reports the foreground group through `TIOCGPGRP`. `FIONREAD` reports the shared tty’s readable input, and `TIOCFLUSH` with `FREAD` clears its input queues from either end. The master’s write feeds bytes into terminal input processing synchronously. [Apple XNU `ptyioctl` and `ptcwrite`][xnu-pty] · [Apple XNU `ttioctl_locked`, `ttnread` and `ttyflush`][xnu-tty]

## What remains exposed

- The next job can read the queued remainder of a line before the writer flushes it. The foreground check and the write are separate operations, and a poll wait or context switch can come from work unrelated to terminal input.
- Another reader in the same process group, including a replacement program after `exec`, can inherit the paste. An empty queue also gives the writer no indication of whether the reader applied the text.
- `TCIFLUSH` clears unread keystrokes as well as paste bytes. Hold fresh keys at the writer while the paste is active. If waiting times out, tell the user what was dropped. Bracketed paste still depends on the writer tracking the recipient’s current mode. [Stale mode and interleaving](../docs/model.md#framing-handoff-and-queues)

## Broker used for these results

The published trials used the checksummed broker, which could miss a bracketed-paste mode change split across PTY reads. All 2,880 delivery records show the expected mode at paste time, enabled in the 240 raw-reader trials and disabled in the other 2,640. The records omit the PTY read boundaries and startup mode, and the throughput and handoff timing rows omit the mode. They cannot establish whether the broker missed any toggle. Use the corrected broker for new runs. [Recorded broker](recipient-bound/scripts/broker.py) · [Initial trials](recipient-bound/results/trials.jsonl) · [Additional exit trials](recipient-bound/results/trials-exit-race-60.jsonl) · [Corrected broker](../experiments/recipient-bound/broker.py)

## Rerun the Bash `head -n1` case

From the repository root on Linux, use Bash, uv and local Python 3.13 or newer. The summary should show 20 attempts, zero later lines and zero errors, with each paste stopped by the foreground group change. A read-wait timeout means the probe failed to establish that the job was ready. [Trial in `trial` in `run_trials.py`](recipient-bound/scripts/run_trials.py) · [Evidence checksums](recipient-bound/SHA256SUMS)

```bash
(
    set -e
    mkdir -p target
    scratch=$(mktemp -d "$PWD/target/recipient-bound.XXXXXX")
    trap 'rm -rf -- "$scratch"' EXIT
    export TMPDIR="$scratch"
    cp -R paste/evidence/recipient-bound/scripts "$scratch/scripts"
    scripts="$scratch/scripts"
    cp paste/experiments/recipient-bound/broker.py "$scripts/broker.py"
    run_python=(uv run --offline --no-cache --no-project --python '>=3.13' python -I -B)
    "${run_python[@]}" "$scripts/run_trials.py" --shells bash --cases head-n1 \
        --modes gated+proc --runs 20 --jobs 4 --out "$scratch/trials.jsonl"
    "${run_python[@]}" "$scripts/summarize.py" "$scratch/trials.jsonl"
)
```

[xnu-pty]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/tty_dev.c
[xnu-tty]: https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/tty.c
