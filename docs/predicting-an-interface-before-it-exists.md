# Predicting an interface before it exists

Estimating an unbuilt interface by measuring a similar existing condition predicted well what programs would do with accepted input and badly which input would be accepted. We froze predictions, built the interface and compared: the substitution model named the wrong outcome in 83 of 3,902 accepted cells, but the interface refused 1,403 of 5,130 held-delivery cells the model had called deliverable. Model admission separately from execution, and state what a stand-in assumes about the history of the input, not only its final bytes.

## What we had to predict

Should Linux let a terminal insert a paste into a program's input as plain data, whatever the terminal's settings (literal insertion)? Building that is expensive and permanent, so we wanted a number first. Some terms. The **tty** is the kernel's terminal device. It may interpret what is written to it: Ctrl+C becomes an interrupt, and in **canonical mode** it edits one line (at most 4,095 bytes) before the program that reads the terminal, the **reader**, sees anything; in noncanonical mode the reader gets bytes as they arrive and does its own editing. A terminal pastes by writing bytes to one end of a pseudo-terminal pair, and the reader takes them from the other. Existing senders approximate literal delivery with **VLNEXT** (normally Ctrl+V, which makes the next byte data) or **EXTPROC** ("external processing", a flag that tells the tty a program outside it does the input processing, so control bytes arrive as data).

A **cell** is one reader, one settings change, one state of the input queue and one paste; there are 5,310, 180 in the ordinary matrix and 5,130 in the held matrix, where the paste waits in a nearly full queue and the reader changes its settings before reading. Nine real readers, 20 synthetic pastes in the ordinary matrix and 19 in the held one. [The kernel page](what-the-kernel-could-do.md#literal-input) has the result in context; this page keeps the method.

## The setup

Four things, fixed in this order.

1. **A model by substitution (M).** We could not measure the unbuilt facility, so we substituted a measured condition: what the best existing sender delivered in each cell. M was published before any kernel code existed.
2. **A contract-adjusted prediction (D1).** A substitute carries none of the new interface's promises or refusals. We wrote the contract: the bytes arrive as data, with no framing and no state kept for the reader, and a paste into canonical mode that does not fit the line's remaining room is refused at once. D1 starts from M and changes it by three rules: refuse what the contract refuses; change the one reader prediction the contract settles (a pasted `^S`, which normally pauses output, does not); abstain where the contract does not say. D1, the trial list and the analysis were frozen by hash before the implementation existed.
3. **A cheap stand-in.** Setting EXTPROC for the one paste is the cheapest sender that exists. We ran it on every cell, written after the settings change so the change could not reach the paste. It deliberately changes when processing happens, and the plan said its agreement would not show that deferred processing is equivalent.
4. **A blinded build, checked by probes frozen first.** The kernel change was written to the contract and to conformance probes frozen before any kernel code. The implementer was told not to read the predictions; they sat in the same repository, so this blinding rests on that instruction, not on enforced separation. 92 probes pass. Then every cell ran three times on fresh terminals, 31,329 trials.

The plan also said how a disagreement would be classified, before there was one (below).

## What happened

- **M was nearly right about readers and wrong about admission.** Where the facility accepted a paste, M named the wrong reader outcome in 83 of 3,902 cells: 77 pasted `^S`, where M said output would stall and it arrived literally, and 6 split newlines. The facility refused 1,403 of 5,130 held cells, and M had predicted a reader outcome for every one. M had no room limit.
- **D1 was right wherever it predicted, and abstained where the contract was silent.** It was wrong in 0 of 3,523 accepted cells where it predicted, and it made no prediction in 379.
- **The stand-in matched except where it moved the time of processing.** It was wrong in 6 of 3,727 accepted held cells, the same six where the contract was silent. Its other outcomes agreed.
- **Every reduction in unsafe outcomes came from refusal.** "Unsafe" means a line ran that the user did not submit. Compared with the best existing sender, the facility was literal in 127 cells where that sender was not and refused 882 where it had been literal. Of the cells that were unsafe under the existing sender, 52 became refusals, none became literal, and none that were literal became unsafe.

[Results](../paste/evidence/kernel-tty/prototype/README.md) · [predictions](../paste/evidence/kernel-tty/prereg/README.md)

## Four kinds of disagreement, four remedies

Before the run we fixed four classes, each with the evidence it needs, because they call for different work.

| Class | Shown by | Remedy |
| --- | --- | --- |
| The build misses the contract | A trace or an independent test shows the build breaks it | Fix the build |
| The contract is underspecified | Two readings that both conform give different predictions | Decide the missing rule |
| The stand-in changed a consequential condition | A conforming build and a demonstrated difference in what was admitted, delivered, split or timed | Replace the stand-in, or measure the condition it changed |
| The measurement does not establish the outcome | Missing, contradictory or unstable observations | Measure better |

Here nothing fell in the first or fourth class, and six cells fell in the second and third. In them, bash `read`, bash `read -s` and Python `input()` switch from noncanonical to canonical mode while a newline paste is half processed. The kernel's existing push of already processed input commits that prefix as its own piece; the reader takes it at the literal newline, and the leftover bytes run as a command. The contract keeps the push but does not say whether a pushed prefix holding a literal newline commits. Both readings conform and give different outcomes, so D1 abstained. The stand-in writes after the change, nothing is processed before it, and no boundary forms; replaying the facility's own insertion at the stand-in's moment gave the stand-in's answer in every trial.

More trials of those six cells would return the same letters. What they need is a decision about what the contract should require, which no measurement supplies. Filing the same cells under "needs more data" would have sent the effort to the wrong place.

## Rules a reader can apply

1. **Model admission separately from execution.** Ask five things: is this request eligible at all, is it admissible now, what happens to it once admitted, what happens on refusal, and does the intended consequence eventually happen. Our model answered the third and assumed the others. A refused paste is safe, but the copied text still does not arrive.
2. **State the equivalence a stand-in assumes, at the transitions that matter.** The stand-in assumed that writing the paste after a settings change gives the reader what insertion before it would. That holds for final bytes and fails at a mode switch, because the same bytes need not produce the same history. Python's line editor shows it from the other side: the existing sender's quote byte survived to the editor, which honoured it as its own, so a newline looked literal there, while the facility's bare newline was acted on.
3. **Freeze predictions, contract and probes before building, and keep the implementer blind to the predictions.** Once code exists, which inputs get accepted is up to the builder. A later change there could pass for a finding about readers. Freezing separates the two.
4. **Treat abstention as an output.** Keep "the contract cannot decide" apart from "the implementation is unknown", because they call for different work: a contract decision, or a measurement. Of the 379 cells where D1 abstained, M and the stand-in were each right in 373; the six they missed are the contract's open question, so the abstentions marked it instead of hiding it.
5. **Report coverage separately from accuracy, with accuracy by source of prediction.** Abstaining on hard cases can buy perfect accuracy on the rest. D1 was right in all 4,931 cells where it predicted, but among the held cells 3,271 of its 4,751 predictions copied M. The claims that risked something were 1,403 of 1,403 refusals derived from the admission rule and 77 of 77 flow-control bypasses; the table by source shows both.
6. **When a reversal trigger stated in advance fires, reconsider; do not explain it away.** A decision not to build had named the observation that would reopen it, and that observation arrived in a constructed case. We recorded that the trigger had fired and reconsidered, instead of arguing that it did not count. The facility was deferred again; a separate question about the model's assumptions later led to building the instrument.

## Limits

- The cells are a constructed matrix, so every proportion is exact for it and says nothing about how often real pastes fall into each cell.
- The cells share a few mechanisms (the admission rule, the flow-control bypass, a few reader behaviours repeated across pastes and queue levels), so they are not independent. "Right in all of them" is not an accuracy rate for predicting kernel changes.
- Only M was public before the build. D1, the probes and the analysis were frozen by hash in earlier commits but published together with the results, so their priority rests on this repository's history, not on an independent timestamp.
- M and the stand-in were derived from the same existing senders, so their agreement is weak evidence.
- Deviations from the plan: the analysis script was amended twice after the data, to count a stop in output only when it lasted 100 ms and to add a label for disagreements that D1 had already predicted, and no comparison changed. The classification script was written after the data. The stand-in arm's first run lost a record and was repeated. The shuffle seed was shared across calibration blocks, and trials ran as two parallel jobs in one guest. The facility was built and tested without a lock-checking or memory-checking kernel build.
- It is one VM, one kernel build and nine readers, with pastes of at most 17 bytes and one of 5,000. Agreement supports the method only over the histories tried.

[All deviations and limits](../paste/evidence/kernel-tty/prototype/README.md#deviations-from-the-frozen-plan) · [D1 by source](../paste/evidence/kernel-tty/prototype/README.md#d1-by-the-source-of-its-prediction) · [the prototype](../paste/experiments/operation-model/literal-prototype/README.md)
