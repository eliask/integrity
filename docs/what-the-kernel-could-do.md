# What the kernel could do for a paste

Should Linux add something to its terminal layer so that pasted text arrives intact, at the right program, as data? Not yet. For three of the four facilities we evaluated, existing primitives and userspace designs provide much of the service, and the remaining guarantees need the application's cooperation. The fourth, literal input, beat the best existing sender on our constructed stress grid when built in a narrow form; we are reconsidering it, though it leaves the same guarantees unsolved. The direction we recommend is an application interface in which a paste travels as an identified operation that the application checks and acknowledges, while conventional paste handling keeps improving for programs that cannot change; this project plans no further adopter or prototype work on it. [From a PDF to the kernel](from-a-pdf-to-the-kernel.md) tells how we got here.

## What this rests on

We evaluated four proposals through existing primitives, userspace implementations, experiments and deductions, and say which of these supports each claim. Only literal input was built as a kernel change (two variants), in a VM as a research instrument and not for upstream; the other three stay unbuilt in the kernel, though userspace services and designs were tried. Experiments ran on stock Linux v6.18 (v7.4-rc7 where stated) and OpenBSD 7.7. "The model" is a reference implementation of the operation path in [`paste/experiments/operation-model/reference/`](../paste/experiments/operation-model/reference/), not a real system. The result decides where to spend effort next, not that today's tty interface is adequate. A separate `n_tty` EXTPROC defect, reported with [a patch](https://lore.kernel.org/all/20261218000214.3642672-1-elias.kunnas@gmail.com/), is not part of these results. [`scripts/check-kernel-page.py`](../scripts/check-kernel-page.py) recomputes this page's numbers from the tables, except trial counts and cell counts that come from raw rows not in git; the script lists them.

Terms. The **tty** is the kernel's terminal device; a **pty** is its pseudo-terminal pair: a terminal or multiplexer writes pasted bytes to the master end and the program (the "reader") reads them from the slave end. In **canonical mode** the tty edits one line (at most 4,095 bytes) before the reader sees it; line editors such as readline and zsh's ZLE use noncanonical mode and interpret keys themselves. **Bracketed paste** wraps pasted text in start and end markers. **VLNEXT** (normally Ctrl+V) makes the next byte data, but Linux honours it only in canonical mode with `IEXTEN` on and `EXTPROC` off, and `ISTRIP` and `IUCLC` still change the quoted byte ([man-page check](../paste/reports/linux-man-pages.md)). **EXTPROC** ("external processing") tells the tty that a program outside it does the input processing, so control bytes reach the reader as data, with exceptions: a pasted `^S` still stops output while flow control (`IXON`) is on, and the reader can save, restore or clear the setting. The kernel interprets bytes written to a pty master when its input worker runs, not when `write()` returns, so the settings in force then govern.

## The four proposals

- **Property store: the tty owns terminal modes (paste, mouse, focus)**
  - **Achieved with existing primitives (our userspace builds and designs).** A userspace service on the output path: correct state at the first painted frame
  - **What only the kernel would add.** Writer identity for unchanged writers whose request the service reads after the foreground changed (the shell's hand-off, measured; other writers, open)
- **Foreground generation: drop a paste if the foreground changed since it was sent**
  - **Achieved with existing primitives (our userspace builds and designs).** A proposed design, not a deployed mechanism: a private endpoint per instance plus validation by the application; no wrong effect in 115 runs
  - **What only the kernel would add.** Protection for bytes already queued in the kernel, for a reader that takes no endpoint (deduced)
- **Record input: a paste is one framed unit in the tty**
  - **Achieved with existing primitives (our userspace builds and designs).** A `SOCK_SEQPACKET` socket and a short adapter gave most clauses; empty and oversized records need handling
  - **What only the kernel would add.** Reach to a reader with only its tty; order between typed keys and records on separate channels (unmeasured)
- **Literal input: the kernel inserts pasted bytes as data**
  - **Achieved with existing primitives (our userspace builds and designs).** VLNEXT or EXTPROC for the one paste: the prototype's outcome in all 180 reader and paste cells, 142 of them literal
  - **What only the kernel would add.** Over five queue levels, 127 of 5,130 held cells literal that the best existing sender missed, for 882 refused that it delivered literally (this prototype's contract, measured). Holding the paste until there is room instead: 471 gained, 20 lost, none refused (measured)

### Property store

vim 9.1 leaves mouse and focus reporting on after SIGKILL, SIGSTOP and an ssh drop, and a program that sets bracketed paste once and restores it at exit had it wrong at the first painted frame in 12 of 12 suspend and resume cycles. A small service on the output path (`Ownerd`, under 60 lines) closes the process-death failures. It misattributes when the foreground changed before it read: the shell's hand-off write was charged to the job (12 of 12 wrong), a stopping program's request to the shell (30 of 30). Requests tagged with the sender's process group were wrong 0 of 12 and 0 of 30.

So the shell's hand-off write is in the class a kernel store would help, since the service read after the foreground changed. A cooperating writer that tags its requests avoids the error, and vim, less, tmux and ssh showed no need for attribution beyond that. Whether reliable attribution for unchanged writers on the existing output stream needs kernel support is open. Querying the current foreground group tells who owns the terminal now, not who issued a given request.

The randomised model isolates first-frame timing. In 4,000 randomised model steps, a service one frame late painted 1,998 wrong first frames; one that reads the foreground group before forwarding painted none. It does not model the pty buffering that separates a write from the service's read, which is the race the real runs measured. One run per history; hand-offs for bash only. [Table](../paste/evidence/kernel-tty/properties.tsv) · [`props/real.py`](../paste/experiments/operation-model/props/real.py) (`Ownerd`) · [`props/model.py`](../paste/experiments/operation-model/props/model.py) (`fuzz`)

### Foreground generation

A paste can reach the wrong program when the foreground changes while it waits. On stock v6.18 we replayed histories in which the recipient exits and a successor takes the tty, a child takes the foreground and returns it, the job is suspended and resumed, or a new prompt looks the same. Each of the 138 cells ran 5 times with the same result every time; 18 further combinations do not apply to their path (a message channel, for example, carries no suspend key) and were not run. A wrong effect is a paste applied to a recipient or interaction the user did not authorise. Reclamation means nothing of a paste outlives its recipient. An endpoint is the channel a paste travels on to a program; validation is the application's check, at the effect, that recipient and interaction are the authorised ones.

The private endpoint with validation is a proposed userspace design built from existing operating-system primitives, not a deployed mechanism. The endpoint comparison is controlled: the same 23 histories, 5 runs each, with and without validation.

| Endpoint | Validates at effect | Wrong effects | Delivered to its recipient | Histories violating reclamation |
| --- | --- | ---: | ---: | ---: |
| Private (one per program instance) | yes | 0/115 | 65/115 | 0/23 |
| Private | no | 20/115 | 65/115 | 0/23 |
| Shared (one for the view) | yes | 0/115 | 25/115 | 12/23 |
| Shared | no | 80/115 | 25/115 | 12/23 |

Of the 115 private runs with validation, 65 delivered the paste to its recipient. The other 50 had no effect: 25 reported expiry, 20 refused a changed interaction and 5 reported an unknown outcome.

Three properties separate. Isolation reduces exposure: without validation a private endpoint had 20 wrong effects, all a new prompt in the same recipient, and a shared one 80. Validation at the effect removed the rest in these histories. A lifetime per instance gives reclamation: a private endpoint closes with its instance, while on a shared channel the next reader got the paste in 12 of 23 histories, validating or not. Shared with validation has as few wrong effects but is not as safe: another reader received the paste, a disclosure that a later refusal cannot undo. It also delivered to its recipient in 25 runs against 65, because a child or successor refused it first.

The other bindings did worse. A relay, which holds the paste and watches the foreground group, had a wrong effect in 35 of 130 runs: exec 5, a child in the same group 5, a prompt that looks the same 20, a successor reading first 5. It enforced only by flushing the queue, losing 45 pastes the endpoint delivered. A plain tty: 60 of 100. A kernel generation, modelled over the plain-tty traces, would prevent the wrong effect in 7 of the 12 cells that had one, miss the other 5, and refuse a correct delivery in 2 further cells, because it binds an activation, not a recipient. Not built: a relay that writes only to a reader already blocked in `read`. [Table](../paste/evidence/kernel-tty/endpoint-binding.tsv) · [`e3.py`](../paste/experiments/operation-model/e3.py) (`expiry`, `handoff`, `suspend`, `prompts`) · [`generation.py`](../paste/experiments/operation-model/generation.py) (`evaluate`)

### Record input

On Linux 6.18 and OpenBSD 7.7 a `SOCK_SEQPACKET` socket gave most of the record contract by itself: nothing published when the source faults mid-copy, queued records that no reader-side tty operation can discard, and a sender that sees the reader close. A single channel kept sent order in 300 of 300 trials, which `SOCK_SEQPACKET` guarantees anyway, so this checks the setup and is not a finding. The 30-line adapter turned `MSG_TRUNC` into an explicit truncation flag, but three cases stay with the caller. An empty record reads as 0, the same as end of input, on Linux, and never arrives on OpenBSD, so a record format must avoid them. A record larger than the reader's buffer loses its excess unless the reader checks for truncation. Records are capped at 212,960 bytes on Linux and 32,768 on OpenBSD.

OpenBSD's remote mode (`TIOCREMOTE`) returns a short count at 8,191 bytes, so a writer that does not check it cuts the record. Separately, it publishes a 99-byte record when the source faults, and loses a queued record to all five reader-side operations tried. Linux has no record mode, and no carrier binds a record to its recipient. Single runs per cell.

The open problem is cross-channel order: typed keys arrive on the tty and paste records on a sideband socket, as when a paste is followed at once by Enter, and neither channel orders against the other. Preserving an operation's identity and preserving its order relative to other input are independent requirements, and a design must meet both. [Table](../paste/evidence/kernel-tty/records.tsv) · [`record_compare.py`](../paste/experiments/operation-model/record_compare.py) (`cell_rows`)

### Literal input

A sender holding the reader's pty master can write plainly (what terminals do), quote each special byte with VLNEXT, or set EXTPROC for the one paste. The best existing sender takes, for each reader and paste, the VLNEXT sender's result where VLNEXT delivers, else the EXTPROC sender's, else refuses. Kernel insertion inserts the bytes as data whatever the settings. We built it in a VM as a research instrument to this contract: bytes inserted as data, no framing, no state kept for the reader, and immediate refusal when a canonical-mode line has no room. It therefore bundles literal interpretation with immediate refusal. We predicted every outcome before building; [the case study](predicting-an-interface-before-it-exists.md) tells how. A second build changes only the admission rule (under Held delivery). [Predictions](../paste/evidence/kernel-tty/prereg/README.md) · [results](../paste/evidence/kernel-tty/prototype/README.md) · [held variant predictions](../paste/evidence/kernel-tty/prereg-deferred/README.md) · [results](../paste/evidence/kernel-tty/prototype-held/README.md)

**Settings as pasted.** Nine real readers (`cat`, bash `read`, `read -s`, `read -e`, the bash editor, zsh `read`, ZLE, Python `input()`, Python readline) by 20 pastes: 180 cells, 2,700 trials, and three more per cell for the prototype. The five senders were plain write, VLNEXT, EXTPROC, the refusing filter and TIOCSTI injection; the best existing sender is not a sixth but the selection above. "Unsafe" means a line ran that the user did not submit.

| Sender | Literal | Refused | Altered | Interrupted | Unsafe | Stalled |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plain write | 70 | 0 | 79 | 3 | 22 | 6 |
| Refuse C0 controls except TAB and LF, and DEL | 34 | 135 | 6 | 0 | 5 | 0 |
| Best existing sender | 142 | 5 | 28 | 0 | 4 | 1 |
| Prototype (measured) | 142 | 5 | 28 | 0 | 4 | 1 |

The refusal row lets TAB and LF through, and its 5 unsafe cells are all LF: a pasted newline submitted a line in bash `read`, `read -s`, zsh `read`, Python `input()` and Python readline. A stricter policy, refuse every control byte and newlines for line readers, was not run. The prototype's one stalled cell is Python `input()` with NUL, and its four unsafe cells are zsh `read` with LF and Python readline with LF, CR and `^O`.

The best existing sender matches the prototype in all 180 cells, and only 142 are literal under either. Of the other 38, 33 are the reader's own interpretation (bash `read` drops a NUL, readline and ZLE turn CR into a newline) and 5 are refusals of lines over 4,095 bytes. OpenBSD has literal-next too but no equivalent of insertion. All three senders need the reader's own pty master, so none works over ssh or a nested multiplexer without a protocol change (read from source).

**Held delivery.** When the reader's queue is full, a paste waits and a settings change before the reader reads applies to it: in 44 of 120 timed attempts a change made after `write()` returned governed the result. We held a paste in a full queue, changed the reader's settings, and compared the existing senders over 1,026 cells (54 reader and change pairs by 19 pastes; the queue was full before sending in 17,442 of 17,442 trials). The 54 pairs are nine readers with six applicable conditions each: no change, plus five settings changes. The prototype ran the same cells at five queue levels, 5,130 in all, each three times on fresh terminals with the same outcome every time.

These are unweighted counts over deliberately chosen stress conditions. They establish whether a failure can occur and under which conditions, not how often users meet it; that frequency is not measured, in either direction. Each row counts 1,026 cells. The begun-line row is a distinct history even where its counts match the row above:

| Free room in the queue | Prototype literal | Prototype refused | Prototype unsafe | Best existing literal | Best existing unsafe |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0 (full) | 338 | 551 | 16 | 697 | 39 |
| 2 | 338 | 551 | 16 | 697 | 33 |
| 5 | 751 | 109 | 21 | 765 | 27 |
| 5, begun line | 751 | 109 | 21 | 765 | 27 |
| 9 | 756 | 83 | 24 | 765 | 24 |

The prototype was literal in 127 cells where the best existing sender was not and refused 882 where that sender was literal. Its reductions in unsafe outcomes came only from refusal: 52 cells unsafe under the best existing sender were refused, and none became literal. These figures measure this contract's admission rule, not literal insertion. The held variant changes only that rule: it admits a canonical paste when the begun line plus the paste fits in 4,095 bytes and holds it until the reader has made room. It is 69 changed lines on top of the prototype's 506, with no spill storage, foreground check or operation status. Its outcomes were predicted before the build and were right in all 1,409 cells measured (the 1,403 the prototype refused and 6 split-newline controls); the cheap stand-in, a sender that writes after the reader has drained the queue, was right in all 1,403 of the first kind. The other 3,721 cells are the prototype's, not rerun. Paired by cell with the best existing sender, over all five levels:

| Best existing sender was | Cells | Held variant literal | Altered | Stalled | Unsafe |
| --- | ---: | ---: | ---: | ---: | ---: |
| Literal | 3,689 | 3,669 | 14 | 0 | 6 |
| Altered | 1,103 | 303 | 800 | 0 | 0 |
| Interrupted | 26 | 20 | 6 | 0 | 0 |
| Stalled | 162 | 126 | 6 | 30 | 0 |
| Unsafe | 150 | 22 | 8 | 0 | 120 |
| All cells | 5,130 | 4,140 | 834 | 30 | 126 |

The variant refuses none, against the prototype's 1,403, and is literal in 4,140 cells against 2,934 and the existing sender's 3,689. It gains 471 literal cells and loses 20 (same-version subset: 267 and 10); unsafe cells fall from 150 to 126 (prototype 98). All the losses are Python readline with canonical mode turned off: 14 become altered and 6 unsafe (LF, CR and `^O`, which the existing sender's stray quote byte had protected).

So built narrowly, literal insertion beat the existing sender on this stress grid (more literal cells, no refusals, fewer unsafe cells overall) at the cost of six Python readline regressions. A full design, with operation tracking and foreground protection, was not built, and this prototype's size says nothing about its cost. Not settled: how often real pastes meet a near-full queue (not measured), retirement in an open population (still about 0), the guarantees only the application can give (interpretation, interaction identity, authorization at effect, completion reporting). A held paste has no timeout.

- **Prediction against outcome.** Of the 3,902 accepted cells (ordinary and held pooled: 3,727 + 175), the pre-build prediction named the wrong reader outcome in 83, and its contract-adjusted version (D1) was wrong in 0 of 3,523 where it predicts (3,348 held + 175 ordinary) and abstained in 379 held cells; [the case study](predicting-an-interface-before-it-exists.md) gives the accounting.
- **Python readline.** After it leaves canonical mode, readline acts on a delivered LF, CR or `^O`: unsafe wherever the prototype accepted them, as predicted, and in 9 of 9 trials of a supplementary arm. Delivering a byte without tty interpretation does not stop the line editor interpreting it.
- **Split newline.** In 6 cells a pasted newline is split by the reader's switch into canonical mode, and the contract does not say whether the pushed prefix holding a literal newline commits a line. The leftover bytes ran as a command; the prediction and a stand-in that sets EXTPROC afterwards said altered. We classify them as contract underspecified.

One VM, one kernel build, nine readers, short synthetic pastes on a stress grid. The operation path stays the priority: even perfect literal delivery leaves those guarantees unsolved (a pasted CR still reaches readline as Enter). But this result reopens literal input as a candidate. We said we would reconsider a kernel facility when it demonstrated service benefit; on a constructed grid that is now partly met, and we are reconsidering. We have not decided either way. This is a priority judgment under the contracts below, not a finding that a literal control byte is worthless.

[Cells](../paste/evidence/kernel-tty/literal-cells.tsv) (matrix rows count trials, three per cell; `derived` rows count cells) · [held cells](../paste/evidence/kernel-tty/literal-held.tsv) (one letter per paste: L literal, R refused, A altered, I interrupted, U unsafe, S stalled; pastes in the order text, lf, nul, ctrl-c, d, o, q, r, s, u, v, w, z, ctrl-backslash, del, cr, tab, esc-end-marker, high-0x83) · prototype cells, [ordinary](../paste/evidence/kernel-tty/prototype/cells-ordinary.tsv) and [held](../paste/evidence/kernel-tty/prototype/cells-held.tsv) · [the prototype](../paste/experiments/operation-model/literal-prototype/README.md) · [`literal.py`](../paste/experiments/operation-model/literal.py) (`c_vlnext`, `c_extproc`, `c_broker`, `judge`, `derive`) · [`held.py`](../paste/experiments/operation-model/held.py) (`run_trial`, `send_extproc`, `derive`) · [`bsdliteral.c`](../paste/experiments/operation-model/bsdliteral.c)

## How the architectures compare

We compared four architectures with today's: repairs that keep the tty interface and byte stream (tty repairs); an unconstrained reference design with free adoption (reference design); replacing the byte stream with operations (operations only); and the repaired old path and the operation path side by side permanently (hybrid). On capability, by deduction, hybrid contains tty repairs for unchanged readers and the reference design for cooperating chains, provided the system reliably selects the path and the two paths cannot interfere. On capability, operations only is never above hybrid and equals it for any open population, because the unchanged tail never retires. These comparisons leave out what keeping two paths costs, and cost cannot be ranked: adapter, translator, path-selection and adoption costs are unmeasured. Path selection is itself an interface problem the model does not exercise, taken up under What comes next.

In the model, each of four capabilities is necessary: operation boundaries, lifetime enforcement, validation at the effect, and completion evidence. Removing any one breaks at least one judgment that no other capability recovers, across 26 histories. The model's operation ran unchanged (26 of 26 histories) through real OpenSSH 10.2 in band, through tmux 3.6 in band once its `allow-passthrough` option is on, and through all 11 routes (tmux, Screen, Zellij, ssh, and ssh with tmux) on a unix socket beside the terminal. In band through default tmux, Screen and Zellij it fails only because replies cannot get out. The first benefit needs a sender and one receiving application and no multiplexer or ssh code: on ssh, a pasted CR `~` `.` (OpenSSH's disconnect escape) ends the connection in band and is applied as data as an operation. One run per cell, loopback ssh, a harness in place of a terminal emulator. [Cooperation table](../paste/evidence/kernel-tty/cooperation.tsv) · [capability table](../paste/evidence/kernel-tty/capabilities.tsv) · [`reference/cooperation.py`](../paste/experiments/operation-model/reference/cooperation.py) (`history`, `downonly`) · [`reference/ablate.py`](../paste/experiments/operation-model/reference/ablate.py) (`AbSession`) · [`run-e5b.sh`](../paste/experiments/operation-model/run-e5b.sh)

## What retiring would take

We counted 239 mechanisms, 8,740 cited lines, in 19 terminals, multiplexers, shells, line editors and OpenSSH that exist because the byte stream loses information; each row cites a file and line range at a pinned upstream commit. Under the reference design with full adoption, 62% of them (149 of 239) would be unnecessary:

| What the reference design does with the mechanism | Mechanisms | Lines |
| --- | ---: | ---: |
| Disappears | 149 | 4,870 |
| Migrates to a shared session or the application | 80 | 3,695 |
| Intrinsic: remains whatever is built | 10 | 175 |
| Total | 239 | 8,740 |

This classifies existing machinery; it does not price the replacement or the migrated work. A kernel literal facility reaches far fewer rows. Against its contract (bytes inserted as data, no framing, no state), 5 rows (257 lines) concern the tty's reading of pasted bytes: xterm's STTY control set and VLNEXT-prefix mode, and the tty-level entries in the control filters of xterm, Ghostty and Alacritty. The other 234 guard framing, state, queries, timing, recipient binding or the reader's own interpretation, which insertion leaves alone.

| Design | Open population (unchanged senders, BSD and macOS, old kernels, ssh) | Closed local Linux stack |
| --- | --- | --- |
| Literal insertion | 0 of 239 mechanisms (the 5 rows are gated, not deleted) | 1 of 239 mechanisms (0.4%), 66 of 8,740 lines (0.8% of lines) |
| Operation path (reference design) | Legacy machinery stays while unchanged programs exist (deduced, not counted) | 149 of 239 mechanisms (62%), 4,870 of 8,740 lines (56%), estimated unnecessary under full adoption |

For literal insertion the kernel alone retires nothing, the one row appears only once terminals also adopt it, and multiplexers and shells add none. The reference design replaces much more functionality than literal insertion, so its larger ceiling is partly scope and not merit. Retirement also measures gross displacement, not net cost: the new machinery each design introduces is not counted.

The literal-insertion row is xterm's STTY set, and only if the terminal accepts that readers act on controls, because it cannot tell `cat` from readline. xterm also ships on BSD and macOS, and sshd writes the remote pty with no literal designation. Of the row calls, 211 are read from source, 17 measured, 10 deduced and 1 open; none was checked with a maintainer. [Table](../paste/evidence/kernel-tty/retirement.tsv) (`reference_design` is the first table; `open_population` and `closed_linux_stack` are the literal facility's effect; `lost_information` and `counterfactual_class` let a maintainer dispute a row)

## Four service contracts

Silently stripping a byte is not refusal under any contract, and refusing everything is safe trivially, so refusals are counted beside work retired. In the incident that started this, refusing a paste with a stray U+0003 (Ctrl+C) protects the user, but the copied text still does not arrive.

- **Safe**
  - **Requires.** Explicit refusal is permitted
  - **Literal input, held delivery.** Not met by insertion alone: the held variant leaves 126 unsafe cells of 5,130 (best existing sender 150), in readers that act on a delivered byte (Python readline, zsh `read`) and in six split-newline cells. Refusing every control byte and newlines for line readers would meet it (deduced; the measured refusal let LF through and left 5 unsafe cells)
- **Faithful**
  - **Requires.** Accepted content arrives unchanged
  - **Literal input, held delivery.** At the full queue the held variant is literal in 828 of 1,026 cells; the rest are the reader's own interpretation
- **Available**
  - **Requires.** Legitimate requests normally succeed
  - **Literal input, held delivery.** Not met behind a full queue by the prototype's immediate refusal (551 of 1,026 cells; 1,403 of 5,130 over five levels); met by the held variant, which refused none. Refusing C0 controls except TAB and LF, and DEL refuses 135 of 180 matrix cells and 810 of 1,026 held
- **Literal**
  - **Requires.** Any supported content is deliverable as data
  - **Literal input, held delivery.** Met where accepted: a pasted `^S` arrived literally in all 77 accepted cells (the pre-build prediction said stall)

## What would change the answer

We will reconsider a kernel facility when it demonstrates compatibility benefit, service availability or retired maintenance work that justifies its cost. Observations that would change the answer; the Literal input one is partly made:

- Writer attribution: an unchanged writer on the existing output stream whose request cannot be attributed reliably without kernel support, under a real emulator and load.
- Generation: a material population of unchanged readers whose paste bytes sit in a kernel queue across a foreground change.
- Record queue: a cooperating reader reachable only through its tty, or typed keys and paste records on separate channels whose order matters, such as a paste followed at once by Enter.
- Literal input: a deferred-admission variant has measured gains on a constructed grid. Open: pastes measured to land often near a full queue; a maintainer of a Linux-only terminal or multiplexer who would delete, not narrow, a control filter; a literal designation that crosses ssh; or a judgment that literal control bytes in command lines are worth it.
- Against the operation path: finding that an operation cannot reach a terminal on another host or operating system unless the multiplexers and ssh in between are changed, and that those changes are larger or less welcome than the small adapters we estimated (by analogy 50 to 150 lines of Rust for Zellij, 150 to 300 of C for tmux; not built); or an adopter whose cost exceeds the benefit. Then tty repairs alone win.

Compatibility for existing applications stays for the foreseeable future. When the old path could retire is still to be investigated; permanent coexistence is not a requirement.

## What comes next

No adopter, prototype or further design work on the operation path is planned. Before spending on an adopter we tested whether the operation path reaches a real terminal across a real deployment boundary, including how the session selects between the operation path and the old one. The test covered:

- a legacy program, or a prompt in mid-transition, swallowing an in-band operation sequence;
- a paste firing twice when an operation falls back to the old path;
- cross-channel order: a paste followed at once by Enter;
- keeping a paste with the interaction it was meant for.

A side channel carried an operation from WezTerm on Windows into WSL, directly and through Zellij, with no wrong recipient, duplicate, silent loss or false completion, in automated trials and with keys pressed by hand. Official Zellij 0.46.0 gave the same results as a patched fork (0.46.0 plus 279 commits, 78f82c29), except that it refused more of the pastes made right after a pane switch: 41 of 60 against 27, none delivered to the wrong pane. In-band frames cannot cross the console host bundled with WezTerm 20240203, an older build that drops the first 256 bytes of any input frame longer than 256 bytes and passes the rest on as typed text. Current console host builds pass such frames both ways when measured on their own; no route through one was run end to end. A WezTerm mux domain inside WSL carries them intact. Cross-channel order failed. An Enter pressed together with the paste chord, with Ctrl or Shift still held, missed the sender's hold, which covered only Enter without modifiers, and overtook the paste, which then expired. [Results](../paste/evidence/kernel-tty/reach/README.md)

By the decision rule set before the test, that failure sends the work back to the session-interface design, which has to decide where Enter waits behind a paste: the application submits on a byte, while a terminal's key bindings see keys. An amended sender held every key that produces CR or LF, and with keys pressed by hand every Enter then waited for its paste, in 18 of 18 tries, directly and through official Zellij. Read as written, the amendment's rule still returns the work to design, because one survey check unrelated to the operation path missed its prediction and the freeze had not exempted it. Otherwise the next step would have been a small Zellij prototype for pastes right after a pane switch, which we decided not to build: those refusals cost availability, not safety.
