# What the kernel could do for a paste

Should Linux add something to its terminal layer so that pasted text arrives intact, at the right program, as data? Not yet. None of the four facilities we evaluated offers enough demonstrated benefit to justify a permanent kernel interface: existing mechanisms provide much of their service, and the remaining guarantees need the application's cooperation. We propose developing the application interface first, in which a paste travels as an identified operation that the application checks and acknowledges, while conventional paste handling keeps improving for programs that cannot change. [From a PDF to the kernel](from-a-pdf-to-the-kernel.md) tells how we got here.

## What this rests on

We evaluated four proposals through existing primitives, userspace implementations, experiments and deductions, and say which: "measured in N trials", "read from source", "deduced, not built". Only literal input was built, in a VM as a research instrument and not for upstream; the other three stay unbuilt. Experiments ran on stock Linux v6.18 (v7.4-rc7 where stated) and OpenBSD 7.7. "The model" is a reference implementation of the operation path in [`paste/experiments/operation-model/reference/`](../paste/experiments/operation-model/reference/), not a real system. The result decides where to spend effort next; it does not show that today's tty interface is adequate. A separate `n_tty` EXTPROC defect, reported with [a patch](https://lore.kernel.org/all/20261218000214.3642672-1-elias.kunnas@gmail.com/), is not part of these results. [`scripts/check-kernel-page.py`](../scripts/check-kernel-page.py) recomputes this page's numbers from the tables, except trial counts and cell counts that come from raw rows not in git; the script lists them.

Terms. The **tty** is the kernel's terminal device; a **pty** is its pseudo-terminal pair: a terminal or multiplexer writes pasted bytes to the master end and the program (the "reader") reads them from the slave end. In **canonical mode** the tty edits one line (at most 4,095 bytes) before the reader sees it; line editors such as readline and zsh's ZLE use noncanonical mode and interpret keys themselves. **Bracketed paste** wraps pasted text in start and end markers. **VLNEXT** (normally Ctrl+V) makes the next byte data, but Linux honours it only in canonical mode with `IEXTEN` on and `EXTPROC` off, and `ISTRIP` and `IUCLC` still change the quoted byte ([man-page check](../paste/reports/linux-man-pages.md)). **EXTPROC** ("external processing") tells the tty that a program outside it does the input processing, so control bytes reach the reader as data, with exceptions: a pasted `^S` still stops output while flow control (`IXON`) is on, and the reader can save, restore or clear the setting. The kernel interprets bytes written to a pty master when its input worker runs, not when `write()` returns, so the settings in force then govern.

## The four proposals

| Proposal | What an existing mechanism achieved | What only the kernel would add |
| --- | --- | --- |
| Property store: the tty owns terminal modes (paste, mouse, focus) | A userspace service on the output path: correct state at the first painted frame | Writer identity for unchanged programs that lose the foreground within the service's read latency (deduced) |
| Foreground generation: drop a paste if the foreground changed since it was sent | A private endpoint per instance plus validation by the application: no wrong effect in 115 runs | Protection for bytes already queued in the kernel, for a reader that takes no endpoint (deduced) |
| Record input: a paste is one framed unit in the tty | A `SOCK_SEQPACKET` socket and a short adapter gave most clauses; empty and oversized records need handling | Reach to a reader with only its tty; kernel order of keys and records (populations unmeasured) |
| Literal input: the kernel inserts pasted bytes as data | VLNEXT or EXTPROC for the one paste: the prototype's outcome in all 180 reader and paste cells, 142 of them literal | Over five queue levels, 127 of 5,130 held cells literal that the best existing sender missed, for 882 refused that it delivered literally (prototype, measured) |

### Property store

vim 9.1 leaves mouse and focus reporting on after SIGKILL, SIGSTOP and an ssh drop, and a program that sets bracketed paste once and restores it at exit had it wrong at the first painted frame in 12 of 12 suspend and resume cycles. A small service on the output path (`Ownerd`, under 60 lines) closes the process-death failures. It misattributes when the foreground changed before it read: the shell's hand-off write was charged to the job (12 of 12 wrong), a stopping program's request to the shell (30 of 30). Requests tagged with the sender's process group were wrong 0 of 12 and 0 of 30. In 4,000 randomised model steps, a service one frame late painted 1,998 wrong first frames; one that reads the foreground group before forwarding painted none. No real program tested (vim, less, tmux, ssh) is in the class a kernel store would help. One run per history; hand-offs for bash only. [Table](../paste/evidence/kernel-tty/properties.tsv) · [`props/real.py`](../paste/experiments/operation-model/props/real.py) (`Ownerd`) · [`props/model.py`](../paste/experiments/operation-model/props/model.py) (`fuzz`)

### Foreground generation

A paste can reach the wrong program when the foreground changes while it waits. On stock v6.18 we replayed histories in which the recipient exits and a successor takes the tty, a child takes the foreground and gives it back, the job is suspended and resumed, or a new prompt looks the same. Each of the 138 cells ran 5 times with the same result every time; 18 further combinations do not apply to their path (a message channel, for example, carries no suspend key) and were not run. A wrong effect is a paste applied to a recipient or interaction the user did not authorise. Reclamation means nothing of a paste outlives its recipient. An endpoint is the channel a paste travels on to a program; validation is the application's check, when it applies the paste, that the recipient and interaction are the authorised ones.

The endpoint comparison is controlled: the same 23 histories, 5 runs each, with and without validation.

| Endpoint | Validates at effect | Wrong effects | Delivered to its recipient | Histories violating reclamation |
| --- | --- | ---: | ---: | ---: |
| Private (one per program instance) | yes | 0/115 | 65/115 | 0/23 |
| Private | no | 20/115 | 65/115 | 0/23 |
| Shared (one for the view) | yes | 0/115 | 25/115 | 12/23 |
| Shared | no | 80/115 | 25/115 | 12/23 |

Three properties separate. Isolation reduces exposure: without validation a private endpoint had 20 wrong effects, all a new prompt in the same recipient, and a shared one 80. Validation at the effect removed the rest in these histories. A lifetime per instance gives reclamation: a private endpoint closes with its instance, while on a shared channel the next reader got the paste in 12 of 23 histories, validating or not. Shared with validation has as few wrong effects but is not as safe: in those histories another reader received the paste, a disclosure that a later refusal cannot undo. It also delivered the paste to its recipient in 25 runs against 65, because a child or successor refused it first.

The other bindings did worse. A relay, which holds the paste and watches the foreground group, had a wrong effect in 35 of 130 runs: exec 5, a child in the same group 5, a prompt that looks the same 20, a successor reading first 5. It enforced only by flushing the whole queue, losing 45 pastes the endpoint delivered. A plain tty: 60 of 100. A kernel generation, modelled over the plain-tty traces, would prevent the wrong effect in 7 of the 12 cells that had one, miss the other 5, and refuse a correct delivery in 2 further cells, because it binds an activation, not a recipient. Not built: a relay that writes only to a reader already blocked in `read`. [Table](../paste/evidence/kernel-tty/endpoint-binding.tsv) · [`e3.py`](../paste/experiments/operation-model/e3.py) (`expiry`, `handoff`, `suspend`, `prompts`) · [`generation.py`](../paste/experiments/operation-model/generation.py) (`evaluate`)

### Record input

On Linux 6.18 and OpenBSD 7.7 a `SOCK_SEQPACKET` socket gave most of the record contract by itself: nothing published when the source faults mid-copy, queued records that no reader-side tty operation can discard, and a sender that sees the reader close. Keys and records on one channel kept sent order in 300 of 300 trials. The 30-line adapter turned `MSG_TRUNC` into an explicit truncation flag, but three cases stay with the caller. An empty record reads as 0, the same as end of input, on Linux, and never arrives on OpenBSD, so a record format has to avoid empty records. A record larger than the reader's buffer loses its excess unless the reader checks for truncation. Records are capped at 212,960 bytes on Linux and 32,768 on OpenBSD.

OpenBSD's remote mode (`TIOCREMOTE`) returns a short count at 8,191 bytes, so a writer that does not check it cuts the record. Separately, it publishes a 99-byte record when the source faults, and loses a queued record to all five reader-side operations tried. Linux has no record mode, and no carrier binds a record to its recipient. Single runs per cell. [Table](../paste/evidence/kernel-tty/records.tsv) · [`record_compare.py`](../paste/experiments/operation-model/record_compare.py) (`cell_rows`)

### Literal input

A sender holding the reader's pty master can write plainly (what terminals do), quote each special byte with VLNEXT, or set EXTPROC for the one paste. The best existing sender quotes for line readers, sets EXTPROC for raw editors, and refuses where neither delivers. Kernel insertion inserts the bytes as data whatever the settings. We built it in a VM as a research instrument to the contract below (bytes inserted as data, no framing, no state kept for the reader, refusal when a canonical-mode line has no room), and measured it against predictions made beforehand. "M" is the insertion model, deduced from what the existing senders delivered and public before the build. D1 is M adjusted by the contract. D1, the trials and the analysis were frozen by hash before the runs but published with the results, so their priority rests on this repository's history. [Predictions](../paste/evidence/kernel-tty/prereg/README.md) · [results](../paste/evidence/kernel-tty/prototype/README.md)

**Settings as pasted.** Nine real readers (`cat`, bash `read`, `read -s`, `read -e`, the bash editor, zsh `read`, ZLE, Python `input()`, Python readline) by 20 pastes: 180 cells, 2,700 trials (five senders, three repetitions), and three more per cell for the prototype. "Unsafe" means a line ran that the user did not submit.

| Sender | Literal | Refused | Altered | Interrupted | Unsafe | Stalled |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plain write | 70 | 0 | 79 | 3 | 22 | 6 |
| Refuse C0 controls except TAB and LF, and DEL | 34 | 135 | 6 | 0 | 5 | 0 |
| Best existing sender | 142 | 5 | 28 | 0 | 4 | 1 |
| Prototype (measured) | 142 | 5 | 28 | 0 | 4 | 1 |

The refusal row lets TAB and LF through, and its 5 unsafe cells are all LF: a pasted newline submitted a line in bash `read`, `read -s`, zsh `read`, Python `input()` and Python readline. A stricter policy, refuse every control byte and newlines for line readers, was not run.

The best existing sender matches the prototype in all 180 cells, and only 142 are literal under either. Of the other 38, 33 are the reader's own interpretation (bash `read` drops a NUL, readline and ZLE turn CR into a newline) and 5 are refusals of lines over 4,095 bytes. OpenBSD has literal-next too but no equivalent of insertion. All three senders need the reader's own pty master, so none works over ssh or a nested multiplexer without a protocol change (read from source).

**Held delivery.** When the reader's queue is full, a paste waits and a settings change before the reader reads applies to it: in 44 of 120 timed attempts a change made after `write()` returned governed the result. We held a paste in a full queue, changed the reader's settings six ways (and once not at all), and compared the existing senders over 1,026 cells (54 reader and change pairs by 19 pastes; the queue was full before sending in 17,442 of 17,442 trials). The prototype ran the same cells at five queue levels, 5,130 in all, each three times on fresh terminals with the same outcome every time. Cells of 1,026 at each level; the best existing sender and M are the published Linux 6.18 columns. A begun line at 5 free changes none of these counts:

| Free room in the queue | Prototype literal | Prototype refused | Prototype unsafe | Best existing literal | Best existing unsafe | M literal | M unsafe |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 (full) | 338 | 551 | 16 | 697 | 39 | 804 | 24 |
| 2 | 338 | 551 | 16 | 697 | 33 | 804 | 24 |
| 5 | 751 | 109 | 21 | 765 | 27 | 810 | 24 |
| 9 | 756 | 83 | 24 | 765 | 24 | 810 | 24 |

Paired by cell, the best existing sender's outcome (rows) against the prototype's (columns), over all five levels:

| Best existing sender was | Cells | Prototype literal | Refused | Altered | Stalled | Unsafe |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Literal | 3,689 | 2,807 | 882 | 0 | 0 | 0 |
| Altered | 1,103 | 30 | 404 | 669 | 0 | 0 |
| Interrupted | 26 | 10 | 12 | 4 | 0 | 0 |
| Stalled | 162 | 87 | 53 | 2 | 20 | 0 |
| Unsafe | 150 | 0 | 52 | 0 | 0 | 98 |
| All cells | 5,130 | 2,934 | 1,403 | 675 | 20 | 98 |

It is literal in 127 cells where the best existing sender was not, and refuses 882 where that sender was literal. Every measured reduction in unsafe outcomes comes from refusing the operation: 52 cells unsafe under the best existing sender are refused, 0 became literal, and 0 cells that were literal became unsafe.

- **Availability, where M missed.** Built to the contract, the prototype refuses a paste that a canonical-mode reader has no room for, and M had no such limit. It refused 1,403 of 5,130 cells, and M had predicted a reader outcome for every one. Built as specified, literal insertion trades availability for safety.
- **Interpretation, where M was nearly right.** When the prototype accepted a paste, M named the wrong reader outcome in 83 of 3,902 cells: 77 pasted `^S`, where M said stall and the contract delivers it literally (no trial stopped output), and 6 split-newline cells. D1 was wrong in 0 of 3,523 accepted cells where it makes a prediction; it makes none in 379. By source of prediction, D1 was right in 3,271 of 3,271 held cells copied from M, 1,403 of 1,403 refusals from the admission rule and 77 of 77 flow-control bypasses; the cells share a few causal mechanisms, so this is not a general accuracy rate for predicting kernel changes ([by source](../paste/evidence/kernel-tty/prototype/README.md#d1-by-the-source-of-its-prediction)). EXTPROC set after the change, a cheap stand-in, was wrong in 6 of 3,727 accepted held cells, the same 6.
- **Python readline.** After it leaves canonical mode, readline acts on a delivered LF, CR or `^O`. At the full queue and at 2 bytes free the best existing sender delivers all three literally and the prototype refuses all three. At 5 free (with or without a begun line) the prototype refuses LF and is unsafe on the other two, and the best existing sender is unsafe on all three. At 9 free both are unsafe on all three. Where the prototype accepts them they ran as unsafe, as M said, and a supplementary arm gave unsafe in 9 of 9 trials. Where the best existing sender is literal, its VLNEXT byte survives and readline honours it as its own quote key. Delivering a byte without tty interpretation does not stop the line editor interpreting it.
- **Split newline.** In 6 cells a pasted newline is split by the reader's switch into canonical mode, and the contract does not say whether the pushed prefix holding a literal newline commits a line. The prototype ran the leftover bytes as a command; M and the stand-in said altered. We classify them as contract underspecified.

The error in M was a property it did not represent, admission, not reader interpretation: D1's admission rule predicted all 1,408 refusals and no other cell, and the cheap stand-in predicted interpretation almost exactly. One VM, one kernel build, nine readers, short synthetic pastes. The held cells are a constructed matrix, not a sample of real pastes: the counts are exact for it, and how often real pastes fall into each cell, such as within their own length of a full queue, is not measured. The decision does not change, and the measurement, if anything, reinforces it: insertion adds far fewer literal cells than it costs in refusals. This is a priority judgment under the contracts below, not a finding that a literal control byte is worthless.

[Cells](../paste/evidence/kernel-tty/literal-cells.tsv) (matrix rows count trials, three per cell; `derived` rows count cells) · [held cells](../paste/evidence/kernel-tty/literal-held.tsv) (one letter per paste: L literal, R refused, A altered, I interrupted, U unsafe, S stalled; pastes in the order text, lf, nul, ctrl-c, d, o, q, r, s, u, v, w, z, ctrl-backslash, del, cr, tab, esc-end-marker, high-0x83) · prototype cells, [ordinary](../paste/evidence/kernel-tty/prototype/cells-ordinary.tsv) and [held](../paste/evidence/kernel-tty/prototype/cells-held.tsv) · [the prototype](../paste/experiments/operation-model/literal-prototype/README.md) · [`literal.py`](../paste/experiments/operation-model/literal.py) (`c_vlnext`, `c_extproc`, `c_broker`, `judge`, `derive`) · [`held.py`](../paste/experiments/operation-model/held.py) (`run_trial`, `send_extproc`, `derive`) · [`bsdliteral.c`](../paste/experiments/operation-model/bsdliteral.c)

## How the architectures compare

We compared today (T); repairs that keep the tty interface and byte stream (K); an unconstrained reference design with free adoption (R); replacing the byte stream with operations (N); and H, the repaired old path and the operation path side by side permanently. On capability, by deduction, H contains K for unchanged readers and R for cooperating chains, provided the system reliably selects the path and the two paths cannot interfere. On capability, N is never above H and equals it for any open population, because the unchanged tail never retires. These comparisons leave out what keeping two paths costs: selection, timing and the complexity of maintaining both can themselves constrain service. Cost cannot be ranked: adapter, translator, path-selection and adoption costs are unmeasured.

Path selection is itself an interface problem that the model does not exercise: how the session learns that the displayed interaction supports operations, what happens when that support disappears, and whether an operation already tried on one path may fall back to the other without a double or lost effect. The next experiment includes it.

In the model, each of four capabilities is necessary: operation boundaries, lifetime enforcement, validation at the effect, and completion evidence. Removing any one breaks at least one judgment that no other capability recovers, across 26 histories. The model's operation ran unchanged (26 of 26 histories) through real OpenSSH 10.2 in band, through tmux 3.6 in band once its existing `allow-passthrough` option is on, and through all 11 routes (tmux, Screen, Zellij, ssh, and ssh with tmux) on a unix socket beside the terminal. In band through default tmux, Screen and Zellij it fails only because replies cannot get out. The first benefit needs a sender and one receiving application and no multiplexer or ssh code: on ssh, a pasted CR `~` `.` (OpenSSH's disconnect escape) ends the connection in band and is applied as data as an operation. One run per cell, loopback ssh, a harness in place of a terminal emulator. [Cooperation table](../paste/evidence/kernel-tty/cooperation.tsv) · [capability table](../paste/evidence/kernel-tty/capabilities.tsv) · [`reference/cooperation.py`](../paste/experiments/operation-model/reference/cooperation.py) (`history`, `downonly`) · [`reference/ablate.py`](../paste/experiments/operation-model/reference/ablate.py) (`AbSession`) · [`run-e5b.sh`](../paste/experiments/operation-model/run-e5b.sh)

## What retiring would take

We counted 239 mechanisms, 8,740 cited lines, in 19 terminals, multiplexers, shells, line editors and OpenSSH that exist because the byte stream loses information; each row cites a file and line range at a pinned upstream commit. Under the reference design with full adoption, 62% of them (149 of 239) would be unnecessary:

| What the reference design does with the mechanism | Mechanisms | Lines |
| --- | ---: | ---: |
| Disappears | 149 | 4,870 |
| Migrates to a shared session or the application | 80 | 3,695 |
| Intrinsic: remains whatever is built | 10 | 175 |
| Total | 239 | 8,740 |

This classifies existing machinery; it does not price the replacement or the migrated work. A kernel literal facility reaches far fewer rows. Against its contract (bytes inserted as data, no framing, no state), 5 rows (257 lines) concern the tty's reading of pasted bytes: xterm's STTY control set and VLNEXT-prefix mode, and the tty-level entries in the control filters of xterm, Ghostty and Alacritty. The other 234 guard framing, state, queries, timing, recipient binding or the reader's own interpretation, which insertion leaves alone.

| Adoption | Open population (unchanged senders, BSD and macOS, old kernels, ssh) | Closed local Linux stack |
| --- | --- | --- |
| Kernel only | 0 of 239 rows | 0 |
| plus terminals | 0 (the 5 rows are gated, not deleted) | 1 row, 66 lines (0.8%) |
| plus multiplexers, then shells | 0 more | 0 more |

The one row is xterm's STTY set, and only if the terminal accepts that readers act on controls, because it cannot tell `cat` from readline. xterm also ships on BSD and macOS, and sshd writes the remote pty with no literal designation. Of the row calls, 211 are read from source, 17 measured, 10 deduced and 1 open; none was checked with a maintainer. [Table](../paste/evidence/kernel-tty/retirement.tsv) (`reference_design` is the first table; `open_population` and `closed_linux_stack` are the literal facility's effect; `lost_information` and `counterfactual_class` give each row's cause and why the mechanism exists, so a maintainer can dispute either)

## Four service contracts

Silently stripping a byte is not refusal under any contract, and refusing everything is safe trivially, so refusals are counted beside work retired. In the incident that started this, refusing a paste with a stray U+0003 protects the user, but the copied text still does not arrive.

| Contract | Requires | Literal input, held delivery |
| --- | --- | --- |
| Safe | Explicit refusal is permitted | Not met by insertion alone: 16 unsafe cells at the full queue (best existing sender 39), all in readers that act on a delivered byte (Python readline, zsh `read`); over five levels the 52 unsafe cells it removed it refused. Refusing every control byte, and newlines for line readers, would meet it (deduced; the measured refusal let LF through and left 5 unsafe cells) |
| Faithful | Accepted content arrives unchanged | At the full queue the prototype is literal in 338 of the 475 cells it accepts; the rest are the reader's own interpretation |
| Available | Legitimate requests normally succeed | Not met behind a full queue: the prototype refused 551 of 1,026 cells (1,403 of 5,130 over five levels), and M had predicted a reader outcome for all of them. Refusing C0 controls except TAB and LF, and DEL refuses 135 of 180 matrix cells and 810 of 1,026 held |
| Literal | Any supported content is deliverable as data | Met where accepted: a pasted `^S` arrived literally in all 77 accepted cells (M said stall) |

## What would change the answer

We will reconsider a kernel facility when it demonstrates compatibility benefit, service availability or retired maintenance work that justifies its cost. Observations that would change the answer, none yet made:

- Writer attribution: a real unchanged program that writes a mode request and loses the foreground within the service's read latency, under a real emulator and load.
- Generation: a material population of unchanged readers whose paste bytes sit in a kernel queue across a foreground change.
- Record queue: a cooperating reader reachable only through its tty, or typed keys and records that must keep kernel order.
- Literal input: a maintainer of a Linux-only terminal or multiplexer who would delete, not narrow, a control filter; a literal designation that crosses ssh; pastes measured to land often near a full queue; or a judgment that literal control bytes in command lines are worth it.
- Against the operation path: failing to reach a terminal on another host or operating system without intermediary code (by analogy 50 to 150 lines of Rust for Zellij, 150 to 300 of C for tmux; not built), or an adopter whose cost exceeds the benefit. Then repairs alone (K) win.

Compatibility for existing applications stays for the foreseeable future. When the old path could retire is still to be investigated; permanent coexistence is not a requirement.

## What comes next

We will test whether the operation path reaches a real terminal across a real deployment boundary, including how the session selects between the operation path and the old one, before spending on an adopter.
