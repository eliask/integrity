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
