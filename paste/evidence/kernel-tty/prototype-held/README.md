# Holding a paste until the line has room: what the kernel delivered

**The first prototype refused 1,403 of 5,130 held pastes because a canonical-mode line had no room at that moment. A kernel that admits such a paste and holds it until the reader has made room refused none of them, and every one of the 1,403 ended as [the preregistered prediction](../prereg-deferred/README.md) said. Literal deliveries over the held grid rise from the first prototype's 2,934 to 4,140, against 3,689 for the best existing sender; the first experiment's refusals were a property of that admission rule, not of literal insertion.** All counts below equal the counts frozen before the kernel was built. The 20 pastes the existing sender delivered and this kernel does not are all Python readline cases, and 6 of those end unsafe.

The kernel is a research instrument in a VM ([the variant and its probes](../../../experiments/operation-model/literal-prototype/README.md)); nothing here concerns a production kernel. The cells are a constructed grid of readers, settings changes, queue levels and pastes, not a sample of real pastes, so every count is exact for the grid and carries no interval.

Letters: L literal, R refused, A altered, I interrupted, U unsafe (a line ran that the user did not submit), S stalled. A cell's letter is the majority of its three valid trials on fresh terminals.

## What was run

| Arm | Cells | Trials | Valid |
| --- | ---: | ---: | ---: |
| Newly admitted cells (the first prototype refused them) | 1,403 | 4,209 | 4,209 |
| Split-newline controls (noncanonical path, unchanged) | 6 | 18 | 18 |
| Targeted probes | 8 | 24 | 24 |
| Calibration, existing senders on stock and on this kernel | 156 | 936 | 936 |

No trial was invalid, no replacement was needed, no kernel warning appeared, no trace record was lost and no stop condition was reached. All 1,409 measured cells had three agreeing trials.

## D2 against the measured outcome

D2 is the prediction frozen before the build: for each of the 1,403 cells it is the outcome the stand-in (a sender that writes the paste after the reader has changed settings and drained the queue) measured in that cell. So this table also tests whether the cheap stand-in predicted what holding a paste does. It did, in every cell: 1,403 of 1,403.

| Queue level | Cells | L | A | U | S | D2 and measured agree |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| full | 551 | 490 | 48 | 8 | 5 | 551 |
| 2 bytes free | 551 | 490 | 48 | 8 | 5 | 551 |
| 5 bytes free | 109 | 77 | 26 | 6 | 0 | 109 |
| 9 bytes free | 83 | 72 | 11 | 0 | 0 | 83 |
| 5 bytes free, line begun | 109 | 77 | 26 | 6 | 0 | 109 |
| Total | 1,403 | 1,206 | 159 | 28 | 10 | 1,403 |

By reader, D2 and the measurement agree in every cell of each: `cat` 215 (all L), zsh `read` 215 (195 L, 20 U), bash `read` and `read -s` 215 each (185 L, 30 A), Python `input()` 215 (185 L, 20 A, 10 S), the zsh editor and the bash editor 95 each (80 L, 15 A), `read -e` 95 (75 L, 20 A) and Python readline 43 (6 L, 29 A, 8 U). The 28 unsafe cells are the predicted ones: 20 zsh `read` and 8 Python readline cells where the paste carries a line break. The 10 stalls are Python `input()` receiving a NUL. Of the 67 pasted `^S` cells, 65 are literal and 2 altered, and no accepted `^S` trial had an output stop lasting 100 ms or more (197 none, 4 under 20 ms, which is the zsh editor's own redraw). The 25 of them that the first experiment's model called stalls are literal, as predicted.

The mechanism the prediction rests on held in all 4,209 trials: the first call accepted the whole paste, nothing was refused, no call returned `EAGAIN`, and when the reader's gate opened the paste was still wholly unprocessed in the slave's input queue (pending equal to the paste length, zero bytes processed).

## The 328 cells where the release schedule could matter

For 328 of the 1,403 cells the reader turns canonical mode off before it reads. D2 takes their outcome from the stand-in, which writes after the queue is drained, while the held kernel releases the paste as soon as any room appears, possibly while the reader is still draining. The measured outcome agrees with D2 in 328 of 328 cells (Python readline, `read -e`, and both shell editors), against 1,075 of 1,075 in the cells that stay canonical. In the trace of 983 of the 984 trials the paste was released while canonical mode was already off and the read queue still held more than the begun line, so the release did happen mid-drain; the other trial's sample cannot separate the two orders. The release schedule did not change any outcome.

## The six controls

The six pastes that contain a newline, split by a switch from noncanonical to canonical mode, take a path this kernel does not change (bash `read`, bash `read -s` and Python `input()`, at 5 bytes free with and without a begun line). D2 is U, as the first prototype measured; the stand-in's different letter, A, is the effect the first experiment explained. All six cells are U in all three trials. The calibration agrees: 156 cells (12 from each queue level and sender, drawn by a seeded generator before any trial; the existing senders plain write, EXTPROC and VLNEXT) run on stock and on this kernel gave the same letter and the same repetition counts in all 156.

## The whole held grid

The measured outcomes for the 1,409 cells plus the first prototype's outcomes for the other 3,721, which were not rerun. The combination assumes the unchanged paths stayed unchanged; the six controls and the calibration are the checks on that.

| Outcome | Best existing sender (Linux 6.18) | First prototype | D2 | This kernel |
| --- | ---: | ---: | ---: | ---: |
| Literal | 3,689 | 2,934 | 4,140 | 4,140 |
| Refused | 0 | 1,403 | 0 | 0 |
| Altered | 1,103 | 675 | 834 | 834 |
| Interrupted | 26 | 0 | 0 | 0 |
| Stalled | 162 | 20 | 30 | 30 |
| Unsafe | 150 | 98 | 126 | 126 |

Of the 379 cells where part of the paste is processed before a settings change (the timing-sensitive ones), 351 are literal, 14 altered, 10 unsafe and 4 stalled; the other 4,751 cells are 3,789 L, 820 A, 116 U and 26 S. Both equal the predictions.

### Against the existing sender, cell by cell

| Existing sender was | Cells | Literal here | Altered | Unsafe | Stalled |
| --- | ---: | ---: | ---: | ---: | ---: |
| Literal | 3,689 | 3,669 | 14 | 6 | 0 |
| Altered | 1,103 | 303 | 800 | 0 | 0 |
| Interrupted | 26 | 20 | 6 | 0 | 0 |
| Stalled | 162 | 126 | 6 | 0 | 30 |
| Unsafe | 150 | 22 | 8 | 120 | 0 |

That is 471 literal gains and 20 literal losses, as predicted. Of the 882 cells the first prototype refused that the existing sender delivered literally, this kernel delivers 862. Unsafe cells fall from 150 to 126.

The 20 losses are all Python readline, with the settings change that turns canonical mode off, at the full and two-bytes-free queues. 14 become altered (`^D`, `^R`, `^U`, `^V`, `^W`, DEL and the forged end marker) and 6 unsafe (LF, CR and `^O`). The first experiment traced the three line-break cases to the existing sender's quote byte, which survives to readline and makes it insert the next byte literally; literal insertion sends none. We did not trace the other 14 cells to that cause.

**Same-version subset.** For the 3,078 cells that have a Linux 7.4-rc7 existing-sender column, the comparison is 267 literal gains and 10 literal losses (7 altered, 3 unsafe), again as predicted; unsafe cells fall from 92 to 78. The other cells have only the Linux 6.18 column.

### The six predicted literal-to-unsafe cells

Python readline, canonical mode off, LF, CR and `^O`, at the full and two-bytes-free queues: the existing sender delivers all six literally and this kernel gives U in all six, in all three trials each. Readline returns `: a`, then the shell runs the rest as its own line (`: b` for LF, which exits 0; `b` for CR and `^O`, which exits 127). The existing sender's stray quote byte had protected these cells, and literal insertion removes it.

## Probes

Eight rows on the `cat` reader, three trials each: six with a stated prediction and two without. Every prediction held in all three trials.

| Probe | Predicted | Observed |
| --- | --- | --- |
| Begun line 4,090 plus paste of 5 bytes (4,095) | admitted, nothing processed until the line is read | admitted, 5 bytes pending, read in one piece |
| Begun line 4,091 plus paste of 5 bytes (4,096) | refused at once, no byte published | `ENOSPC`, nothing accepted, queue unchanged |
| Ordinary line before the paste, another after | in order, paste contiguous | in order, contiguous |
| Input flush while the paste is held | discarded whole | discarded; the later line is the only input |
| Hangup while the paste is held | cancelled, storage reclaimed | nothing pending afterwards; the reopened terminal holds nothing of it and passes a later byte |
| Reader never reads for 3 s | accepted without blocking, nothing processed, a second request would block, no busy kernel worker | accepted in under 2 ms, a second request got `EAGAIN`, state unchanged, kernel workers used 2 to 4 ticks of 300 (idle baseline 1) |
| Ordinary typing while the paste is held (no prediction) | | queued behind the paste, read after it, in all three |
| Flush or hangup racing the release (no prediction) | | flush at once after the gate opens, hangup at once, and flush 5 ms after: the reader read none of the paste in each of the three trials |

## Disagreements by class

There is none to classify: the measured letter equals D2 in all 1,409 cells, so the counts are 0 implementation misses, 0 underspecified-contract cases, 0 stand-in changes and 0 cells the measurement does not establish. For the groups of cells that carry the claims, one member of each was read through its trace by hand and the rest checked by a sweep: the six readline cells, a zsh `read` unsafe cell, a Python `input()` NUL stall, a pasted `^S` cell and a release-schedule cell. The sweep covered every trial of the 1,403 cells for the admission rule: ICANON without EXTPROC at admission, the whole paste accepted by the first call, begun line plus paste at most 4,095 bytes, and the state at the gate equal to the paste length and the filler plus the begun line.

## Deviations from the frozen plan

1. **Calibration subset.** The plan names the first campaign's calibration cells without choosing a subset. The 156 cells were chosen by `calibration_subset.py` (seed 20261221, 12 cells per queue-level and sender group, 13 groups) and committed with the analysis script before any trial.
2. **Probe programs.** The plan describes six properties and two unpredicted races but not their programs. They were written after the analysis script was frozen, in `campaign_held.py`, and committed before the campaign. The probe row for a reader that never reads first judged "no busy kernel worker" as at most two ticks over an idle baseline; a pilot showed that bound failed on noise (10 ticks in 2 s in one trial), so the criterion became at most 5% of one CPU over a 3 s window, with the baseline recorded. The release-race row varies the race by repetition (flush at once, hangup at once, flush after 5 ms) because the plan names flush and hangup without separating them.
3. **Pilots.** After the analysis freeze and before the campaign, the driver and probes were exercised on this kernel: 24 probe trials in a first run, deleted by mistake when the pilot directory was cleared, and 270 trials kept apart (180 newly admitted, 9 control, 72 calibration, 9 probe). They are in no count. Pilot changes: how the probe measures the time the first call takes (from the trace's own admission record, not from the start of the trial), the no-progress criterion above, and the race label.
4. **Two guest jobs, chunks of 300,** as in the first campaign; seed 20261221 shuffles each block's (cell, repetition) pairs, one block per arm and queue level.
5. **Detector positive controls not rerun.** The `^S` detector is the first campaign's, whose positive controls passed; this campaign reuses it.
6. **Boot order.** The stock kernel booted first for the calibration, then this kernel for everything else; the rig's lock was held around every guest command and the guest was started with `flock -o`.
7. **Analysis unchanged after the data.** The frozen script's hash still matches the committed one, and no amendment was made. `classify_held.py` was written after the data, so it is not frozen; it holds the sweeps above and, as there was no disagreement, an empty classes file.
8. **One sampling edge.** The release-schedule sweep reads the settings just after the read-queue state in each 5 ms sample, so a settings change that falls between them reads as the old setting; 1 of the 984 trials is affected (a `read -e` trial). Its letter agrees.

## Limits

- One VM, one kernel build, nine readers, 20 synthetic pastes of at most 17 bytes plus a 5,000-byte one that the held grid does not use. The 1,403 cells have wire lengths of at most 22 bytes; a paste near the 4,095 limit was tested only by the boundary probe.
- Every cell's three trials agreed, which shows the readers are deterministic on this VM at this load, not that no timing race exists. The kernel waits for a reader that never reads and never times out; that is a property of this instrument, and the probe shows no CPU cost, not that a deployment could accept an unbounded wait.
- Not tested: guarded delivery (a paste that must not reach a changed foreground process), a line longer than the kernel's limit, ordinary typing during a long hold beyond one observation, and many flushes or hangups racing the release beyond three.
- The whole-grid counts combine measured and carried cells. The carried 3,721 were not rerun; six controls and 156 calibration cells agree with the first campaign, which supports but does not prove that the unchanged paths stayed unchanged.
- Agreement supports the method only over the tested histories (decision 49 of [the first experiment's protocol](../prereg/README.md)).

## Files

- [`cells-held.tsv`](cells-held.tsv): all 5,130 held cells with the existing senders' letters, the first prototype's, D2, the measured letter and its repetitions, the paste's state at the gate and the composite letter.
- Frozen before the trials: [`../prereg-deferred/`](../prereg-deferred/README.md) (predictions, trial list, hashes), `analyse_held.py`, `analyse_held_test.py` and `calibration-held.tsv` in [`literal-prototype/`](../../../experiments/operation-model/literal-prototype/), whose hashes are in [`SHA256SUMS`](../prereg-deferred/SHA256SUMS). `campaign_held.py` and `drive_held.py` run the trials; `classify_held.py` holds the sweeps.
- Raw per-trial rows, traces and the driver logs are under `target/wp3/prototype-held/` and not in git.
