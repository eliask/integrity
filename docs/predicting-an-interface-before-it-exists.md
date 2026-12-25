# Predicting an interface before it exists

Estimating an unbuilt interface by measuring a similar existing condition predicted well what programs would do with accepted input and badly which input would be accepted. We froze predictions, built the interface and compared: the substitution model named the wrong outcome in 83 of 3,902 accepted cells, but the interface refused 1,403 of 5,130 held-delivery cells the model had called deliverable. Model admission separately from execution, and state what a stand-in assumes about the history of the input, not only its final bytes. A second experiment that modelled admission explicitly was right in all 1,409 cells it measured.

## Rules a reader can apply

1. **Model admission separately from execution.** Ask five things: is this request eligible at all, is it admissible now, what happens to it once admitted, what happens on refusal, and does the intended consequence eventually happen. Our model answered the third and assumed the others. A refused paste is safe, but the copied text still does not arrive.
2. **State the equivalence a stand-in assumes, at the transitions that matter.** The stand-in assumed that writing the paste after a settings change gives the reader what insertion before it would. That holds for final bytes and fails at a mode switch, because the same bytes need not produce the same history. With a full queue the existing sender’s quote byte survived to Python’s line editor, which took the newline literally. The prototype refused that paste. In a separate trial we waited for room and then inserted the bare newline. The editor acted on it.
3. **Freeze predictions, contract and probes before building, and keep the implementer blind to the predictions.** Once code exists, which inputs get accepted is up to the builder. A later change there could pass for a finding about readers. Freezing separates the two.
4. **Treat abstention as an output.** Keep "the contract cannot decide" apart from "the implementation is unknown", because they call for different work: a contract decision, or a measurement. Of the 379 cells where D1 abstained, M and the stand-in were each right in 373; the six they missed are the contract's open question, so the abstentions marked it instead of hiding it.
5. **Report coverage separately from accuracy, with accuracy by source of prediction.** Abstaining on hard cases can buy perfect accuracy on the rest. D1 was right in all 4,931 cells where it predicted, but among the held cells 3,271 of its 4,751 predictions copied M. The claims that risked something were 1,403 of 1,403 refusals derived from the admission rule and 77 of 77 flow-control bypasses; the table by source shows both.
6. **Compare the best credible implementation of each alternative.** The prototype bundled literal interpretation with an immediate-refusal admission policy, while the existing sender benefits from ordinary deferred tty processing. It therefore measured that contract, not literal insertion in general, and its refusals were not a price of literal delivery: the second experiment's variant, which holds the paste until there is room, refused none. Give the replacement as much ingenuity as the incumbent, or the comparison measures the weaker design.
7. **When a reversal trigger stated in advance fires, reconsider; do not explain it away.** A decision not to build had named the observation that would reopen it, and that observation arrived in a constructed case. We recorded that the trigger had fired and reconsidered, instead of arguing that it did not count. The facility was deferred again; a separate question about the model's assumptions later led to building the instrument. The second experiment's result reopened the question, and no decision has been made.
8. **Scope a decision clause to the cells the decision depends on.** In a later test, of whether a paste can travel as an identified operation from a real terminal on Windows, an amendment's clause required every cell run through official Zellij to match its prediction. One survey cell, about a terminal mode unrelated to the question, had already missed its prediction for a reason classified before the freeze, and the clause did not exempt it. Every cell the decision was about then passed, and the clause still failed as written. We [recorded that failure and the resulting decision side by side](../paste/evidence/kernel-tty/reach/README.md#the-decision-rule) rather than reinterpreting the clause after the fact.

For a worked example outside terminal input, see the print-service decision in [Consequence-Driven Interface Analysis](https://kunnas.com/articles/consequence-driven-interface-analysis#a-completed-analysis).

## What we had to predict

Should Linux let a terminal insert a paste into a program's input as plain data, whatever the terminal's settings (literal insertion)? Building that is expensive and permanent, so we wanted a number first. Some terms. The **tty** is the kernel's terminal device. It may interpret what is written to it: Ctrl+C becomes an interrupt, and in **canonical mode** it edits one line (at most 4,095 bytes) before the program that reads the terminal, the **reader**, sees anything; in noncanonical mode the reader gets bytes as they arrive and does its own editing. A terminal pastes by writing bytes to one end of a pseudo-terminal pair, and the reader takes them from the other. Existing senders approximate literal delivery with **VLNEXT** (normally Ctrl+V, which makes the next byte data) or **EXTPROC** ("external processing", a flag that tells the tty a program outside it does the input processing, so control bytes arrive as data).

A **cell** is one reader, one settings change, one state of the input queue and one paste; there are 5,310, 180 in the ordinary matrix and 5,130 in the held matrix, where the paste waits in a nearly full queue and the reader changes its settings before reading. Nine real readers, 20 synthetic pastes in the ordinary matrix and 19 in the held one. [The kernel page](what-the-kernel-could-do.md#literal-input) has the result in context.

## The setup

We compared two predictions and an experimental stand-in with a working prototype.

1. **A model by substitution (M).** For ordinary pastes we used the outcome measured with the best existing sender. For held delivery we used its no-change control for the same reader, queue and paste. We assumed that if the bytes arrived as data, changing the settings while they waited would leave the reader’s response unchanged. M was published before any kernel code existed.
2. **A contract-adjusted prediction (D1).** We then specified the proposed interface. The bytes arrive as data, with no framing and no state kept for the reader, and a paste into canonical mode that does not fit the line's remaining room is refused at once. D1 starts from M and changes it by three rules: refuse what the contract refuses; change the one reader prediction the contract settles (a pasted `^S`, which normally pauses output, does not); abstain where the contract does not say. We froze D1 and the trial list before committing the implementation.
3. **A cheap stand-in.** We repeated every held cell with EXTPROC set for one paste. We waited until after the settings change and the reader had drained the filler before sending it. The plan anticipated that agreement alone could not establish that the timing was immaterial.
4. **Implementation from the contract and probes.** We froze the conformance probes before committing the kernel change. The implementer was told to work from the contract and probes without reading the predictions, which remained accessible in the same repository. All 92 probes pass. We froze the analysis script after committing the implementation and before running the trials. The primary campaign ran 31,329 trials, three repetitions per cell in each arm on fresh terminals.

The plan also said how a disagreement would be classified, before there was one (below).

## What happened

- **M was nearly right about readers and wrong about admission.** Where the facility accepted a paste, M named the wrong reader outcome in 83 of 3,902 cells: 77 pasted `^S`, where M said output would stall and it arrived literally, and 6 split newlines. The facility refused 1,403 of 5,130 held cells, and M had predicted a reader outcome for every one. M ignored the space already occupied in the queue.
- **D1 was right wherever it predicted, and abstained where the contract was silent.** It was wrong in 0 of 3,523 accepted cells where it predicted, and it made no prediction in 379.
- **The stand-in predicted the reader’s response conditional on admission.** It was wrong in 6 of 3,727 accepted held cells, all among the cases D1 left open. It did not reproduce the prototype’s refusals.
- **Every reduction in unsafe outcomes came from refusal.** "Unsafe" means a line ran that the user did not submit. Across the held matrix, compared with the best existing sender on Linux `6.18`, the facility was literal in 127 cells where that sender was not and refused 882 where it had been literal. Of the cells that were unsafe under the existing sender, 52 became refusals, none became literal, and none that were literal became unsafe. This measures this implementation and contract, which bundles literal interpretation with immediate refusal under limited room, and not literal insertion in general.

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

Repeating those six cells can test reproducibility. What they need is a decision about what the contract should require, which no measurement supplies. Filing the same cells under "needs more data" would have sent the effort to the wrong place.

## A second experiment: holding the paste

Following the sixth rule above, we built the best credible replacement in a narrow form: it admits a canonical paste when the begun line plus the paste fits in 4,095 bytes and holds it until the reader has made room. This time admission was modelled explicitly, as its own rule, and the predictions were frozen before the build. They were right in all 1,409 cells measured. The stand-in also predicted all 1,403 cells the first prototype refused, so here the cheap stand-in sufficed for how readers interpret an admitted paste (it still differs in the six split-newline controls). Modelling admission separately removed the error the first experiment found. Over the held grid the variant refused none and was literal in 4,140 cells, against the existing sender's 3,689; it lost 20 cells the existing sender delivered literally, six of them to unsafe. [Results](../paste/evidence/kernel-tty/prototype-held/README.md) · [predictions](../paste/evidence/kernel-tty/prereg-deferred/README.md)

## Limits

- A distribution chosen to tell mechanisms apart need not suit choosing between investments. The cells are a stress grid, deliberately chosen so that failures can occur, and every proportion is an unweighted count exact for it. It shows where failures can occur and under which conditions, not how often real pastes fall into each cell; that frequency is not measured, in either direction.
- The cells share a few mechanisms (the admission rule, the flow-control bypass, a few reader behaviours repeated across pastes and queue levels), so they are not independent. "Right in all of them" is not an accuracy rate for predicting kernel changes.
- Only M was public before the build. D1, the probes and the analysis were frozen by hash in earlier commits but published together with the results, so their priority rests on this repository's history, not on an independent timestamp.
- M and the stand-in were derived from the same existing senders, so their agreement is weak evidence.
- Deviations from the plan: the analysis script was amended twice after the data, to count a stop in output only when it lasted 100 ms and to add a label for disagreements that D1 had already predicted, and no comparison changed. The classification script was written after the data. The first stand-in run omitted two settings observations. A follow-up recorded them once per cell. The shuffle seed was shared across calibration blocks, and trials ran as two parallel jobs in one guest. The facility was built and tested without a lock-checking or memory-checking kernel build.
- It is one VM, one kernel build and nine readers, with pastes of at most 17 bytes and one of 5,000. Agreement supports the method only over the histories tried.

[All deviations and limits](../paste/evidence/kernel-tty/prototype/README.md#deviations-from-the-frozen-plan) · [D1 by source](../paste/evidence/kernel-tty/prototype/README.md#d1-by-the-source-of-its-prediction) · [the prototype](../paste/experiments/operation-model/literal-prototype/README.md)
