# What the kernel could do for a paste

Should Linux add something to its terminal layer so that pasted text arrives intact, at the right program, as data? Not now: none of the four facilities we evaluated justifies a permanent kernel interface today. Keep improving conventional paste handling for programs that cannot change, and develop an explicit operation interface for programs that can, in which a paste travels as an identified operation that the application checks and acknowledges. The terminal device is where a failed paste becomes visible, but not the cheapest place to remove its causes: the kernel can remove byte-level mechanisms, cannot establish the intended effect inside the application, is expensive to change across everything that runs, and alone would let almost none of today's workarounds be deleted. [From a PDF to the kernel](from-a-pdf-to-the-kernel.md) tells how we got here.

## What this rests on

No kernel facility was built. We evaluated four proposals through existing primitives, userspace implementations, experiments and deductions, and say which: "measured in N trials", "read from source", "deduced, not built". Experiments ran on stock Linux v6.18 (v7.4-rc7 where stated) and OpenBSD 7.7, mostly one guest per system. "The model" is a reference implementation of the operation path in [`paste/experiments/operation-model/reference/`](../paste/experiments/operation-model/reference/), not a real system. The result decides where to spend effort next; it does not show that today's tty interface is adequate. A separate `n_tty` EXTPROC defect, reported with [a patch](https://lore.kernel.org/all/20261218000214.3642672-1-elias.kunnas@gmail.com/), is not part of these results. The tables hold one row per cell or comparison; counts of individual trials (such as 2,700, 17,442 and the 44 of 120 timed attempts) come from raw rows that are not in git, and the scripts linked below regenerate them.

Terms. The **tty** is the kernel's terminal device; a **pty** is its pseudo-terminal pair: a terminal or multiplexer writes pasted bytes to the master end and the program reads them from the slave end. A program that reads the tty is a "reader". In **canonical mode** the tty edits one line (at most 4,095 bytes) before the program reads it; line editors such as readline and zsh's ZLE read in noncanonical mode and interpret keys themselves. **Bracketed paste** wraps pasted text in start and end markers. **VLNEXT** (normally Ctrl+V) makes the next byte data. **EXTPROC** ("external processing") tells the tty that processing happens elsewhere, so it passes every byte to the reader untouched.

## The four proposals

| Proposal | What an existing mechanism achieved | What only the kernel would add |
| --- | --- | --- |
| Property store: the tty owns terminal modes (paste, mouse, focus) | A userspace service on the output path gave correct state at the first painted frame | Writer identity for unchanged programs that lose the foreground within the service's read latency (deduced) |
| Foreground generation: drop a paste if the foreground changed since it was sent | A private endpoint per program instance plus validation by the application: no wrong effect in 115 runs | Protection for bytes already queued in the kernel, for a reader that takes no endpoint (deduced; population unmeasured) |
| Record input: a paste is one framed unit in the tty | An ordinary `SOCK_SEQPACKET` socket met every clause a channel can meet | Reach to a reader with only its tty; kernel order of keys and records (neither measured as a population) |
| Literal input: the kernel inserts pasted bytes as data | VLNEXT quoting or EXTPROC for the one paste: the outcome deduced for insertion in all 180 reader and paste cells, 142 of them literal | 12 held-delivery cells with no literal sender, plus up to 24 `^S` cells (deduced) |

### Property store

vim 9.1 leaves mouse and focus reporting on after SIGKILL, SIGSTOP and an ssh drop, and a program that sets bracketed paste once and restores it at exit had it wrong at the first painted frame in 12 of 12 suspend and resume cycles. A small service on the output path (`Ownerd`, under 60 lines) closes the process-death failures. It misattributes when the foreground changed before it read: the shell's hand-off write was charged to the job (12 of 12 wrong), a stopping program's request to the shell (30 of 30). Requests tagged with the sender's process group were wrong 0 of 12 and 0 of 30. In 4,000 randomised model steps, a service one frame late painted 1,998 wrong first frames; one that reads the foreground group before forwarding painted none. No real program tested (vim, less, tmux, ssh) is in the class a kernel store would help. Limits: one run per history, no GUI emulator under load, hand-offs measured for bash only. [Table](../paste/evidence/kernel-tty/properties.tsv) · [`props/real.py`](../paste/experiments/operation-model/props/real.py) (`Ownerd`) · [`props/model.py`](../paste/experiments/operation-model/props/model.py) (`fuzz`)

### Foreground generation

On stock v6.18, in 156 cells of 5 runs (each cell identical across runs), the exclusive endpoint with validation had a wrong effect (a paste applied to a recipient or interaction the user did not authorise) in 0 of 115 runs, and every transition ended applied or reported lost. A relay, which holds the paste and watches the foreground group, had one in 35 of 130: exec 5, a child in the same group 5, a prompt that looks the same 20, a successor reading first 5. It enforced only by flushing the whole queue, losing 45 pastes the endpoint delivered. A plain tty: 60 of 100. A kernel generation, modelled over the same traces, would prevent the wrong effect in 7 of the 12 plain-tty cells that had one, miss the other 5, and refuse a correct delivery in 2 further cells, because it binds an activation, not a recipient. Not built: a relay that writes only to a reader already blocked in `read`. [Table](../paste/evidence/kernel-tty/endpoint-binding.tsv) · [`e3.py`](../paste/experiments/operation-model/e3.py) (`expiry`, `handoff`, `suspend`, `prompts`) · [`generation.py`](../paste/experiments/operation-model/generation.py) (`evaluate`)

### Record input

A `SOCK_SEQPACKET` socket with a short adapter met every clause a channel can meet on Linux 6.18 and OpenBSD 7.7: nothing published when the source faults mid-copy, explicit extent and truncation, no reader-side tty operation can discard a queued record, and the sender sees the reader close. Keys and records on one channel kept sent order in 300 of 300 trials. OpenBSD's remote mode (`TIOCREMOTE`) cuts silently at 8,191 bytes, publishes a 99-byte record when the source faults, and loses a queued record to all five reader-side operations tried. Linux has no record mode, and no carrier binds a record to its recipient. Single runs per cell. [Table](../paste/evidence/kernel-tty/records.tsv) · [`record_compare.py`](../paste/experiments/operation-model/record_compare.py) (`cell_rows`)

### Literal input

A sender that holds the reader's pty master can write plainly (what terminals do), quote each special byte with VLNEXT, or set EXTPROC for the one paste. The best existing sender quotes for line readers, sets EXTPROC for raw editors, and refuses where neither delivers. Kernel insertion would insert the bytes marked as data whatever the settings; its outcome is deduced from what VLNEXT and EXTPROC delivered.

**Settings as pasted.** Nine real readers (`cat`, bash `read`, `read -s`, `read -e`, the bash editor, zsh `read`, ZLE, Python `input()`, Python readline) by 20 pastes: 180 cells, 2,700 trials (three repetitions). "Unsafe" means a line ran that the user did not submit.

| Sender | Literal | Refused | Altered | Interrupted | Unsafe | Stalled |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Plain write | 70 | 0 | 79 | 3 | 22 | 6 |
| Refuse any control byte | 34 | 135 | 6 | 0 | 5 | 0 |
| Best existing sender | 142 | 5 | 28 | 0 | 4 | 1 |
| Kernel insertion (deduced) | 142 | 5 | 28 | 0 | 4 | 1 |

The best existing sender has the deduced kernel-insertion outcome in all 180 cells. Only 142 cells are literal under either. Of the other 38, 33 are the reader's own interpretation (bash `read` drops a NUL, readline and ZLE turn CR into a newline and act on a forged end marker, one-line readers stop at the first newline) and 5 are refusals of lines over 4,095 bytes. OpenBSD has literal-next too (`cat` and ksh `read` quote as on Linux) but no equivalent of kernel insertion. VLNEXT, EXTPROC and insertion all need the reader's own pty master, so none works over ssh or a nested multiplexer without a protocol change (read from source).

**Held delivery.** The kernel interprets a master write under the settings in force when its input worker runs: in 44 of 120 timed attempts a change made after `write()` returned governed the result. When the reader's queue is full, a paste waits, so a settings change before the reader reads applies. We held a paste in a full queue, changed the reader's settings six ways (and once not at all), and compared senders over 1,026 cells (54 reader and change pairs by 19 pastes; the queue was full before sending in 17,442 of 17,442 trials).

- The best existing sender is literal in 697 cells and kernel insertion, deduced from the no-change control, in 804. Insertion gains 117 cells and loses 10 (`^V` is also readline's quote key), a net 107. Even insertion leaves 222 cells non-literal; the best sender leaves 329.
- The 117 are IEXTEN off (72), a shell returning to its editor (35) and EXTPROC reset by the reader (10). In 105 the other existing sender is literal; in 12 neither is, and a pasted `^S` stalls output under every sender in 24 more, because the kernel acts on it before quoting or EXTPROC applies.
- Only the part of a paste that waits is at risk (cells out of 1,026 each):

| Free room in the queue | Best existing literal | Insertion literal (deduced) | Literal under insertion only |
| --- | ---: | ---: | ---: |
| The whole paste fits (95 bytes or more) | 828 | 828 | 0 |
| 5 or 9 bytes | 765 | 810 | 45 |
| 2 bytes, or full | 697 | 804 | 117 |

How often a real paste lands within its own length of a full queue is not measured.

**Sender guards, and the trigger that fired.** A sender can read the unread count (`FIONREAD` on the slave) before sending. We derived three guards from recorded counts; none was run as a sender, so they are candidates awaiting validation, not closures. Refusing whenever the count is above zero refuses all 1,026 cells. A room guard (count plus paste over 4,095) sees every risk cell where the queue is visible and refuses 778 of 1,026 at 5 free. The count is 0 for a begun, unsubmitted line when the reader is canonical, so in a constructed mixed queue (4,000 queued bytes plus 90 begun) the room guard saw 13 of 48 risk cells. Reading the count after setting EXTPROC shows the line (48 of 48) but withholds 590 of 765 otherwise-literal pastes (77%) and changes the reader's settings to observe the queue.

Before the run we stated that a held case where the guard fails would reopen literal insertion. That trigger fired. We reconsidered and deferred again: what insertion adds (12 cells with no literal sender, 18 to 24 `^S` cells, faithful delivery where a working guard would refuse) is confined to a paste split within its own length of a full queue, and does not justify a permanent interface now. This is a priority judgment under the contracts below, not a finding that a literal control byte is worthless.

[Cells](../paste/evidence/kernel-tty/literal-cells.tsv) (matrix rows count trials, three per cell; `derived` rows count cells) · [held cells](../paste/evidence/kernel-tty/literal-held.tsv) (one letter per paste: L literal, R refused, A altered, I interrupted, U unsafe, S stalled; pastes in the order text, lf, nul, ctrl-c, d, o, q, r, s, u, v, w, z, ctrl-backslash, del, cr, tab, esc-end-marker, high-0x83) · [`literal.py`](../paste/experiments/operation-model/literal.py) (`c_vlnext`, `c_extproc`, `judge`, `derive`) · [`held.py`](../paste/experiments/operation-model/held.py) (`run_trial`, `send_extproc`, `derive`) · [`bsdliteral.c`](../paste/experiments/operation-model/bsdliteral.c)

## How the architectures compare

We compared today (T); repairs that keep the tty interface and byte stream (K); an unconstrained reference design with free adoption (R); replacing the byte stream with operations (N); and H, the repaired old path and the operation path side by side permanently. On capability, by deduction, H contains K for unchanged readers and R for cooperating chains, so it is at least as good as either; N is never above H and equals it for any open population, because the unchanged tail never retires. Cost cannot be ranked: adapter, translator, path-selection and adoption costs are unmeasured.

In the model, each of four capabilities is necessary: operation boundaries, lifetime enforcement, validation at the effect, and completion evidence. Removing any one breaks at least one judgment that no other capability recovers, across 26 histories. The model's operation ran unchanged (26 of 26 histories) through real OpenSSH 10.2 in band, through tmux 3.6 in band once its existing `allow-passthrough` option is on, and through all 11 routes (tmux, Screen 4.09, Zellij 0.46, ssh and ssh with tmux) on a unix socket beside the terminal, which `ssh -R` forwards. In band through default tmux, Screen and Zellij it fails only because replies cannot get out. The first benefit needs a sender and one receiving application, two projects, and no multiplexer or ssh code: on ssh, a pasted CR `~` `.` (OpenSSH's disconnect escape) ends the connection when it travels in band, and is applied as data when it travels as an operation. One run per cell, loopback ssh, a harness in place of a terminal emulator. [Cooperation table](../paste/evidence/kernel-tty/cooperation.tsv) · [capability table](../paste/evidence/kernel-tty/capabilities.tsv) · [`reference/cooperation.py`](../paste/experiments/operation-model/reference/cooperation.py) (`history`, `downonly`) · [`reference/ablate.py`](../paste/experiments/operation-model/reference/ablate.py) (`AbSession`) · [`run-e5b.sh`](../paste/experiments/operation-model/run-e5b.sh)

## What retiring would take

We counted 239 mechanisms, 8,740 cited lines, in 19 terminals, multiplexers, shells, line editors and OpenSSH that exist because the byte stream loses information; each row cites a file and line range at a pinned upstream commit. Against the literal facility's contract (bytes inserted as data, no framing, no state), 5 rows (257 lines) concern the tty's reading of pasted bytes: xterm's STTY control set and VLNEXT-prefix mode, and the tty-level entries in the control filters of xterm, Ghostty and Alacritty. The other 234 guard framing, mode state, queries, timing, recipient binding or the reader's own interpretation, which insertion leaves alone.

| Adoption | Open population (unchanged senders, BSD and macOS, old kernels, ssh) | Closed local Linux stack |
| --- | --- | --- |
| Kernel only | 0 of 239 rows | 0 |
| plus terminals | 0 (the 5 rows are gated, not deleted) | 1 row, 66 lines (0.8%) |
| plus multiplexers, then shells | 0 more | 0 more |

The one row is xterm's STTY set, and only if the terminal accepts that readers act on controls, because it cannot tell `cat` from readline. xterm ships on BSD and macOS, and sshd writes the remote pty with no literal designation. Of the row calls, 211 are read from source, 17 measured, 10 deduced and 1 open; none was checked with a maintainer. For comparison, the reference design would make 149 rows (4,870 lines) unnecessary under full adoption. [Table](../paste/evidence/kernel-tty/retirement.tsv) (`source`: the project's checkout, then path and line range at `version`; `reference_design`: what the reference design does with the row; `open_population`, `closed_linux_stack`: what the literal facility does)

## Four service contracts

Silently stripping a byte is not refusal under any contract, and refusing everything is safe trivially, so refusals are counted beside work retired. In the incident that started this, refusing a paste with a stray U+0003 protects the user, but getting the copied text still fails.

| Contract | Requires | Literal input, held delivery |
| --- | --- | --- |
| Safe | Explicit refusal is permitted | Met at every queue level by refusing control bytes, and newlines for line readers (deduced) |
| Faithful | Accepted content arrives unchanged | Best sender differs from insertion in 0 cells when the whole paste is processed at send, 45 with a 5 to 9 byte tail waiting, 117 with 2 free or full; a guard would refuse them instead only where the queue is visible (derived, not run) |
| Available | Legitimate requests normally succeed | Refusing control bytes refuses 135 of 180 matrix cells and 810 of 1,026 held; the room guard refuses 778 of 1,026 at 5 free |
| Literal | Any supported content is deliverable as data | 12 cells plus 18 to 24 `^S` cells have no existing sender; insertion would deliver them (deduced) |

## What would change the answer

We will reconsider a kernel facility when it demonstrates compatibility benefit, service availability or retired maintenance work that justifies its cost. The observations that would do it, none yet made:

- A real unchanged program that writes a mode request and loses the foreground within the service's read latency, under a real emulator and load: then scope a kernel facility to writer attribution.
- A material population of unchanged readers whose paste bytes sit in a kernel queue across a foreground change: then build the generation prototype.
- A cooperating reader reachable only through its tty, or typed keys and records that must keep kernel order: then build the record queue.
- For literal input: a maintainer of a Linux-only terminal or multiplexer who would delete, not narrow, a control filter; a literal designation that crosses ssh; pastes measured to land often near a full queue; a validated guard that fails; or a judgment that literal control bytes in command lines are worth the interface.
- The operation path failing to reach a terminal on another host or operating system, so that in-band routes need intermediary code (by analogy 50 to 150 lines of Rust for Zellij, 150 to 300 of C for tmux; not built), or an adopter whose cost exceeds the benefit: then repairs alone (K) win.

Compatibility for existing applications stays for the foreseeable future. When the old path could retire is still to be investigated; permanent coexistence is not a requirement.

## What comes next

We will test whether the operation path reaches a real terminal across a real deployment boundary, before spending on an adopter.
