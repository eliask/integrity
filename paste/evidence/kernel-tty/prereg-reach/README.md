# Preregistered predictions for the operation-reach test

**Our model says a paste can travel as one identified operation that the receiving editor applies once, orders correctly against typed Enter, and reports on, with a side channel and no change to the multiplexer. That has been tested on Linux, including inside Zellij. We will test it from real WezTerm on Windows into WSL, directly and inside stock Zellij 0.46.0, and we have frozen the predictions, the trial list and the decision rule before anything is built.** Where nothing measured here supports a prediction we say X (no prediction) and give the reason; we do not extrapolate from Linux.

## What the test will show, and what it cannot

It will show, for one machine (WezTerm 20240203-110809-5046fc22, Windows 10.0.26300, WSL2 with Linux 6.18, Zellij 0.46.0), whether the following hold with a real paste action and synthetic content:

- the sender can tell which interaction the user is looking at, and either send one operation to it or refuse visibly;
- two pastes make two undo steps, an expired interaction receives nothing, a retry never applies twice, and a lost result is reported as unknown rather than guessed;
- Enter pressed right after a paste cannot overtake it;
- the same histories behave the same on Windows as on Linux, and inside Zellij as outside it;
- which byte carriers survive the Windows pseudoconsole (the layer that lets WezTerm talk to `wsl.exe`) in each direction, and whether an in-band carrier would be cheaper than the side channel;
- how large a Zellij change, if any, the remaining gap needs, against a budget of 300 lines of Rust.

It cannot show anything about content other than the synthetic test strings, applications other than the test editor, other WezTerm or Windows builds, other multiplexers, or security. The binding between the displayed interaction and the sender's choice is an experimental device for a dedicated test session, not an authority mechanism. A Windows interoperability result says nothing about a Linux kernel facility. A pass on 14 histories is not a replication of the model's earlier 26 of 26. The two failure controls (a frame swallowed by a legacy reader, a double effect) check that the judge can see those failures; they are outside the success counts. The experiment is a measurement of this route, not a deployment claim.

## What is frozen

| File | Content |
| --- | --- |
| [`protocol.md`](protocol.md) | the operation contract, path selection, fallback and cross-channel order; the carrier survey and operation campaign; the measurement points; the owner script; scoring; disagreement classes and stop conditions, including how a Windows failure is localized; the decision rule |
| [`carriers.tsv`](carriers.tsv) | 169 carrier-survey cells with the published model result, the prediction (or X with its reason), where each is observed, and the mechanism |
| [`operations.tsv`](operations.tsv) | the 14 histories on three arms, four deployment cells, four conditional arms, two gates, three failure controls and 17 owner-script units, each with a prediction |
| [`trials.tsv`](trials.tsv) | all 905 scheduled trials in their randomised order within each block |
| [`comparison.tsv`](comparison.tsv) | the published results ([`cooperation.tsv`](../cooperation.tsv)) used for comparison, the new cells that correspond, and whether each judgement is shared with the model or new |
| [`derive.py`](derive.py) | writes the four tables from `cooperation.tsv`; rerunning reproduces them byte for byte and prints the counts below |
| [`SHA256SUMS`](SHA256SUMS) | hashes of the above and of the reference model sources the test reuses |

The internal design note that proposed this test is not published. It is committed here by its SHA-256 only, `1d810aac4a380885bd32eee661cf1b3d09bad96fe8b445eb651697cbab8d6060`; the protocol restates everything the predictions depend on, so this directory stands without it. The judge, the conformance probes and the analysis scripts do not exist yet; their hashes will be added to `SHA256SUMS` before the first campaign trial runs.

Each table has the published model result in `model` and our prediction in `prediction`. Observed results will go in a separate `observed.tsv` keyed by cell, so no frozen file changes. Letters: `intact`, `altered`, `absent` for frames; X for no prediction.

## The predictions

Carrier survey: five arms (L Linux pty with no Windows; C an instrument that hosts the Windows pseudoconsole and records both directions; D real WezTerm through the pseudoconsole to WSL; Z the same with stock Zellij in front; M real WezTerm with a pane hosted by a WSL mux server), three trials per cell.

| Arm | Cells | Predicted | X | Trials |
| --- | ---: | ---: | ---: | ---: |
| L | 32 | 32 | 0 | 96 |
| C | 32 | 0 | 32 | 96 |
| D | 35 | 0 | 35 | 105 |
| Z | 35 | 11 | 24 | 105 |
| M | 35 | 0 | 35 | 105 |
| Total | 169 | 43 | 126 | 507 |

L repeats the Linux result and so checks the harness. Every C, D and M cell is X: no measurement of this WezTerm release or this Windows build's pseudoconsole exists here. Z is predicted only where the Zellij fact is already published and does not depend on Windows: frames sent upstream by the application are absent beyond Zellij, the unknown private mode 7771 is absent, and mode 2004 arrives. Frames sent downstream into Zellij are X, with the published Zellij behaviour (APC intact, OSC absent, DCS altered) recorded as the prediction if the frame enters Zellij intact. In D and M some upstream cells and mode 7771 leave no trace in WezTerm, so they record screen residue only and C supplies the bytes; that limit is stated in the protocol.

Operation campaign, three trials per cell:

| Arm | Cells | Predicted | X | Trials |
| --- | ---: | ---: | ---: | ---: |
| L-side, H01 to H14 | 14 | 14 | 0 | 42 |
| D-side, H01 to H14 | 14 | 14 | 0 | 42 |
| Z-side, H01 to H14 and Z15 to Z18 | 18 | 16 | 2 | 108 |
| Total | 46 | 44 | 2 | 192 |

The 2 X cells are the two focus-change challenges (Z15, Z16), run 30 times each: whether the sender can match the label it reads to the live interaction across a pane switch is unknown, and the test classifies each trial as correct delivery, correct refusal, wrong recipient or ambiguous. The histories are predicted conditional on a working transport and valid setup. H12 and H13 on D and Z also need an independent gate showing that WezTerm's Lua can hold back Enter; if it cannot, those cells are reported as unavailable, not failed.

Also frozen: four conditional arms of 42 trials each (an in-band carrier on D, on Z, a WSL mux-hosted pane, a mux-native carrier), run only if a qualification check passes; two gates (3 trials each on D and Z); three failure controls (3 trials each); and 17 human-originated confirmation units from a four-minute owner script, in which the owner presses the real paste keys. The only conditional arm predicted not to qualify is the in-band carrier on Z, because the earlier Zellij measurements found upstream frames absent. The protocol gives the decision rule for proceeding to a Zellij change, returning to design or returning to carrier selection.

## What will be built, and what stays stock

Stock and unmodified: WezTerm 20240203-110809-5046fc22 (run from a separate configuration file, so nothing in the daily setup changes), Zellij 0.46.0, the Windows pseudoconsole and `wsl.exe`, the Linux kernel. Reused from the model: [the session, application, wire encoding, route definitions, history code and terminal application](../../../experiments/operation-model/reference/), hashed in `SHA256SUMS`. Nothing in Zellij or WezTerm is modified.

Built for the test, with estimated new source lines (excluding the reused code and generated trial data):

| Component | Purpose | Lines |
| --- | --- | ---: |
| Test WezTerm Lua configuration | paste action, interaction check, status display, Enter gate | 100 to 180 |
| Windows clipboard helper | clipboard snapshot, operation submission, result return | 100 to 180 |
| WSL session service | view binding, publication, routing, retries, expiry, logs | 180 to 300 |
| Editor adapter | real tty input, rendering, undo key, socket, effect log | 100 to 180 |
| Raw recorder and carrier survey | exact bytes, output probes, mode changes, the tap inside Zellij's terminal side | 100 to 180 |
| Windows pseudoconsole instrument | independent two-direction capture | 200 to 350 |
| Campaign driver and judge | barriers, fault schedules, trial records, comparison | 200 to 350 |
| Total | | 980 to 1,720 |

The Windows helpers are built from WSL with a mingw-w64 or Rust Windows target; there is no Windows Python. The estimate was made before the tap, the automated-input trigger and the mux topology check were added and may be low by their size. Implementation lines are reported separately from test instrumentation, configuration changes and installation requirements.

## When a result disagrees

Each disagreement goes in one of four classes, each with the evidence it needs: the implementation misses the contract; the contract is underspecified; a stand-in changed a consequential condition; the measurement does not establish the outcome. An X resolved by measurement is new information, not a disagreement. The stop conditions (a wrong recipient, a duplicate effect, a silent loss, a falsely successful acknowledgement, unintended legacy input, an escape from the test session, systematic trace loss) and the localization table are in the protocol.

Randomised order uses Python's `random.Random(20261221)`, one generator per block. To reproduce the tables and check the hashes from the repository root:

```sh
uv run --offline --no-project python -I paste/evidence/kernel-tty/prereg-reach/derive.py
sha256sum --strict -c paste/evidence/kernel-tty/prereg-reach/SHA256SUMS
```
