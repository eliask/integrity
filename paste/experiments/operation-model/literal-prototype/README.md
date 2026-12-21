# Literal-input prototype for Linux pty masters

This is a research instrument, not an upstream proposal. [`literal-input.patch`](literal-input.patch) adds an explicit literal-input operation to the pty master of Linux 7.4-rc7: a terminal inserts bytes into the slave's input as data, with no signals, editing, quoting, echo or flow control, whatever the termios settings. It exists so an experiment can measure how unchanged programs behave when input arrives this way. All 92 probes pass on the patched kernel, and the 18 ordinary-path probes among them give the same results on the stock kernel.

The patch implements the preregistered contract (decisions 1–20), and its probes were frozen by hash in [`../../../evidence/kernel-tty/prereg/SHA256SUMS`](../../../evidence/kernel-tty/prereg/SHA256SUMS) before any kernel code was written. The implementer worked from the contract and the probes and was told not to read the predictions; they were in the same repository, so this blinding rests on that instruction, not on enforced separation. It changes 506 lines in `drivers/tty/pty.c`, `tty_buffer.c`, `n_tty.c`, `tty_io.c`, `tty.h`, `include/linux/tty_buffer.h` and `include/uapi/linux/tty.h`.

## The interface

```c
struct tty_literal_input { __u64 data; __u64 len; };
#define TIOCWRITELITERAL _IOW('T', 0xE0, struct tty_literal_input)

struct tty_literal_state { __u32 pending, flip, read_queue; };
#define TIOCGLITERAL _IOR('T', 0xE1, struct tty_literal_state)
```

`ioctl(master, TIOCWRITELITERAL, &req)` returns the number of bytes accepted. It works on Unix98 masters, in the VM's native ABI only.

- **Canonical mode** (ICANON without EXTPROC) is all or nothing. The request is accepted exactly when it fits in 4095 bytes minus what the read queue already holds (unread lines and the begun line), so the delimiter slot stays free. Otherwise the call fails with `ENOSPC` at once.
- **Otherwise** it accepts up to 4095 bytes, even behind a full read queue. Further requests wait, or fail with `EAGAIN` under `O_NONBLOCK`, until that run has been processed.
- **Other errors:** more than 8192 bytes gives `EMSGSIZE`, a copy fault gives `EFAULT` with nothing accepted, a closed or hung-up slave gives `EIO`, a slave on another line discipline gives `EOPNOTSUPP`, the slave descriptor gives `ENOTTY`, and a master opened read-only gives `EBADF`.

The accepted bytes travel through the slave's ordinary input queue in FIFO order with ordinary writes. Each carries a new per-byte flag, `TTY_LITERAL`, and n_tty stores it once and unchanged. In canonical mode, LF, VEOF and NUL arrive as data, and the next ordinary delimiter commits the line. Later ordinary erase, kill and reprint keys act on literal bytes as on any others. Settings changes cannot turn an accepted byte into an ordinary one. A flush or hangup cancels a waiting run, and changing the slave's line discipline fails with `EBUSY` while a run is outstanding.

`TIOCGLITERAL` is a measurement point for the experiment. It reports the accepted literal bytes not yet processed, all unprocessed bytes queued for the slave, and the read-queue length including a begun line, which `FIONREAD` cannot show in canonical mode.

The contract left these points open, and they were fixed before implementation. The probes marked `choice` check them.

- Canonical admission means ICANON without EXTPROC, because n_tty does no line editing under EXTPROC.
- A slave that was never opened accepts input, as it does for ordinary writes.
- `TIOCSTI` returns `EBUSY` while a run is outstanding, so it cannot take that run's room.
- A master stopped with `TCOOFF` still accepts literal input.
- Hangup discards the slave's whole unprocessed queue, including ordinary bytes behind the run.

## Build and run

The tested build is `out/7.4-rc7-literal/` in the local VM rig `target/vm-linux-mainline` (kernel release `7.4.0-rc7-literal`, bzImage sha256 `ab023ec1…bce968`). To build it again, work inside that rig's guest: copy the stock 7.4-rc7 build tree, check that its sources match `linux-7.4-rc7.tar.gz`, apply the patch with `patch -p1`, then run `make -j4 LOCALVERSION=-literal bzImage` with the same `KBUILD_BUILD_*` settings as the stock build. The full record, with source and patch checksums, is in `out/7.4-rc7-literal/BUILD.txt`.

To run the probes, boot that kernel, copy `probes/` into the guest, and run:

```sh
python3 -I probes.py --kernel literal   # 74 contract and choice probes, 18 ordinary-path probes
python3 -I probes.py --kernel stock     # on the stock kernel: 18 ordinary-path probes, and ENOTTY for both ioctls
python3 -I probes.py --list             # each probe's decisions, basis and expected result
python3 -I stress.py 20 4               # 300 teardown rounds, then 4 ptys racing for 20 s
```

The two hangup probes need passwordless `sudo` in the guest. Each probe runs in its own process with a deadline, so a stall counts as a failure. A run also fails if the kernel log gains a warning.

## Results

| Kernel | Probes | Result |
|---|---|---|
| 7.4.0-rc7-literal | 67 contract, 7 choice, 18 ordinary path | 92 pass in each of 3 runs; kernel log clean |
| 7.4.0-rc7 stock | 18 ordinary path, 1 stock only | 19 pass; kernel log clean |
| 7.4.0-rc7 stock | 74 contract and choice | all fail as expected, except I02 and I03, which only check that a request is refused |

`stress.py` was written after the kernel change, so it is not part of the frozen set. Each of its 300 teardown rounds closes the slave or flushes input while one run waits and a second request blocks. The race phase then runs a literal sender, an ordinary writer, a reader, a settings toggler (ISIG, IEXTEN, IXON, IXANY, ISTRIP, IUCLC, PARMRK, ECHO, EXTPROC) and the measurement ioctl together on 4 ptys for 20 s. All 4 ptys passed: about 400 MB of literal and 7 MB of ordinary input arrived complete, in order and unduplicated, and the kernel log stayed clean.

One probe changed after the freeze. Probe I06 called `mmap.PROT_NONE`, which Python's `mmap` module does not define, so it crashed before reaching the kernel on the first run (91 of 92 passed). The fix passes the value 0 instead. The expectation is unchanged, and the frozen hash was updated in the same commit.

## Limits

- The prototype was built and tested with the stock configuration, without lockdep or KASAN. Lock ordering follows the stock order (discipline reference, then the flip buffer lock, then `termios_rwsem`, then the port lock) and was checked by reading the code, not by lockdep.
- Only one literal run can be outstanding per pty. That is enough for one sender per terminal and is deliberate (decision 7).
- Ordinary input costs slightly more than on stock (a bit test per stored byte, a bitmap clear per read, one memory barrier per productive flip-buffer pass). Its behaviour matches stock in the 18 ordinary-path probes, but timing-sensitive reader races could shift slightly.

## Held variant

[`literal-input-held.patch`](literal-input-held.patch) changes one rule of the prototype, to measure whether refusals of canonical pastes come from the admission rule. A canonical request is now admitted when the begun line plus the request fits in 4,095 bytes, however much completed input is unread. The whole run then waits in the slave's input queue until the read queue has room for all of it, and is stored in one step. Before, the same request was refused with `ENOSPC` unless the read queue had room at once. A request that does not fit beside the begun line is still refused with `ENOSPC`, and the noncanonical path is unchanged. This is the narrow build that section 6 of the deferred design asks for: it has no spill storage for a full begun line, no foreground generation and no operation status.

A waiting canonical run counts as the pty's one outstanding run, so further requests wait or get `EAGAIN` until it is stored. Ordinary input written after it queues behind it unprocessed, delimiters and editing keys included. Flush, hangup and discipline changes treat it as they treat a waiting noncanonical run. If ICANON goes off while it waits, it is released through the noncanonical path as room appears. A run admitted in noncanonical mode keeps the prototype's processing in every mode.

### Build

The patch applies on top of `literal-input.patch`. The tested build is `out/7.4-rc7-literal-held/` in `target/vm-linux-mainline`: kernel release `7.4.0-rc7-literal-held`, bzImage sha256 `d69be6a7…9eb939`, patch sha256 `ea2a08d5…237d40`. It was a clean build in the guest from a fresh extract of `linux-7.4-rc7.tar.gz`, with the stock `.config` and the stock `KBUILD_BUILD_*` settings:

```sh
patch -p1 < literal-input.patch
patch -p1 < literal-input-held.patch
make -j4 LOCALVERSION=-literal-held bzImage
```

The guest's stock build tree, `~/linux-build/linux-7.4-rc7`, carries the separate n_tty EXTPROC fix in `drivers/tty/n_tty.c`, so do not build this variant from it. The full record is in `out/7.4-rc7-literal-held/BUILD.txt`.

### Probes and results

The probes in [`probes-deferred/`](probes-deferred/probes.py) were frozen by hash in [`../../../evidence/kernel-tty/prereg-deferred/SHA256SUMS`](../../../evidence/kernel-tty/prereg-deferred/SHA256SUMS) before any kernel code was written. They are the prototype's 93 probes with C03 and C06 re-expected for the new rule, plus 23 new ones. These cover the 4,095/4,096 boundary, whole release as the reader drains lines, ordinary input around a waiting run, flush, hangup and master close while it waits, a reader that never reads, and each settings change while it waits. Run them as for the prototype, from `probes-deferred/`.

| Kernel | Probes | Result |
|---|---|---|
| 7.4.0-rc7-literal-held | 88 contract, 9 choice, 18 ordinary path | 115 pass in each of 3 runs; kernel log clean |
| 7.4.0-rc7 stock | 18 ordinary path, 1 stock only | 19 pass; kernel log clean |
| 7.4.0-rc7 stock | 97 contract and choice | all fail as expected, except I02 and I03 |
| 7.4.0-rc7-literal (the prototype) | 97 contract and choice | 22 fail at admission with that kernel's `ENOSPC`; the rest pass |

No probe changed after the freeze, and the kernel needed no iteration. The campaign that measured the 1,403 cells the prototype refused, with this variant, is in [`../../../evidence/kernel-tty/prototype-held/`](../../../evidence/kernel-tty/prototype-held/README.md).

The prototype's `probes/stress.py 20 4` passes on this variant: 300 teardown rounds, then about 290 MB of literal and 6 MB of ordinary input on 4 ptys, complete and in order. Its race phase uses noncanonical settings only, so [`probes-deferred/stress.py`](probes-deferred/stress.py) does the same for canonical runs that wait behind completed lines, while ICANON and other settings toggle. Its 300 teardown rounds close the slave, flush either side, or turn ICANON off while a canonical run waits and a second request blocks. In its race phase the measurement ioctl saw a canonical run waiting about 7,600 times per pty, and about 115 MB of literal and 3 MB of ordinary input arrived complete and in order. The kernel log stayed clean. Neither stress script is part of the frozen set.

### Limits of the variant

- A canonical run gets one flip buffer, so that n_tty stores it in one step. For a run near 4,095 bytes that is a 16 KiB atomic allocation; under severe memory fragmentation the request would fail with `ENOMEM`, which never happened in the VM.
- Settings changes do not restart input processing. A run that a change makes storable is stored at the reader's next read. This can delay storage but never stall it, because a waiting canonical run always leaves completed input to read.
- A waiting run is never timed out. If the reader never reads, it stays queued until a flush, hangup or close.
