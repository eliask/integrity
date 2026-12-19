# Preregistered predictions for the literal-input prototype

We will build a kernel facility that inserts a paste into a terminal's input as data, in a VM, and use it as a measuring instrument. Its purpose is to test whether [the model of literal insertion](../../../../docs/what-the-kernel-could-do.md) predicted its outcomes correctly. The model's column was deduced from other senders, so a prototype can show it wrong in two ways: by refusing pastes the model said would be delivered, and by delivering them to a reader that does something other than the model said. This directory fixes the predictions, the trials and the harness before any prototype exists, so that no later change in which pastes are accepted can pass for a finding about how readers interpret them.

## What is frozen

| File | Content |
| --- | --- |
| [`d1-ordinary.tsv`](d1-ordinary.tsv) | 180 cells: nine readers by 20 pastes, each with the model's letter (M) and the adjusted prediction (D1) |
| [`d1-held.tsv`](d1-held.tsv) | 5,130 held-delivery cells (five queue levels, 54 reader and settings-change pairs, 19 pastes), with M, D1, and the admission inputs behind D1 |
| [`trials.tsv`](trials.tsv) | every arm, cell and repetition count, including calibration runs and positive controls |
| [`derive.py`](derive.py) | produces the three tables from the published model columns and the harness; rerunning reproduces them byte for byte |
| [`SHA256SUMS`](SHA256SUMS) | hashes of the above, of the published model columns ([`literal-cells.tsv`](../literal-cells.tsv), [`literal-held.tsv`](../literal-held.tsv)) and of the harness ([`literal.py`](../../../experiments/operation-model/literal.py), [`held.py`](../../../experiments/operation-model/held.py)) |

The full protocol, with its deadlines, stop rules and analysis procedure, is a separate document committed here by its SHA-256, `efe532a95350e7a38b6b0b8ef6abcf54533f91aca792650f5adaf931c10a2e24`, so it cannot change unnoticed. Frozen later and before the prototype runs: the conformance probes and the analysis scripts. They do not exist yet and will be added to `SHA256SUMS` when they do. The model's columns M are never edited; D1 is a second column beside them.

Letters in every table: L literal, R refused, A altered, I interrupted, U unsafe (a line ran that the user did not submit), S stalled, X undetermined.

## What is measured

Two quantities, kept apart:

1. **How often the model predicted an operation the contract would refuse.** The model's column has no room limit, so it predicts a reader outcome in cells where the contract refuses the paste. D1 predicts 1,403 such refusals in 5,130 held cells and 5 in 180 ordinary cells (the model already had those 5).
2. **How often the model predicted the wrong reader outcome when the operation was accepted.** This is the test of the model proper. It is counted only over cells the prototype accepts.

The contract is the one the kernel page states: bytes the user pasted arrive as data, whatever the settings, with no framing and no state kept for the reader. A refusal is a result in its own right, not a failure to measure.

## How D1 is computed

D1 starts from M and changes it by three rules, applied in this order.

1. **Refusal.** A paste admitted while the terminal is in canonical mode (the kernel edits one line of at most 4,095 bytes before the reader sees it) is accepted only if its length on the wire, including paste-bracket markers, fits in the room the line has left: 4,095 minus the bytes already queued, whether complete lines or the line the user has begun. Otherwise it is refused at once with a no-space error, and D1 is R. The sender does not retry or fall back.
2. **Flow control.** Where M says S for a pasted `^S` that is accepted, D1 says L. The contract skips flow control for inserted bytes, so the terminal does not stop output. This is a working prediction about the reader, not a consequence of the contract.
3. **Undetermined.** Where the reader switches from noncanonical to canonical mode while part or all of an accepted paste has already been processed, D1 is X. The kernel's existing push of already processed input creates a boundary the no-change control does not have, and the contract does not say how the reader then sees the split paste.

Every other cell copies M. In noncanonical mode the kernel accepts the whole paste even when the read queue is full; the part that does not fit waits and is processed once the reader frees room.

The inputs come from the harness code, not from prose: which pairs are canonical when the sender looks (29 of 54), which readers get paste-bracket markers (three, each adding 12 bytes), each paste's length (4 for the text, 7 with a newline, 10 with the forged end marker, 5 for each of the other 16), and the room each queue level leaves.

| Queue level | Free bytes | Refused | Accepted | Accepted with bytes still waiting | Undetermined (X) |
| --- | ---: | ---: | ---: | ---: | ---: |
| full queue | 0 | 551 | 475 | 475 | 0 |
| `fill:4093` | 2 | 551 | 475 | 475 | 94 |
| `fill:4090` | 5 | 109 | 917 | 305 | 95 |
| `fill:4086` | 9 | 83 | 943 | 295 | 95 |
| `fill:4000+typed:90` | 5 | 109 | 917 | 305 | 95 |
| Total | | 1,403 | 3,727 | | 379 |

At the full queue nothing has been processed when the setting changes, so no cell is undetermined. Of the 24 cells where the model stalls on a pasted `^S` at the full queue and at two free bytes, 8 become refusals and 16 are accepted; at five and nine free bytes, 3 of 18 become refusals and 15 are accepted. The ordinary matrix keeps all 180 of the model's letters: 142 L, 5 R (the 5,000-byte paste to the five canonical readers), 28 A, 4 U and 1 S. The Python readline unsafe predictions and the Python `input()` stall on NUL stay as they were: inserting bytes as data does not settle them.

## The contract in plain words

- The facility is a request on a pseudo-terminal master only. It returns how many bytes it accepted, copies the bytes into kernel memory before committing anything, and accepts nothing if the copy faults. A request is at most 8,192 bytes.
- In canonical mode acceptance is all or nothing, by the room rule above. In noncanonical mode it may accept a prefix, at most 4,095 bytes, and the sender continues from the offset. At most one insertion is outstanding per terminal.
- Inserted bytes are stored once, exactly as sent. They are not edited, converted, echoed, quoted, or treated as signals, flow control or literal-next. Newline, carriage return, end-of-file and NUL are data and end no line; the user's own Enter ends it. Inserting neither consumes nor sets a pending literal-next.
- A paste is designated literal when it is admitted. A later change of settings cannot make an accepted byte ordinary input. What changes is how the reader sees it, which follows the mode in force when the bytes reach the read queue.
- A flush discards queued data and waiting suffixes. A hangup cancels pending work. Changing the line discipline while an insertion waits fails.

## Sender policy and judging

Refuse once, never retry a capacity refusal. Retry a would-block result and continue a short write from its exact offset, never resending accepted bytes. A refusal after a positive prefix is recorded as incomplete delivery, not as R. The framing is the published one: markers for bash `read -e`, the bash editor and ZLE, none for Python readline or the five line readers. Judging is [`literal.py`](../../../experiments/operation-model/literal.py)'s `judge`, unchanged. The gate, the filler and the begun line come from [`held.py`](../../../experiments/operation-model/held.py).

Each cell runs three times on fresh terminals, in randomised blocks: a block is one arm at one queue level, and within it the order of (cell, repetition) pairs is shuffled by Python's `random.Random` seeded with 20261219. The cell's letter is the majority of three valid trials; three different letters make the cell unresolved. An invalid setup gets one replacement and both records are kept. Valid disagreements are not repeated until they go away.

## The cheap stand-in

Setting EXTPROC for the one paste is the cheapest sender that already exists. The stand-in arm repeats every held history with it, but sends the paste after the settings change has happened and the filler has been read, so the change cannot reach the paste. It sets EXTPROC on the settings then in force, writes the same bytes, waits for processing and clears only the bit it set. It deliberately changes when the paste is processed. Its agreement with the prototype, over cells the prototype accepts, shows whether the cheap sender predicts how readers interpret a literal paste. It would not show that deferred processing is equivalent.

The comparisons: M against the prototype in all cells; D1 against the prototype in all determined cells; the stand-in against the prototype in accepted cells; and a composite that takes D1's refusals and the stand-in's content against all cells. We report cells where M alone, the stand-in alone, both or neither is right, by reader, change, queue level and whether the paste was split.

## When a result disagrees

Each disagreement is put in one of four classes, with the evidence the class needs.

| Class | Evidence needed |
| --- | --- |
| Implementation misses the contract | A trace or an independent conformance test shows the prototype breaks the contract |
| Contract underspecified | Two readings of the contract that both conform give different predictions for the observed history; we name the missing rule and the reading D1 took |
| Stand-in changed a consequential condition | A conforming prototype and a valid trial, with a demonstrated difference in what was admitted, delivered, split or timed that explains the outcome |
| Measurement does not establish the outcome | Missing or contradictory observations, unstable letters, a failed setup, or evidence too thin to separate the other three |

An observation explained by an implementation defect is still reported as a mismatch; it is left out of the accuracy estimate against a conforming implementation, and the exclusion count is shown. A reproducible disagreement in an accepted, conforming, adequately observed trial shows the model is not equivalent to the prototype for that history. A refusal mismatch shows the unconditional estimate was wrong and says nothing about readers. We do not stop for an unexpected result. We stop for kernel warnings, lost accepted bytes, unexpected changes to the ordinary path, resource-limit breaches or systematic trace loss.

## Trial list

[`trials.tsv`](trials.tsv) has one row per cell per arm with its repetition count.

| Arm | Cells | Trials |
| --- | ---: | ---: |
| Prototype, ordinary matrix | 180 | 540 |
| Prototype, held delivery, five queue levels | 5,130 | 15,390 |
| Stand-in (EXTPROC after the change), five queue levels | 5,130 | 15,390 |
| Supplementary: Python readline at the full queue with a sender that waits for the reader and inserts once | 3 | 9 |
| Total | 10,443 | 31,329 |

The supplementary arm takes the three pastes (newline, carriage return, `^O`) whose full-queue cells D1 refuses, defers the insertion until the reader is ready, and predicts U for each, as the model does. It tests whether a surviving literal-next byte explains why the existing sender's bytes differ from the user's. It is not counted as held delivery.

Outside that total, before the campaign: matched calibration runs of the existing senders on a stock and a patched kernel (1,820 cells and 5,460 trials each), which must agree, and positive controls (54 cells, 162 trials) in which an ordinary `^S` and `^Q` must stop and restart output in each reader's setup, so a missing stall can be told from a detector that cannot see one. For every accepted `^S` trial we require evidence that the paste did not stop output; if the reader stalls anyway, the reader's own behaviour is examined before the contract is blamed.

Held levels use Linux 6.18 for `fill:4093` and `fill:4086` and 7.4-rc7 for the other three; where the published model rows exist for both, they agree cell for cell. Contemporary controls on the prototype's base kernel come before any cross-version difference is attributed to the stand-in.
