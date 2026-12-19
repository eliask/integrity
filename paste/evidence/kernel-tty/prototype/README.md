# What the literal-input prototype showed

We built a kernel facility that inserts a paste into a terminal's input as data ([the prototype](../../../experiments/operation-model/literal-prototype/README.md), a research instrument in a VM) and ran the campaign that [the preregistration](../prereg/README.md) froze before the prototype existed. The model of literal insertion ("M", [the published column](../literal-cells.tsv)) was wrong about availability and nearly right about readers: the prototype refused 1,403 of the 5,130 held-delivery pastes that M said would be delivered, and when it accepted a paste M named the wrong reader outcome in 83 of 3,902 cells (2.1%), 77 of them pasted `^S` and 6 of them one newline case. The contract-adjusted prediction (D1) was right in every one of the 4,931 cells where it makes a prediction.

What was public before the prototype existed is M: it was on GitHub before any prototype code was written. D1, the trial list, the conformance probes and the analysis script were frozen by hash in commits made before the runs they govern, but they were published together with these results, so their priority rests on this repository's commit history, not on an independent timestamp.

All 31,329 primary trials ran, each cell three times on fresh terminals. Every trial was valid, every cell's three repetitions agreed, and there was no kernel warning, trace loss or stop condition.

## The two central quantities

The cells are a constructed matrix of readers, settings changes, queue levels and pastes, not a random sample of real pastes. Every proportion below is exact for that matrix and carries no interval; how often real pastes fall into each cell is not measured.

Letters: L literal, R refused, A altered, I interrupted, U unsafe (a line ran that the user did not submit), S stalled. A cell is one reader, one settings change, one queue level and one paste; its letter is the majority of its valid trials.

**1. How often the model predicted an operation the prototype refused.** The prototype refuses a paste in canonical mode when it does not fit in the 4,095 bytes the kernel keeps for one line. M has no such limit.

| Matrix | Cells | Prototype refused | M predicted a reader outcome for those | M predicted R |
|---|---:|---:|---:|---:|
| Ordinary (180 reader x paste) | 180 | 5 | 0 (0.0%) | 5 |
| Held delivery (5 queue levels, 1,026 cells each) | 5,130 | 1,403 | 1,403 (27.3%) | 0 |
| Both | 5,310 | 1,408 | 1,403 (26.4%) | 5 |

D1, which applies the capacity rule, predicted all 1,408 refusals and no other (0 missed, 0 spurious). The refusal rate depends on how full the queue is: 551 of 1,026 cells at 0 and 2 bytes free, 109 at 5 free, 83 at 9 free.

**2. How often the model predicted the wrong reader outcome when the paste was accepted.** Over accepted cells only.

| Prediction | Accepted cells compared | Wrong | Rate |
|---|---:|---:|---|
| M, the published model | 3,902 | 83 | 2.1% |
| D1, M adjusted by the contract | 3,523 (D1 makes no prediction in 379 cells) | 0 | 0.0% |
| E, the cheap stand-in (EXTPROC after the change) | 3,727 | 6 | 0.2% |

No disagreement was traced to a defect of the prototype, so no cell is left out of these estimates (exclusion count 0). M's 83 wrong cells are 77 pasted `^S` in a shell editor, `read -e`, or zsh `read` where M predicted a stall and the paste arrived literally, and 6 cells where a newline paste is split by the terminal's mode change (below). E's 6 are the same 6 split newline cells.

## Comparisons

Cells: 5,310 (180 ordinary, 5,130 held). Accepted: 3,902. Genuinely deferred (accepted and at least one byte still waiting when the reader's gate opened): 1,855. Undetermined (D1 makes no prediction): 379. Unresolved (three repetitions with no majority): 0.

| Prediction | Scope | Cells | Agrees with the prototype |
|---|---|---:|---|
| M | all cells | 5,310 | 3,824 (72.0%) |
| M | accepted cells | 3,902 | 3,819 (97.9%) |
| M | deferred cells | 1,855 | 1,772 (95.5%) |
| D1 | determined cells | 4,931 | 4,931 (100%) |
| D1 | determined accepted cells | 3,523 | 3,523 (100%) |
| D1 | determined deferred cells | 1,736 | 1,736 (100%) |
| E | accepted held cells | 3,727 | 3,721 (99.8%) |
| E | deferred cells | 1,855 | 1,849 (99.7%) |
| Composite (D1's refusals, E's content) | all held cells | 5,130 | 5,124 (99.9%) |
| Composite | accepted held cells | 3,727 | 3,721 (99.8%) |

M agrees with the prototype in 373 of the 379 cells D1 leaves undetermined. The ordinary matrix agrees in all 180 cells for M and D1 (142 L, 28 A, 5 R, 4 U, 1 S). Of the 3,727 accepted held cells, the paste had been processed before the reader's gate in 1,872, split by the free room in 1,380 and still wholly waiting in 475; D1 predicted which of the three in every cell (and the other 1,403 were refused).

**Who is right when M and E differ** (3,727 accepted held cells): both right 3,644; M alone right 0; E alone right 77; neither right 6. E alone is right in the 77 `^S` cells because EXTPROC, like the prototype, does not stop output on a pasted `^S`. The two share their origin: M was deduced from the same existing senders E uses, so their agreement elsewhere is not independent evidence. By reader, E alone is right in 25 cells each for `read -e`, the bash editor and the zsh editor and in 2 for zsh `read`; the six cells where neither is right are bash `read`, bash `read -s` and Python `input()`, at two queue levels (5 bytes free, with and without a begun line). The full breakdown by reader, settings change, queue level and split state is in the internal results note.

## Paired against the best existing sender

Each of the 5,130 held cells has an outcome under the best existing sender (the published Linux 6.18 column, [`literal-held.tsv`](../literal-held.tsv)) and one under the prototype. Rows are the best existing sender's outcome, columns the prototype's; the prototype interrupted no cell.

| Best existing sender was | Cells | Prototype literal | Refused | Altered | Stalled | Unsafe |
|---|---:|---:|---:|---:|---:|---:|
| Literal | 3,689 | 2,807 | 882 | 0 | 0 | 0 |
| Altered | 1,103 | 30 | 404 | 669 | 0 | 0 |
| Interrupted | 26 | 10 | 12 | 4 | 0 | 0 |
| Stalled | 162 | 87 | 53 | 2 | 20 | 0 |
| Unsafe | 150 | 0 | 52 | 0 | 0 | 98 |
| All cells | 5,130 | 2,934 | 1,403 | 675 | 20 | 98 |

127 cells that were not literal are literal under the prototype (30 altered, 10 interrupted, 87 stalled), and 882 that were literal are refused. 52 cells that were unsafe are refused, none became literal, and none that were literal became unsafe. Every measured reduction in unsafe outcomes comes from refusing the operation.

### Does the kernel version change the comparison?

The prototype ran on Linux 7.4-rc7. We repeated the comparison using the existing sender’s results on that version for the three queue conditions present in both tables (full, five bytes free, and five free with an unfinished line). We matched [existing sender outcomes](../literal-held.tsv) to [prototype outcomes](cells-held.tsv) by queue, reader, settings change and paste.

The two existing-sender baselines agree in 3,077 of 3,078 matched cells. The one difference was unsafe on Linux 6.18 and interrupted on Linux 7.4-rc7. The prototype refused it.

Against the same-version sender, the prototype gained 76 literal deliveries and refused 463 previously literal pastes. Of 92 unsafe outcomes, 34 became refusals and 58 remained unsafe. No previously literal paste became unsafe. The conclusion about safety holds on this subset. The other queue conditions lack a same-version baseline.

## D1 by the source of its prediction

D1 is right or wrong per cell, but its predictions come from three sources and one abstention, which differ in how much they claim. Held-delivery cells, correct over predicted:

| Source of the prediction | Cells | Right over predicted |
|---|---:|---|
| Copy M, carried forward from earlier measurements | 3,271 | 3,271 of 3,271 |
| Refusal, derived from the contract's admission rule | 1,403 | 1,403 of 1,403 |
| `s-bypass`, the contract plus a reader prediction (a pasted `^S` does not stop output, so the reader gets it literally) | 77 | 77 of 77 |
| Undetermined, deliberate abstention (ICANON off to on with part of the paste already processed) | 379 | none made |

In the 379 abstained cells the prototype measured 351 literal, 14 altered, 10 unsafe and 4 stalled. M was right in 373 and the stand-in in 373; the same six split-newline cells are wrong for both (they predict altered, the prototype was unsafe). So the abstentions hid no disagreement larger than the six cells the contract leaves open. The 180 ordinary cells, which D1 predicts correctly, are not in this table.

These cells share a small number of causal mechanisms (the admission rule, the flow-control bypass and a few reader behaviours repeated across pastes and queue levels) and are not independent. The counts show that D1 held on this matrix; they are not a general accuracy rate for predicting kernel changes.

## Confusion matrices

One matrix per outcome, because refusal, literal fidelity and the unsafe outcomes mean different things. TP: predicted and observed. FP: predicted, not observed. FN: observed, not predicted. TN: neither.

| Prediction (cells) | Outcome | TP | FP | FN | TN |
|---|---|---:|---:|---:|---:|
| M (5,310) | refused | 5 | 0 | 1,403 | 3,902 |
| | literal | 2,999 | 1,181 | 77 | 1,053 |
| | unsafe | 96 | 28 | 6 | 5,180 |
| | interrupted | 0 | 0 | 0 | 5,310 |
| | stalled | 21 | 112 | 0 | 5,177 |
| D1 (4,931 determined) | refused | 1,408 | 0 | 0 | 3,523 |
| | literal | 2,725 | 0 | 0 | 2,206 |
| | unsafe | 92 | 0 | 0 | 4,839 |
| | interrupted | 0 | 0 | 0 | 4,931 |
| | stalled | 17 | 0 | 0 | 4,914 |
| E (3,727 accepted) | refused | 0 | 0 | 0 | 3,727 |
| | literal | 2,934 | 0 | 0 | 793 |
| | unsafe | 92 | 0 | 6 | 3,629 |
| | interrupted | 0 | 0 | 0 | 3,727 |
| | stalled | 20 | 0 | 0 | 3,707 |
| Composite (5,130 held) | refused | 1,403 | 0 | 0 | 3,727 |
| | literal | 2,934 | 0 | 0 | 2,196 |
| | unsafe | 92 | 0 | 6 | 5,032 |
| | interrupted | 0 | 0 | 0 | 5,130 |
| | stalled | 20 | 0 | 0 | 5,110 |

M's literal row shows its two faults: 1,181 cells it called literal were refused, and in 77 it called a stall. No cell in M, D1 or the prototype is interrupted, so that matrix is empty. Every observed stall (21 cells) is Python's `input()` on a pasted NUL, a reader behaviour that D1 and M kept; none is a flow stop.

## The disagreements, by class

Each disagreement is put in one of the preregistered classes ([protocol, decision 34](../prereg/README.md)). A fifth label, *predicted by D1*, is ours (see deviations): it holds the disagreements against M that D1's frozen rules had already predicted and the prototype confirmed, where the prototype conforms and nothing is wrong with D1.

| Prediction | Disagreements | Implementation misses contract | Contract underspecified | Stand-in changed a condition | Measurement does not establish it | Predicted by D1 |
|---|---:|---:|---:|---:|---:|---:|
| M | 1,486 | 0 | 6 | 0 | 0 | 1,480 |
| D1 | 0 | 0 | 0 | 0 | 0 | 0 |
| E | 6 | 0 | 0 | 6 | 0 | 0 |
| Composite | 6 | 0 | 0 | 6 | 0 | 0 |

Three groups, each checked on the trace of every trial in it and then examined by hand in at least one member.

- **Capacity refusals (1,403 cells, M).** In all 4,209 trials the first insertion call returned `ENOSPC`, nothing was accepted, and the wire length (paste plus framing) exceeded 4,095 minus the bytes already in the read queue. A sweep of all 15,930 prototype trials found no case where acceptance disagreed with that rule (8,565 were canonical at admission, 4,224 refused).
- **`^S` (77 accepted cells, M).** M predicted a stall; D1 predicted literal delivery because the contract bypasses flow control. The prototype delivered literally in all 77, with no sustained output stop in any trial. See "The `^S` cases" below.
- **Split newline (6 cells, classified individually).** Bash `read`, bash `read -s` and Python `input()`, ICANON switched from off to on while a newline paste is split (5 bytes free; with and without a begun line). The prototype processes 5 of the 7 bytes before the change; the kernel's existing push of already processed input then commits that prefix as its own piece, the reader takes `: a` at the literal newline and the leftover ` b` runs as a command (U). M and the stand-in predict A. The contract says to keep Linux's push but not whether a pushed prefix holding a literal newline commits, so two conforming readings give different outcomes: the contract is *underspecified* here (D1 correctly made no prediction, X). For the stand-in the cause is different and measured: it writes after the change, so nothing is processed before it and no push boundary exists. A matched replay (the prototype's own insertion after the change, the moment the stand-in writes) gave A in all 18 trials of these six cells, the stand-in's letter; the other four cells of the replay (cat and zsh `read`) gave the same letters as the primary arm (L and U). So the stand-in changed a consequential condition.

The cells classified one by one are those six; the other 1,480 were classified by group with the shared trace evidence above.

## The named cases

**Python's readline (`LF`, `CR`, `^O`, ICANON on to off).** D1 predicted R for all three at 0 and 2 bytes free; the prototype refused all three (3 cells x 2 levels). At 5 free, LF is refused and CR and `^O` fit; at 9 free all three fit; the accepted cells came out U as M said (shell ran the leftover bytes: exit status 127 for CR and `^O`, 0 for LF's `: b`), as did the stand-in. These primary trials test admission, not readline's reading.

The best existing sender delivers all three literally only at the full queue and at 2 bytes free. At 5 free (with or without a begun line) and at 9 free it is unsafe on all three.

| Free room | Best existing sender (LF, CR, `^O`) | Prototype (LF, CR, `^O`) |
|---|---|---|
| 0 (full) | literal, literal, literal | refused, refused, refused |
| 2 | literal, literal, literal | refused, refused, refused |
| 5, with or without a begun line | unsafe, unsafe, unsafe | refused, unsafe, unsafe |
| 9 | unsafe, unsafe, unsafe | unsafe, unsafe, unsafe |

The supplementary arm (defer, then insert once the reader is ready, 3 cells x 3 trials) gave U in all 9, as predicted. The reader's value was `: a` and the shell ran `: b` (LF) or `b` (CR, `^O`). Where the existing VLNEXT sender is literal (full queue and 2 free) the reader's value is `: a`, newline, `: b` or `: a` CR `b`, because its quote byte `^V` survives to readline, which treats it as its own quote and inserts the next byte literally. So a surviving `^V` accounts for the difference there: without it, literal insertion hands readline the same bytes as EXTPROC does and readline acts on them.

**`^S`.** The model predicted 102 stalls on a pasted `^S` across the five queue levels. D1 predicted 25 of those cells refused for lack of room and the other 77 accepted and literal, because the contract does not apply flow control to inserted bytes. The prototype refused the 25 and gave L in all 77.

| Queue level | M predicted S | Refused (capacity) | Accepted | Prototype L |
|---|---:|---:|---:|---:|
| 0 free | 24 | 8 | 16 | 16 |
| 2 free | 24 | 8 | 16 | 16 |
| 5 free | 18 | 3 | 15 | 15 |
| 9 free | 18 | 3 | 15 | 15 |
| 5 free + begun line | 18 | 3 | 15 | 15 |
| Total | 102 | 25 | 77 | 77 |

Evidence that the paste did not stop output: in every accepted `^S` trial (27 ordinary, 609 held prototype, 810 stand-in) a detector sampled whether the slave could accept output every 5 ms. It saw a stop lasting 100 ms or more in none. In 9 prototype trials and 14 stand-in trials, all in the zsh editor, the slave was not writable for under 20 ms (zsh does this for every paste, `^S` or not, so it is zsh's own redraw). The detector can see a genuine stop: in 54 positive-control cells (nine readers in the ordinary setup and at each of five queue levels; an ordinary `^S` then `^Q` through the same setup, 3 trials each) it saw output stop after `^S` and restart after `^Q` in every trial. No `^S` trial stalled. A reader stall that is not a flow stop does occur (Python `input()` on NUL): in all 63 stalled prototype trials and all 90 stalled stand-in trials the output was not stopped.

## Calibration and version provenance

The existing senders (plain write, EXTPROC, VLNEXT with newlines quoted) ran on the stock and the patched 7.4-rc7 kernel in 1,820 cells, three trials each: all 1,820 cells have the same letter, and all 1,820 have identical repetition counts. So the patch changes nothing on the ordinary path that the harness can see. The no-change controls on stock 7.4-rc7 (the best existing sender against M) agree with M in 180 of 180 ordinary cells and 855 of 855 held cells at every queue level, including `fill:4093` and `fill:4086`, whose M comes from Linux 6.18. No difference between kernel versions had to be explained.

## Deviations from the frozen plan

1. **Shuffle seed.** The protocol gives one seed and "randomised blocks". Each block (one arm at one queue level) is shuffled by a fresh `random.Random(20261219)`, so the stock and patched calibration blocks share an order.
2. **Two guest jobs.** Trials ran in chunks of 300, each split round-robin across two parallel shards in one guest (the earlier held campaigns also used two). The shuffled order is kept within each shard.
3. **Detector for `^S` and the positive controls.** The protocol names the evidence but not the instrument: we poll whether the slave is writable (a stopped pty reports no write room), debounced over three 5 ms samples. The positive control also checks that a typed `q` is not echoed while stopped.
4. **Calibration verdict fixed in advance, in the analysis script:** a stop if any cell is unanimous on both kernels with different letters or more than 1% of cells differ. Neither happened.
5. **Trace.** The kernel is frozen and has no trace points, so the three layers of decision 33 are recorded by the controller: admission (every call, its return and offset, the settings and `TIOCGLITERAL` before and after), tty delivery (a 5 ms sampler of `TIOCGLITERAL`, termios flags and output stop, changes only) and reader (value, accepted lines, statuses). Trace loss is counted as dropped records and failed samples: none.
6. **Stand-in kernel.** The protocol does not say which kernel the stand-in runs on. It ran on the patched kernel, in the same boot as the prototype arms; the calibration shows the ordinary path is the same as stock.
7. **Pilots.** After the analysis freeze and before the campaign, 54 positive-control trials on the stock kernel and 81 trials on the prototype (24 ordinary, 24 held, 24 stand-in, 9 supplementary) checked the mechanics. They are in no count and are kept apart under `target/wp3/prototype-pilot/`.
8. **Two amendments to the frozen analysis script, after the data.** (a) The first version counted any moment the slave could not take output as a stop; zsh's editor produces such blips in about one trial in ten for every paste, so a stop now counts only if it lasts 100 ms or is on at the end. (b) The fifth class "predicted by D1" was added because the four classes of decision 34 do not describe a disagreement against M that D1 already predicted. No count of any comparison changed. The hash frozen before the first prototype trial was 155699bb...; it is recorded in the script's header, and the amended file's hash replaces it in `SHA256SUMS`.
9. **Classification script written after the data**, so not frozen; it checks the trace of every trial in a group before assigning the class.
10. **Matched replay arm** (30 trials, not in any count): the prototype's insertion after the change, for the 10 icanon-on newline cells at the two split levels.
11. **A lost record, repaired by a re-run.** The stand-in arm's first run did not store whether the reader changed settings or cleared EXTPROC during the wait (a capture bug in the new sender). A second repetition of all 5,130 stand-in cells recorded them. All 5,130 trials were valid and gave the main arm's cell letter. The reader changed the settings during the wait in 210 trials (Python's readline 90, line readers whose paste ended the line early 120), cleared EXTPROC itself in 150 (Python's readline 90, zsh `read` and bash `read -s` 60), and left EXTPROC set at the end in 60 (bash `read` and Python `input()` after a newline paste, the leak the earlier campaign had found). This re-run is not part of any count in this README.
12. **Mechanics never triggered:** no setup was invalid, no watchdog fired, no replacement trial was needed, no `EAGAIN` was returned and no sender deadline expired. Twelve ordinary-matrix trials (the 5,000-byte paste to the raw readers) used a short write, continued from the exact offset.

## Limits

- One VM, one kernel build, nine readers (five line readers and four editors), 20 synthetic pastes of at most 17 bytes plus one of 5,000. The held matrix is about the boundary between a paste and a full queue; longer pastes were not tried there.
- Every cell's three repetitions agreed (and in the re-run too). That shows the readers are deterministic on this VM at this load, not that no timing race exists. The stand-in changes timing on purpose, and agreement with the prototype does not show deferred and post-change processing are equivalent in general.
- M and E share an origin, so their agreement with each other is weak evidence; D1's agreement with the prototype is the test of the contract, with refusal rules checked by a separate sweep.
- The prototype has no lockdep or KASAN build and no kernel trace points. Its contract was checked by 92 probes and by the admission sweep of 15,930 trials, not by a second implementation.
- Six cells are the only place the prototype and the stand-in disagree, and the contract does not say which reading is right there. They concern one reader family and one transition.
- Agreement supports the method only over the tested histories ([decision 49](../prereg/README.md)).

## Files

- [`cells-ordinary.tsv`](cells-ordinary.tsv): 180 rows, reader and paste. [`cells-held.tsv`](cells-held.tsv): 5,130 rows, queue level, reader, settings change, paste.
- Columns: `M`, `D1` (the frozen predictions), `prototype` (cell letter, or `?` and a reason if unresolved), `prototype_reps` (valid trials per letter, for example `L3`), `paste_state` (processed, split or held at the gate, observed), `standin` and `standin_reps`, `class_M`, `class_D1`, `class_standin` (empty where the prediction agrees) and `note`.
- Raw per-trial rows, traces and the replay are under `target/wp3/prototype/` and not in git. The scripts are in [`literal-prototype/`](../../../experiments/operation-model/literal-prototype/): `campaign.py` and `drive.py` run it, `analyse.py` (frozen, amended twice) and `classify.py` analyse it.
