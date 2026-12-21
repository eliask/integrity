# Preregistered predictions for the deferred-admission experiment

**The first prototype refused 1,403 of 5,130 held pastes that the model said would be delivered. We predict that a kernel which holds such a paste until the line has room instead of refusing it delivers almost all of them, and we have frozen those predictions before anyone builds that kernel.** If they hold, the availability result of [the first experiment](../prototype/README.md) reverses: the prototype's 2,934 literal outcomes in the held grid rise to 4,140, against 3,689 for the best existing sender. The design is a paper prediction until it is measured; nothing here has been run.

## What is frozen, and why

The first experiment [froze its predictions](../prereg/README.md) so that a change in which pastes are accepted could not pass for a finding about how readers interpret them. The same applies here, more strongly: the new kernel accepts cells the old one refused, so the predictions for those cells must exist before the new kernel does.

| File | Content |
| --- | --- |
| [`d2-held.tsv`](d2-held.tsv) | all 5,130 held-delivery cells with the first prototype's outcome, the stand-in's, the best existing sender's, and the prediction D2 |
| [`trials.tsv`](trials.tsv) | every arm, cell and repetition count, and the targeted probes with their predictions |
| [`derive.py`](derive.py) | produces both tables from the first experiment's tables and the harness; rerunning reproduces them byte for byte and prints the counts below |
| [`SHA256SUMS`](SHA256SUMS) | hashes of these files and of the first experiment's tables and harness (the internal design paper's hash is stated below) |

The design paper that holds the prediction rules is not published; it is committed here by its SHA-256 only, `462a130a4917937cc4c704fe9a45603d5d86ffa506fc83ee41d4064aeea46536`. Its rules are restated below, so this note stands without it. The sender policy, judge and deadlines are those of the first experiment's protocol (SHA-256 `efe532a95350e7a38b6b0b8ef6abcf54533f91aca792650f5adaf931c10a2e24`), unchanged. The probe programs and the analysis scripts do not exist yet; they will be added to `SHA256SUMS` before they run.

Letters: L literal, R refused, A altered, I interrupted, U unsafe (a line ran that the user did not submit), S stalled.

## The design in plain words

In canonical mode the kernel edits one line of at most 4,095 bytes before a reader sees it. The first prototype refused a paste that did not fit in the room the queue had left at that moment. The new kernel instead admits it when the length of the line the user has begun plus the paste's length on the wire, including paste-bracket markers, is at most 4,095. It keeps the whole paste outside the queue and inserts it in one pass once the reader has made room, so no prefix is processed early. A paste that cannot fit even in an empty line is still refused. The noncanonical path is untouched. There is no spill storage, no foreground-process check and no operation status for the sender: the sender still makes one request and gets the same answers as before, except that the answer is now "accepted" in cells that used to be "refused".

## The predictions

D2 takes two rules, applied to the first experiment's recorded outcomes:

1. For each of the 1,403 cells the first prototype refused, D2 is the outcome the stand-in (a cheap sender that writes the paste after the reader has changed settings and drained the queue) measured in that cell. Every one of these cells satisfies the new admission rule; the longest paste on the wire is 22 bytes and the longest begun line 90.
2. For every other cell, D2 is the first prototype's own outcome, push behaviour included. In particular the six cells where the stand-in and the prototype differ (a newline paste split by the switch from noncanonical to canonical mode) are predicted as the prototype measured them, U, not as the stand-in did, A. These six, and the other 373 cells where part of the paste was processed before such a switch, are **timing-sensitive**: their predictions assume the new kernel keeps the first prototype's processing schedule.

Outcomes of the 1,403 newly admitted cells:

| Queue condition | Cells | L | A | U | S |
| --- | ---: | ---: | ---: | ---: | ---: |
| full | 551 | 490 | 48 | 8 | 5 |
| 2 bytes free | 551 | 490 | 48 | 8 | 5 |
| 5 bytes free | 109 | 77 | 26 | 6 | 0 |
| 9 bytes free | 83 | 72 | 11 | 0 | 0 |
| 5 bytes free, line begun | 109 | 77 | 26 | 6 | 0 |
| Total | 1,403 | 1,206 | 159 | 28 | 10 |

The 28 unsafe cells are 20 zsh `read` and 8 Python readline cells with a newline in the paste; the 10 stalls are Python `input()` receiving NUL. Of the pasted `^S` cells, 25 where the model predicted a stall are predicted literal.

The whole held grid, with the best existing sender (Linux 6.18) and the first prototype for reference:

| Outcome | Existing sender | First prototype | D2 |
| --- | ---: | ---: | ---: |
| Literal | 3,689 | 2,934 | 4,140 |
| Refused | 0 | 1,403 | 0 |
| Altered | 1,103 | 675 | 834 |
| Interrupted | 26 | 0 | 0 |
| Stalled | 162 | 20 | 30 |
| Unsafe | 150 | 98 | 126 |

Cell by cell against the existing sender, D2 predicts 471 literal gains and 20 literal losses (14 literal to altered, 6 literal to unsafe), and recovery of 862 of the 882 literal deliveries the first prototype refused. The six literal-to-unsafe cells are Python readline, canonical to noncanonical, with LF, CR and `^O`, at zero and two bytes free: the existing sender's stray quote byte happened to protect them, and literal insertion removes it. Over the 3,078 cells that also have a Linux 7.4-rc7 existing-sender column the counts are 267 gains and 10 losses. Excluding the 379 timing-sensitive cells, D2 predicts 3,789 L, 820 A, 116 U and 26 S over 4,751 cells. The ordinary matrix (180 cells) is unchanged: 142 L, 28 A, 5 R, 4 U, 1 S.

Not predicted, because the existing grid does not establish them: guarded delivery, behaviour of a line longer than the kernel's limit, ordinary typing during a long hold, and a flush or hangup racing the release of a held paste. The probes observe the last two and predict nothing.

## What the experiment runs and reports

| Arm | Cells | Trials |
| --- | ---: | ---: |
| Newly admitted cells (the 1,403 above) | 1,403 | 4,209 |
| Split-newline controls (noncanonical path, unchanged; D2 is U) | 6 | 18 |
| Total | 1,409 | 4,227 |

Each cell runs three times on fresh terminals, in randomised blocks, one block per arm and queue level, with the order of (cell, repetition) pairs shuffled by Python's `random.Random` seeded with 20261221. The cell's letter is the majority of three valid trials. Outside that total, the probes in `trials.tsv` check six properties with stated predictions or none: admission at exactly 4,095 and refusal at 4,096, ordering against ordinary input, input flush, hangup, and a reader that never reads (predicted: accepted without blocking, nothing processed, no busy kernel worker), plus the two unpredicted races. For every trial we record, independently, admission, the bytes processed before the reader's gate opens (predicted 0 in the 1,403 cells), the read boundaries and the final reader outcome.

The comparisons reported:

- D2 against the measured outcome over the 1,403 cells, by queue level, reader and outcome. Because D2 there is the stand-in's measurement, this also tests whether the cheap stand-in predicted what holding a paste does.
- The whole-grid composite: the new measurements for the 1,409 cells and the first prototype's for the other 3,721, which are carried, not rerun. This composite is the reversal claim. It assumes the unchanged paths are unchanged; the six controls are the only rerun that tests that.
- Literal gains and losses against the existing sender, with the same-version subset kept apart.
- The 379 timing-sensitive cells reported separately from the 4,751 others.
- The 328 newly admitted cells that are canonical when admitted but noncanonical when room appears (`canonical_at_release` in the table), reported separately. D2 takes their outcome from the stand-in, which writes after the reader has drained the queue, while the held kernel releases the paste as soon as room appears, possibly mid-drain, so these are where the release schedule could matter. Their predictions are not changed.

## When a result disagrees

Each disagreement is put in one of four classes, with the evidence the class needs.

| Class | Evidence needed |
| --- | --- |
| Implementation misses the contract | A trace or an independent conformance test shows the prototype breaks the contract |
| Contract underspecified | Two readings of the contract that both conform give different predictions for the observed history; we name the missing rule and the reading D2 took |
| Stand-in changed a consequential condition | A conforming prototype and a valid trial, with a demonstrated difference in what was admitted, delivered, split or timed that explains the outcome |
| Measurement does not establish the outcome | Missing or contradictory observations, unstable letters, a failed setup, or evidence too thin to separate the other three |

The stopping rules are the first experiment's: kernel warnings, lost accepted bytes, unexpected changes to the ordinary path, resource-limit breaches or systematic trace loss. An unexpected result is not a stop.

## What this does not claim

The cells are a constructed matrix of readers, settings changes, queue levels and pastes, not a sample of real pastes. A delivered paste can still be acted on by the reader as it chooses, which the 28 unsafe cells above show. The predictions say the first experiment's refusals were a property of that prototype's admission rule, not of kernel literal interpretation; they say nothing about the cost of the facility, and the design is a prediction until the measurements are in.
