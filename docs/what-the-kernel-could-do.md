# What the kernel could do for a paste

Should Linux add something to its terminal layer so that pasted text arrives intact, at the right program, as data? Not yet. None of the four facilities we evaluated offers enough demonstrated benefit to justify a permanent kernel interface: existing mechanisms provide much of their service, and the remaining guarantees need the application's cooperation. We propose developing the application interface first, in which a paste travels as an identified operation that the application checks and acknowledges, while conventional paste handling keeps improving for programs that cannot change. [From a PDF to the kernel](from-a-pdf-to-the-kernel.md) tells how we got here.

## What this rests on

No kernel facility was built. We evaluated four proposals through existing primitives, userspace implementations, experiments and deductions, and say which: "measured in N trials", "read from source", "deduced, not built". Experiments ran on stock Linux v6.18 (v7.4-rc7 where stated) and OpenBSD 7.7. "The model" is a reference implementation of the operation path in [`paste/experiments/operation-model/reference/`](../paste/experiments/operation-model/reference/), not a real system. The result decides where to spend effort next; it does not show that today's tty interface is adequate. A separate `n_tty` EXTPROC defect, reported with [a patch](https://lore.kernel.org/all/20261218000214.3642672-1-elias.kunnas@gmail.com/), is not part of these results. [`scripts/check-kernel-page.py`](../scripts/check-kernel-page.py) recomputes this page's numbers from the tables, except trial counts and cell counts that come from raw rows not in git; the script lists them.

Terms. The **tty** is the kernel's terminal device; a **pty** is its pseudo-terminal pair: a terminal or multiplexer writes pasted bytes to the master end and the program (the "reader") reads them from the slave end. In **canonical mode** the tty edits one line (at most 4,095 bytes) before the reader sees it; line editors such as readline and zsh's ZLE use noncanonical mode and interpret keys themselves. **Bracketed paste** wraps pasted text in start and end markers. **VLNEXT** (normally Ctrl+V) makes the next byte data, but Linux honours it only in canonical mode with `IEXTEN` on and `EXTPROC` off, and `ISTRIP` and `IUCLC` still change the quoted byte ([man-page check](../paste/reports/linux-man-pages.md)). **EXTPROC** ("external processing") tells the tty that a program outside it does the input processing, so control bytes reach the reader as data, with exceptions: a pasted `^S` still stops output while flow control (`IXON`) is on, and the reader can save, restore or clear the setting. The kernel interprets bytes written to a pty master when its input worker runs, not when `write()` returns, so the settings in force then govern.

## The four proposals

| Proposal | What an existing mechanism achieved | What only the kernel would add |
| --- | --- | --- |
| Property store: the tty owns terminal modes (paste, mouse, focus) | A userspace service on the output path: correct state at the first painted frame | Writer identity for unchanged programs that lose the foreground within the service's read latency (deduced) |
| Foreground generation: drop a paste if the foreground changed since it was sent | A private endpoint per instance plus validation by the application: no wrong effect in 115 runs | Protection for bytes already queued in the kernel, for a reader that takes no endpoint (deduced) |
| Record input: a paste is one framed unit in the tty | A `SOCK_SEQPACKET` socket and a short adapter gave most clauses; empty and oversized records need handling | Reach to a reader with only its tty; kernel order of keys and records (populations unmeasured) |
| Literal input: the kernel inserts pasted bytes as data | VLNEXT or EXTPROC for the one paste: insertion's deduced outcome in all 180 reader and paste cells, 142 of them literal | 12 held-delivery cells with no literal sender, plus up to 24 `^S` cells (deduced) |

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

A sender holding the reader's pty master can write plainly (what terminals do), quote each special byte with VLNEXT, or set EXTPROC for the one paste. The best existing sender quotes for line readers, sets EXTPROC for raw editors, and refuses where neither delivers. Kernel insertion, which would insert the bytes as data whatever the settings, is deduced from what those delivered.

**Settings as pasted.** Nine real readers (`cat`, bash `read`, `read -s`, `read -e`, the bash editor, zsh `read`, ZLE, Python `input()`, Python readline) by 20 pastes: 180 cells, 2,700 trials (five senders, three repetitions). "Unsafe" means a line ran that the user did not submit.

| Sender | Literal | Refused | Altered | Interrupted | Unsafe | Stalled |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plain write | 70 | 0 | 79 | 3 | 22 | 6 |
| Refuse C0 controls except TAB and LF, and DEL | 34 | 135 | 6 | 0 | 5 | 0 |
| Best existing sender | 142 | 5 | 28 | 0 | 4 | 1 |
| Kernel insertion (deduced) | 142 | 5 | 28 | 0 | 4 | 1 |

The refusal row lets TAB and LF through, and its 5 unsafe cells are all LF: a pasted newline submitted a line in bash `read`, `read -s`, zsh `read`, Python `input()` and Python readline. The safety deduction below uses a stricter policy that was not run: refuse every control byte, and newlines for line readers.

The best existing sender matches insertion in all 180 cells, and only 142 are literal under either. Of the other 38, 33 are the reader's own interpretation (bash `read` drops a NUL, readline and ZLE turn CR into a newline) and 5 are refusals of lines over 4,095 bytes. OpenBSD has literal-next too but no equivalent of insertion. All three senders need the reader's own pty master, so none works over ssh or a nested multiplexer without a protocol change (read from source).

**Held delivery.** When the reader's queue is full, a paste waits and a settings change before the reader reads applies to it: in 44 of 120 timed attempts a change made after `write()` returned governed the result. We held a paste in a full queue, changed the reader's settings six ways (and once not at all), and compared senders over 1,026 cells (54 reader and change pairs by 19 pastes; the queue was full before sending in 17,442 of 17,442 trials). Insertion was not built, so its column is a model: for each reader and paste it takes the outcome of the no-change control, the same reader and paste with no settings change, on the assumption that bytes delivered as data are interpreted there as they would be under insertion. That equivalence is not established directly. For it to hold, the reader must be in the same state when it reads, and the sender's encoding (the VLNEXT quote, EXTPROC) must make no difference to what the reader does; the control starts the reader under different settings and with a different sender, and a reader can depend on the history, not only the bytes. So every insertion figure below, gains and losses alike, is a model estimate under that assumption. The tables hold one outcome per cell; the per-trial transcripts behind each classification are not in git. The cheapest test we can name, not yet run: replay the same transitions with the paste written after the reader's change, with EXTPROC set for that write so the tty leaves the bytes alone, and compare the reader's outcome with the control's. That tests the equivalence at the reader, not a built facility.

- The best existing sender is literal in 697 cells and kernel insertion, deduced from the no-change control, in 804. Insertion gains 117 cells and loses 10 (`^V` is also readline's quote key), a net 107.
- The 117 are IEXTEN off (72), an editor taking over from canonical mode (35) and EXTPROC reset by the reader (10). In 105 of them the other existing sender would have been literal and in 12 neither would. Those are known only afterwards: a sender chooses before the reader's change, which it cannot see, so a working method for every history is not a method that can be chosen in time. A pasted `^S` stalls output under every sender in 24 more, because the kernel acts on it before quoting or EXTPROC applies. The insertion contract bypasses that early flow-control step, but the model's insertion column copies the control and marks these cells stalled too, so it disagrees with the contract it stands for; under the contract their outcome would be the reader's own, which was not measured.
- Only the part of a paste that waits is at risk (cells out of 1,026 each):

| Free room in the queue | Best existing literal | Insertion literal (deduced) | Literal under insertion only |
| --- | ---: | ---: | ---: |
| The whole paste fits (95 bytes or more) | 828 | 828 | 0 |
| 5 or 9 bytes | 765 | 810 | 45 |
| 2 bytes, or full | 697 | 804 | 117 |

How often a real paste lands within its own length of a full queue is not measured.

**Fidelity and safety move separately.** Cell by cell in the full queue, insertion changes the outcome in 137 of 1,026 cells:

| Best existing sender | Insertion (deduced) | Cells |
| --- | --- | ---: |
| Altered | Literal | 94 |
| Unsafe | Literal | 13 |
| Stalled | Literal | 6 |
| Interrupted | Literal | 4 |
| Unsafe | Altered | 5 |
| Interrupted | Altered | 4 |
| Stalled | Altered | 1 |
| Literal | Altered | 7 |
| Literal | Unsafe | 3 |

The last row is three cells in which a pasted LF, CR or `^O` reached Python's readline after it left canonical mode. The best sender delivered them literally; in the no-change control readline acted on them, and the model assigns that outcome to insertion. A plausible mechanism: the best sender's VLNEXT quote survives into readline, which honours `^V` as its own quote key, while insertion would hand readline the bare byte. Whether a built facility would do this is not established, and the same caveat applies to the gains above. What holds either way: delivering a byte without tty interpretation does not stop the line editor interpreting it.

**Sender guards, and the trigger that fired.** A sender can read the unread count (`FIONREAD` on the slave) before sending. We derived guards from recorded counts; none was run. Refusing whenever the count is above zero refuses all 1,026 cells at 5 free. A room guard (count plus paste over 4,095) sees every risk cell (one where the best sender's outcome differs from insertion's) where the queue is visible and refuses 778 of 1,026. The count is 0 for a begun, unsubmitted line when the reader is canonical, so in a constructed mixed queue (4,000 queued bytes plus 90 begun) the room guard saw 13 of 48 risk cells. Reading the count after setting EXTPROC shows the begun line: the guard then sees 48 of 48 but withholds 590 of the 765 pastes the best sender delivers literally (77%), and it changes the reader's settings to observe the queue. We had said a held case where the guard fails would reopen literal insertion; that trigger fired. We deferred again: what insertion adds is confined to a paste split within its own length of a full queue. This is a priority judgment under the contracts below, not a finding that a literal control byte is worthless.

[Cells](../paste/evidence/kernel-tty/literal-cells.tsv) (matrix rows count trials, three per cell; `derived` rows count cells) · [held cells](../paste/evidence/kernel-tty/literal-held.tsv) (one letter per paste: L literal, R refused, A altered, I interrupted, U unsafe, S stalled; pastes in the order text, lf, nul, ctrl-c, d, o, q, r, s, u, v, w, z, ctrl-backslash, del, cr, tab, esc-end-marker, high-0x83) · [`literal.py`](../paste/experiments/operation-model/literal.py) (`c_vlnext`, `c_extproc`, `c_broker`, `judge`, `derive`) · [`held.py`](../paste/experiments/operation-model/held.py) (`run_trial`, `send_extproc`, `derive`) · [`bsdliteral.c`](../paste/experiments/operation-model/bsdliteral.c)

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
| Safe | Explicit refusal is permitted | Met at every queue level by refusing every control byte, and newlines for line readers (deduced; the measured refusal let LF through and left 5 unsafe cells) |
| Faithful | Accepted content arrives unchanged | Insertion is literal where the best sender is not in 0 cells when the whole paste fits, 45 with 5 or 9 bytes free, 117 with 2 free or full; the reverse in 10 with 2 free or full. A guard would refuse those where the queue is visible |
| Available | Legitimate requests normally succeed | Refusing C0 controls except TAB and LF, and DEL refuses 135 of 180 matrix cells and 810 of 1,026 held (the stricter policy refuses more); the room guard refuses 778 of 1,026 at 5 free |
| Literal | Any supported content is deliverable as data | 12 cells plus 18 to 24 `^S` cells have no existing sender; the contract would get them past the tty (deduced), though the model's column counts the `^S` cells as stalled |

## What would change the answer

We will reconsider a kernel facility when it demonstrates compatibility benefit, service availability or retired maintenance work that justifies its cost. Observations that would change the answer, none yet made:

- Writer attribution: a real unchanged program that writes a mode request and loses the foreground within the service's read latency, under a real emulator and load.
- Generation: a material population of unchanged readers whose paste bytes sit in a kernel queue across a foreground change.
- Record queue: a cooperating reader reachable only through its tty, or typed keys and records that must keep kernel order.
- Literal input: a maintainer of a Linux-only terminal or multiplexer who would delete, not narrow, a control filter; a literal designation that crosses ssh; pastes measured to land often near a full queue; a validated guard that fails; or a judgment that literal control bytes in command lines are worth it.
- Against the operation path: failing to reach a terminal on another host or operating system without intermediary code (by analogy 50 to 150 lines of Rust for Zellij, 150 to 300 of C for tmux; not built), or an adopter whose cost exceeds the benefit. Then repairs alone (K) win.

Compatibility for existing applications stays for the foreseeable future. When the old path could retire is still to be investigated; permanent coexistence is not a requirement.

## What comes next

We will test whether the operation path reaches a real terminal across a real deployment boundary, including how the session selects between the operation path and the old one, before spending on an adopter.
