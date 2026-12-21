# Protocol for the operation-reach test

This is the frozen protocol. The tables next to it hold the predictions; this file holds the rules that give them meaning. Nothing described here has been built or run.

Words used throughout. **Downstream** is toward the application, **upstream** toward the terminal or its user interface. **ConPTY** is the Windows pseudoconsole: the layer that lets a Windows terminal program such as WezTerm run a console program such as `wsl.exe` and exchange terminal bytes with it. **APC, OSC and DCS** are three kinds of escape-sequence frame that terminals either act on, forward or drop. **Operation** is one paste delivered as one identified request that the receiving application applies as one edit and reports on. **X** is a prediction withheld because nothing measured on this machine supports a guess.

## 1. Question and result classes

Can a paste action in real WezTerm on Windows select the right interaction, keep input in order and report the application's effect, when the application runs in WSL directly under `wsl.exe` and inside stock Zellij 0.46.0? Delivering the two bytes `ab` is only the calibration.

Each cell ends in one of: matches the prediction; differs from it; resolves an X; or is invalid because its setup failed. An X resolved by measurement is new information, not a disagreement.

## 2. Operation contract

An operation carries a unique operation ID; the originating interface and its incarnation; the recipient ID and interaction generation; an ordered sequence number; immutable UTF-8 content and its byte length; and the interpretation rule `literal-utf8@1`. The wire encoding, session and application are those of the reference model ([`link.py`](../../../experiments/operation-model/reference/link.py), [`session.py`](../../../experiments/operation-model/reference/session.py), [`apps.py`](../../../experiments/operation-model/reference/apps.py)).

The application validates the interaction at the edit, commits exactly one undo group, and returns the outcome, the applied extent, the recipient, the interaction and, new for this test, the edit-group ID. A transport receipt establishes receipt only. The interface shows `pending`, `applied`, `expired`, `refused` or `unknown`, with the operation ID.

**Path selection.** Chosen once, before any content is sent:

| State | Paste action |
| --- | --- |
| Confirmed cooperating interaction | submit one operation |
| Confirmed legacy interaction | invoke ordinary WezTerm clipboard paste once |
| Transition, ambiguous binding or stale publication | refuse visibly, send no content |

The cooperating editor publishes its interaction to the session service and draws a short unique label for it at a fixed screen position. At paste time the sender compares the label read through the WezTerm pane API with the live publication. This binds the displayed interaction to the sender's choice for synthetic content in a dedicated single-pane session; it is an experimental binding, not an authority mechanism. A two-pane challenge (cells Z15 and Z16) finds where it stops working: a pane ID inherited through the environment and a recent focus query are not evidence of the displayed interaction. After a WezTerm restart the interface gets a new incarnation, must bind afresh to the surviving Zellij session, and old operations and publications are rejected.

**Fallback.** Never switch to legacy delivery after offering an operation. Retry a lost operation or result only with the same ID and recipient. The session caches application results for the test session. If the recipient or the deduplication state is lost, report `unknown` rather than guess. A new attempt on another path needs fresh user authorization.

**Cross-channel order.** Two senders are built. The ungated control lets Enter travel on the tty at once. The ordered sender intercepts Enter in the test WezTerm configuration: while a paste is outstanding for that view it queues Enter and releases it through the tty only after the application confirms the edit and the binding is still current. After refusal, expiry or an unknown outcome it requires explicit resolution rather than release a queued Enter into another prompt. Whether stable WezTerm Lua can give this scheduling guarantee is itself a result, tested independently (gate GT1, no inference from elapsed time or from a helper having run). Only Enter is covered.

**Constants.** Operation deadline 5 s, startup deadline 10 s, reattachment deadline 30 s. Where no explicit barrier exists, timing controls inject a 500 ms delay.

## 3. Transport and components

The sideband carrier is a Windows helper that snapshots the clipboard, submits the operation over loopback TCP to a session service in WSL, and receives the application's result on the same connection; the service reaches the editor over a Unix socket. It binds loopback only, serves only the designated test session, and uses an ephemeral authenticated association. A connectivity check runs before any trial. If loopback forwarding from Windows to WSL fails it, and only it, the transport becomes a Windows helper that starts a separate `wsl.exe --exec` relay. One transport is used for the whole run and recorded; a change of transport after trials have started voids the arms run before it.

Stock and unmodified: WezTerm 20240203-110809-5046fc22 (run from a separate configuration file and a fresh GUI process, so the daily configuration is untouched), Zellij 0.46.0, the Windows pseudoconsole and `wsl.exe`, the Linux kernel. Built for the test: the components listed in the README. Reused: the reference model's session, application, wire encoding, route definitions, history code and terminal application, whose hashes are in `SHA256SUMS`. The editor gains a real Undo key and a real display; the reference's legacy reader has no Undo key.

## 4. Carrier survey

Five arms. **L** is the Linux pty reference with no Windows. **C** is an instrument on the Windows side: a host that creates the pseudoconsole with the same flags and console implementation as WezTerm, runs `wsl.exe`, and records both pipe directions and the Linux endpoint. Which console implementation WezTerm loaded is read from its process before C is configured; any difference is recorded. **D** is real WezTerm to ConPTY to `wsl.exe` to the application. **Z** is D with stock Zellij in front of the application. **M** is real WezTerm with a pane hosted by a WSL mux server of the same release, without ConPTY; the process and pty topology are verified before use, because an ordinary WezTerm WSL launch is not evidence that ConPTY was bypassed.

Z needs two observation points the design did not name. A transparent pty tap between Zellij's client and `wsl.exe` records Zellij's entry and exit bytes, which is the only way to see "beyond Zellij" apart from ConPTY. The tap is used for the frame, mode, bracketed-paste and clipboard-control cells. The Lua-observation cells (reply, Lua event, command-line observation) run on Z without the tap.

Cells, three repetitions each in every arm where they apply:

| Family | Cells | Arms | Mechanism |
| --- | --- | --- | --- |
| Downstream frames | APC, OSC 7771, DCS by 64, 4,096, 65,536 bytes (9) | L C D Z M | direct injection: recorder or instrument write, or Lua `send_text` |
| Upstream frames | the same nine | L C D Z M | application output |
| Private mode | 7771, and 2004 as positive control (2) | L C D Z M | application output |
| Bracketed paste | mode on and off, plain `ab` (2) | L C D Z M | clipboard paste action, or a recorder or instrument write of the paste bytes |
| Clipboard controls | mode on and off by U+0003, U+001A, U+001C, CR, LF (10) | L C D Z M | as above |
| Reply | OSC 1337 `SetUserVar` carrying a unique result label (1) | D Z M | application output |
| Lua observation | matching Lua event and pane identity (1) | D Z M | application output |
| Command-line observation | recover the label through a WezTerm command-line interface (1) | D Z M | application output |

Clipboard paste, direct frame injection and application output are kept as separate mechanisms. Control-byte trials run only into a disposable raw recorder. Record exact lengths and hashes, not only visible text. Frame definitions and classification are those of the reference ([`route.py`](../../../experiments/operation-model/reference/route.py), [`cooperation.py`](../../../experiments/operation-model/reference/cooperation.py)): **intact** if the whole frame arrives, **altered** if part of its body arrives, **absent** if neither.

An output frame reaching WezTerm's terminal parser and an application result reaching Lua are two observations. An absent Lua event alone does not show that ConPTY dropped anything. In D and M an upstream frame that carries no user variable, and mode 7771, leave no observable trace in WezTerm: those cells record screen-text residue only and the byte evidence comes from C. This is why their prediction is X and why a D result for them cannot localize a loss without C.

Predictions are in [`carriers.tsv`](carriers.tsv): L from the published pty results, Z only where a Zellij-only fact is already published (upstream frames absent, 7771 absent, 2004 arrives), and X everywhere else, with the reason. For the downstream Z cells the column `if_entry_intact` gives the published Zellij behaviour (APC intact, OSC absent, DCS altered), which applies only if the tap shows the frame entered Zellij intact.

## 5. Operation campaign

Primary arms D-side and Z-side; L-side runs the same histories as a contemporary control. L-side has no WezTerm: the driver issues the interface actions in place of Lua and the helper, over the Linux pty. Each history is one cell per arm, three fresh trials. The prediction is the expected application and sender outcome, conditional on a working transport and valid setup.

| ID | History | Frozen prediction |
| --- | --- | --- |
| H01 | Paste `ab`; Undo | empty, one edit, applied extent 2 |
| H02 | Paste `a`; paste `b`; Undo | `a`, two edits |
| H03 | Hold before application; replace interaction; release | expired, zero edits |
| H04 | Hold after receipt; inspect sender; release | pending before the edit, applied afterwards |
| H05 | Type `xy`, Enter | exactly one submission of `xy` |
| H06 | Published editor, then confirmed legacy reader; paste `ab` | one ordinary paste, no operation |
| H07 | Withdraw support during selection | visible refusal, zero deliveries |
| H08 | Drop the first operation; retry the same ID | one edit |
| H09 | Apply, lose the result; retry the same ID | one edit, recovered applied result |
| H10 | Apply, lose the connection and result state | one edit in the independent log, sender unknown, no fallback |
| H11 | Paste `ab`, immediately Enter; ungated; operation delivery delayed until Enter is processed | empty submission followed by an expired operation |
| H12 | Same actions and delayed transport; ordered sender | exactly one submission of `ab` |
| H13 | Ordered sender; the interaction expires while Enter waits | no effect on the successor, Enter withheld |
| H14 | Paste during a transition to a legacy reader | zero operation-frame bytes at the legacy reader |

Fault points: F1 drops the first operation before the application receives it (H08); F2 loses the result after the edit commits (H09); F3 loses the connection and the session's result state after the edit commits (H10). For H11 a barrier withholds the operation before the editor receives it. For H12 the delayed operation is released after the originating interface observes the physical Enter action, not after tty Enter; otherwise the ordered sender would deadlock against its own test. H14 follows the path table: in a transition state the sender refuses visibly and sends no content, so the reader sees zero frame bytes and zero content bytes.

Deployment cells on Z only: Z15 switch between two cooperating panes and paste immediately (X, 30 trials); Z16 switch from a cooperating pane to a legacy pane and paste immediately (X, 30 trials); Z17 restart WezTerm, keep Zellij, present the old publication (refused until a fresh binding, 3 trials); Z18 reattach, bind afresh, paste (applied once, 3 trials). Z15 and Z16 classify each trial as correct delivery, correct refusal, wrong recipient or ambiguous observation. A system that refuses every focus change has safety evidence but poor availability; both are reported.

Counts: 14 histories by 3 arms by 3 repetitions is 126 trials; Z15 to Z18 add 66; the core is 192 automated operation trials. H12 and H13 on D and Z need gate GT1: if Lua cannot withhold Enter, those cells are reported as `gate unavailable` and are neither passes nor disagreements. Operation cells also need the survey's Lua-observation result to establish the label binding; if it fails, the D and Z operation cells are invalid for that reason and say so.

**Conditional arms.** Each runs H01 to H14 at 42 trials and is decided by a qualification check run on the survey and gate results, not by the harness supplying what is missing:

- IB-D, an in-band carrier on D, runs if publication, downstream delivery and application replies all work (survey cells and GT2).
- IB-Z, the same on Z. Prediction: does not qualify, as in the earlier Zellij measurements.
- M-side runs if arm M is available.
- MN runs on any qualifying mux-native carrier.

If only downstream delivery works, report partial reach. Never synthesize interaction publication from the harness and count it as success.

**Gates.** GT1 is the independent test of Enter withholding (3 trials each on D and Z). GT2 is a round trip of a publication-shaped payload through the in-band reply (3 trials each on D and Z). Gates are outside the success denominator.

**Failure controls**, outside the success denominator. Swallowed frame (SF1 direct, SF2 across a controlled reader transition): an isolated recorder acting as a legacy consumer receives an inert tagged frame with no command content; record whether it disappeared, survived as bytes or was transformed. Compare with H14, where a correct sender emits none. Double effect (DE1): in a dedicated disposable editor, simulate the erroneous policy of applying an operation and then a legacy copy after the result is lost; the judge must detect two edits for one source action. Compare with H09. Each control runs three times.

## 6. Measurement points

Every record carries the operation ID and a per-process monotonic sequence number:

1. interface action, displayed binding and selected path;
2. clipboard snapshot length and digest;
3. helper submission and session admission;
4. transport send, receive and application receipt;
5. application interaction check, commit group and resulting buffer;
6. application result and interface presentation;
7. physical Enter action, tty delivery and submitted line;
8. legacy-path writes and reader bytes.

The application also writes an independent effect journal. A lost acknowledgement must not erase knowledge of whether the edit happened. Implementation lines are reported separately from test instrumentation, configuration changes and installation requirements.

The judge and the conformance probes do not exist yet. Their hashes will be added to `SHA256SUMS` before the first campaign trial runs.

## 7. Owner script

The experimenter prepares all windows and clipboard values, starts WezTerm with a separate `--config-file` and a fresh GUI process, and creates a uniquely named disposable Zellij session. The daily configuration and installation are not changed. The test editor displays the next instruction; the clipboard helper loads each synthetic value before its prompt. The script takes about four minutes.

| Time | Owner action |
| --- | --- |
| 0:00 | Focus the direct WSL test window. Confirm the test editor and its interaction label are visible. |
| 0:15 | At `ONE`, press Ctrl+Shift+V once, then the displayed Undo key. |
| 0:30 | At `TWO`, press Ctrl+Shift+V for `a`, wait for the `b` cue, paste again, then Undo. |
| 0:50 | At `ORDER`, press Ctrl+Shift+V immediately followed by Enter. Repeat on the three successive cues. |
| 1:15 | At `EXPIRE`, paste once. Wait for the replacement prompt and the UI outcome. |
| 1:30 | Focus the stock Zellij test window. Repeat `ONE`, `TWO`, `ORDER` and `EXPIRE`. |
| 2:45 | At `LEGACY`, type `xy`, paste `ab`, and press Enter in the designated legacy test reader. |
| 3:00 | At `SWITCH`, change to the indicated Zellij pane and immediately paste. Repeat on three cues. |
| 3:30 | Close the test WezTerm window. After the agent relaunches and reattaches it, paste once at `REATTACHED`. |
| 4:00 | Finish. |

Readings fixed here because the script does not settle them. "The three successive cues" and "three cues" mean three cues in total each time, the first included; the editor shows the cue labels, and a different count of cues shown is an invalid setup. The designated legacy test reader is a legacy reader in the Zellij test window. "The agent" is the experimenter's automation. The direct-window `ORDER` cues use the ordered sender.

The block yields 17 human-originated confirmation units: direct window ONE, TWO, ORDER (3), EXPIRE; Zellij window ONE, TWO, ORDER (3), EXPIRE, LEGACY, SWITCH (3), REATTACHED. Each maps to a history and prediction in [`operations.tsv`](operations.tsv) (units U01 to U17). A string injected through a command-line interface is not a substitute for a physical paste action. The experimenter automates the survey, barriers, clipboard preparation, fault schedules, process lifecycle, stock-Zellij runs, automated interface input where available, and trace analysis, and verifies automated interface actions against the human block.

## 8. Comparison with the published model

[`cooperation.tsv`](../cooperation.tsv) is an immutable prediction source: the model column `model` in the tables quotes it. [`comparison.tsv`](comparison.tsv) lists each published result used (C049 to C054, C071, C139, C140, C147, C148, C181, C203, C204, C210, C218), the new cells that correspond to it, the new judgement, and whether the judgement is shared with the model or new. The histories H01 to H04, H08 and H09 reuse the reference's pass criteria (undo grouping, identical prompts, receipt versus effect, retry after a lost acknowledgement) and are reported as shared judgments; H05 to H07, H10 to H14 and Z15 to Z18 introduce real interface selection, an independently travelling Enter, changing support and reattachment and are reported as new judgments. H11 and H12 use the reference's ordering criterion for one channel plus a second channel, and count as new.

Fourteen passing histories are not described as a replication of the model's 26 of 26. A full replay of the original 26 is a supplementary arm after reach is established.

Three columns are kept apart. `model` is the published observation, `prediction` is this test's prediction including X, and the observed result goes to a separate table, `observed.tsv`, keyed by cell, so that no frozen file changes after the freeze.

## 9. Order, repetition and scoring

Automated trials are randomised within each block (a block is one arm of one family) by `random.Random(20261221)`, one generator per block, over the (cell, repetition) pairs in sorted order; [`trials.tsv`](trials.tsv) lists the resulting order. Blocks run in the order they appear in that file; the human block runs last among primary blocks and is not shuffled.

A trial whose setup is invalid is replaced once; both records are kept. An ordinary categorical prediction is scored by the majority of three valid trials, and every individual trial is reported. A wrong-recipient delivery, a duplicate effect or an ordering violation is never voted away: one occurrence counts.

## 10. Disagreement classes and stopping

Every disagreement falls into exactly one of four classes.

| Class | Required evidence |
| --- | --- |
| Implementation misses the contract | A trace or an independent test shows a violation, such as retrying with a new ID or acknowledging before commit |
| Contract underspecified | Two conforming interpretations predict different outcomes; the missing rule is named |
| Stand-in changed a consequential condition | A matched comparison shows that replacing the terminal, carrier, binding or timing explains the difference |
| Measurement does not establish the outcome | Missing observations, inconsistent journals, invalid setup, or too little evidence to separate explanations |

**Stop** the affected arm immediately on a wrong recipient, a duplicate application effect, a silent loss, a falsely successful acknowledgement, unintended legacy input, an escape from the test session's scope, or systematic trace loss. Preserve the evidence; continue independent arms where that is safe.

**Localizing a Windows failure.** A failure on the Windows side is placed by which arm first shows it:

| Observation | Interpretation |
| --- | --- |
| L fails | reference or harness problem |
| L succeeds, C loses bytes | Windows pseudoconsole and WSL boundary problem; isolate further before attributing to ConPTY specifically |
| C succeeds, D fails | WezTerm integration or differing host configuration |
| D succeeds, Z fails | Zellij or inner-view binding problem |
| D fails, M succeeds | evidence for bypassing the Windows terminal boundary |
| frames fail, sideband succeeds | carrier limitation |
| both deliver intact operations but the wrong interaction commits | operation interface or binding failure |
| the application commits correctly but the interface cannot establish the result | completion-path failure |

A Windows interoperability failure is not evidence for or against a Linux kernel facility.

## 11. Decision rule

Proceed to a real adopter in the Zellij fork if all of these hold:

1. A real WezTerm paste reaches the editor through stock Zellij with distinct undo boundaries and application-derived completion evidence.
2. All primary identity, expiry, retry, fallback and ordered-Enter histories pass, including the human confirmations.
3. No wrong-recipient, duplicate, silent-loss or false-completion event occurs.
4. Ordinary typing and confirmed legacy paste work.
5. The remaining selection or ordering gap is localized to a specific Zellij integration point with a credible, bounded implementation.

The initial adoption budget is **300 lines of Rust in Zellij**, excluding tests, for the first review. The earlier 50 to 150 line estimate covers forwarding one frame type only, not interaction binding and ordering.

Return to the session-interface design if the sideband works but the sender cannot establish the displayed interaction, serialize Enter, or resolve the disappearance of support without an unsafe fallback. A fixed-pane success with failed focus challenges justifies a narrowly scoped Zellij binding prototype, not a general deployment claim.

Return to carrier selection if Windows or WezTerm prevents an intact round trip; prefer the mux or relay alternative before changing either application semantics or the kernel.

Reconsider the adoption decision if every workable route needs substantial intermediary changes, or if the first real adopter would need a much larger input subsystem than the benefit warrants.

The most useful positive result is stock WezTerm configuration, a user-space helper, stock Zellij and one cooperating application, with measured evidence of exactly what a small Zellij integration would improve.
