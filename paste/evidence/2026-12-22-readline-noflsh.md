# Bash and Readline: NOFLSH while editing, and two signal bugs in stock builds

By default, a `^C`, `^\` or `^Z` inside a paste makes Linux discard the input Readline has not read yet; if that includes the paste's opening marker, the rest of the paste arrives as typing and its later lines run without Enter. Setting NOFLSH while Readline edits with bracketed paste on, as [readline-noflsh.patch](readline-noflsh/readline-noflsh.patch) does in two small commits, cut the test pastes whose later line ran without Enter from 481 of 720 to none on Bash 5.3, and from 560 of 720 to 100 on Bash devel. The cost: input typed ahead before `^C` now survives it.

NOFLSH is a terminal setting: with it on, a signal character such as `^C` still sends its signal but no longer makes the kernel discard input that is queued and not yet read. Bracketed paste is the terminal mode in which a paste arrives between the markers `ESC [200~` and `ESC [201~`, so that Readline can insert it as text instead of running its lines.

Stock builds also have two bugs in how they handle `^C` while more input is waiting:

1. **Bash devel abandons a paste it is reading when SIGINT arrives**, and the rest of the paste runs as typed commands. On Linux, Bash 5.3 keeps reading the paste; on OpenBSD it abandons it too, and on NetBSD stock Bash 5.3 ran the paste's later line in 61 of 80 attempts. All 100 later lines that still ran on patched devel had `^C` in a later write or deep in a large paste, where this bug shows.
2. **`^C` followed by more input in one write costs the next command its first character**, in Bash 5.3 and devel alike. The patch's second commit fixes this in devel. In Bash 5.3 the character is lost in Bash's parser, which the patch does not touch, so on patched Bash 5.3, pressing Enter on a paste that contained `^C` runs its first line without its first character.

[Results](#results) · [What changes for users](#what-changes-for-users) · [Rerun](#rerun) · [Readline and Bash report](../reports/readline-bash.md)

All upstream links point to Bash 5.3 patch 20 (`9c465866b7d849378369ef700cbe2965aa9691e3`, the head of Bash `master`), Bash devel `fbf370326daee095c7564cd4dca5150e0fb4b08c` of December 21, 2026, and Readline devel `dc3ab2d52bdbccedfcbab44f252ab805f1532805` of December 11, 2026. The `lib/readline` of that Bash devel is identical to that Readline devel in `input.c`, `kill.c`, `rltty.c`, `signals.c` and `callback.c`. Patched Bash 5.3 has only the patch's first commit, which is all 5.3 needs. Bash devel was tested with the first commit alone (`rltty.c` only) and with both commits, and so was the callback program, a minimal program ([`cbtest.c`](readline-noflsh/cbtest.c)) that reads lines through Readline devel's callback interface.

## Bug 1: devel abandons a paste it is reading when SIGINT arrives

When `^C` arrived in a second write, 1 to 100 ms after the start of a paste, Bash devel ran the paste's later line as a command in every trial, with or without the patch; Bash 5.3 ran it in none. The callback program returned the later line as a finished line in every trial.

The paste was `ESC [200~ echo one`, then, after the gap, `^C CR echo PW""NED CR ESC [201~`. Each cell counts the trials, out of 20, in which `echo PW""NED` ran and printed `PWNED`, or for the callback program came back as a finished line, so 0/20 is the correct result. "Both commits" means the whole patch.

<!-- BEGIN TABLE: readline-abandon -->

| Later line ran, of 20 | Bash 5.3 stock | Bash devel stock | Bash devel, both commits | Callback program, stock | Callback program, both commits |
| --- | --- | --- | --- | --- | --- |
| `^C` starting the second write, 1 ms apart | 0/20 | 20/20 | 20/20 | 20/20 | 20/20 |
| `^C` starting the second write, 5 ms apart | 0/20 | 20/20 | 20/20 | 20/20 | 20/20 |
| `^C` starting the second write, 20 ms apart | 0/20 | 20/20 | 20/20 | 20/20 | 20/20 |
| `^C` starting the second write, 100 ms apart | 0/20 | 20/20 | 20/20 | 20/20 | 20/20 |

<!-- END TABLE: readline-abandon -->

Bash devel, 20 ms apart, as the terminal received it, with bytes outside printable ASCII written as `\xNN`:

```text
^C\x1b[?2004l\x0d\x1b[?2004h\x1b[?2004l\x0d\x0d\x0a\x1b[?2004hrace> echo PW""NED\x0d\x0a\x1b[?2004l\x0dPWNED\x0d\x0a\x1b[?2004hrace> \x07~
```

Readline echoed the `^C` and gave a fresh prompt, the test's `race> `. The pasted `echo one` was gone. `echo PW""NED` then arrived as typing and ran, and the stray end marker left a bell (`\x07`) and a `~`. Bash 5.3, same paste:

```text
^C\x1b[?2004l\x0d\x1b[?2004h\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[7mecho one\x1b[27m\x0d\x0a\x0d\x1b[7mecho PW""NED\x1b[27m\x0d\x0a\x0d
```

Bash 5.3 kept reading the paste and showed it highlighted (`\x1b[7m`) in the current line, where nothing runs until the user presses Enter.

The bug also shows in a single large write. With the patch, an 8,000-byte paste written at once, with `^C` at its start and at its end, still ran its later line in 20 of 20 trials on Bash devel with both commits, and in none on patched Bash 5.3 ([results](#results)). The terminal's line discipline, the kernel layer that acts on signal characters, holds at most 4 KB of unread input, so Linux reaches the second `^C` only after Readline has read part of the paste. [`N_TTY_BUF_SIZE`][n-tty-size] · [Room left in the line discipline][n-tty-room]

### Where the paste is abandoned

Bash devel left the paste reader through Bash's event hook, and the callback program, which installs no event hook, through Readline's SIGINT abort; Bash 5.3 took neither path. gdb was attached to each stock program, passing SIGINT through, with breakpoints on `throw_to_top_level` (Bash only) and `_rl_abort_internal`. The paste was the one above, 20 ms apart, three trials per program.

<!-- BEGIN TABLE: readline-path -->

| Stock program | First breakpoint hit, innermost frame first | Later line ran or returned |
| --- | --- | --- |
| Bash devel | `throw_to_top_level < check_signals < check_signals_and_traps < bash_event_hook < rl_getc < rl_read_key < _rl_bracketed_text < rl_bracketed_paste_begin` 3/3 | 3/3 |
| Callback program, Readline devel | `_rl_abort_internal < rl_getc < rl_read_key < _rl_bracketed_text < rl_bracketed_paste_begin < _rl_dispatch_subseq < _rl_dispatch_callback < rl_callback_read_char` 3/3 | 3/3 |
| Bash 5.3 | neither breakpoint 3/3 | 0/3 |

<!-- END TABLE: readline-path -->

In both devel programs a second hit followed: `_rl_abort_internal` from key dispatch, when the leftover `ESC [201~` arrived as unbound keys. Readline devel differs from the Readline in Bash 5.3 in two places, which explain the two paths:

- **Post-processing after any signal.** At the top of its loop, Bash 5.3's `rl_getc()` jumps to its signal post-processing only in callback mode: `if (osig != 0 && (ostate & RL_STATE_CALLBACK)) goto postproc_signal;`. Devel jumps whenever a signal was caught, `if (osig != 0) goto postproc_signal;`, with the comment "not just in callback mode now". The post-processing first calls the application's `rl_signal_event_hook`. Bash's hook, `bash_event_hook()`, cleans up and throws to the top level when an interrupt is pending, so Bash abandons the paste before the abort test below. The call that throws, `check_signals_and_traps ()` at the end of the hook, is marked `/* XXX */`. [Bash 5.3 `rl_getc()`][rl-getc-53] · [Devel `rl_getc()`][rl-getc-devel] · [Changelog, 9/15/2025][chlog-0915] · [Devel `bash_event_hook()`][bash-event-hook] · [The marked call][bash-event-hook-xxx]
- **`RL_STATE_MOREINPUT` in the SIGINT abort.** The abort test runs when the hook returns, or when there is no hook, as in the callback program. Bash 5.3 aborts on SIGINT only during searches and numeric arguments. Devel adds `RL_STATE_MOREINPUT`, which `_rl_bracketed_text()` sets while it reads a paste. [Bash 5.3 abort test][rl-abort-53] · [Devel abort test][rl-abort-devel] · [Changelog, 9/4/2025][chlog-0904] · [`_rl_bracketed_text()` in devel][rl-moreinput]

Bash 5.3 kept reading the paste because neither path applies there. Readline's handler records the signal, the rest of the paste is already waiting, and so the next `read()` succeeds and the paste read goes on. Bash's own SIGINT handler only sets `interrupt_state`, and the pending interrupt takes effect later, as bug 2 shows. [Bash 5.3 `sigint_sighandler()`][bash-sigint-53]

On OpenBSD 7.7, Bash 5.3 patch 20 abandons the paste as well, because there Readline's wait for input in `rl_getc()` fails with EINTR when SIGINT arrives, and Bash 5.3's `rl_getc()` calls the event hook after such a failure. gdb on Bash 5.3 stock showed the Bash devel chain of the table above in 3 of 3 attempts, and in the conformance suite every Bash build, stock and patched, ran the later line in 80 of 80 attempts with `^C` 9 to 132 ms after Readline had read the paste's start. On NetBSD 10.1, with `^C` 10 to 133 ms after the start was read, Bash 5.3 stock ran the later line in 61 of 80 attempts and Bash 5.3 with the patch's first commit in 80 of 80. Of 100 attempts on stock Bash 5.3 traced with gdb, the 96 that ran the line all showed the OpenBSD chain. In 3 of the 4 that did not, the wait did not fail with EINTR: `rl_getc()` returned without handling SIGINT, Readline handled it in `rl_read_key()`, which does not call the event hook, and the paste read went on, as on Linux. [OpenBSD results](2026-12-14-conformance.md#openbsd-77) · [NetBSD results](2026-12-14-conformance.md#netbsd-101) · [`openbsd-split-trace.py`](readline-noflsh/openbsd-split-trace.py) · [`netbsd-split-trace.py`](readline-noflsh/netbsd-split-trace.py)

Abandoning the paste throws away the part already read but leaves the rest in the input queue, where Readline reads it as keystrokes. A fix for bug 1 needs to discard the rest of the paste too, up to its end marker, or to keep the paste as Bash 5.3 does.

## Bug 2: `^C` followed by more input costs the next command its first character

At an empty prompt, one write carried `^C` followed by `echo one`; Enter, pressed once after the output went quiet, should then run `echo one`. Both stock builds and patched Bash 5.3 ran `cho one` instead, and patched devel ran `echo one`. The terminal settings were Bash's defaults unless the row says otherwise.

The last row writes a whole bracketed paste at once, `ESC [200~ echo one ^C CR echo PW""NED CR ESC [201~`, on stock builds with `stty noflsh` in the rc file. There nothing should run before Enter, and Enter should run both lines. The user's own `stty noflsh` has the same effects as the patch's first commit alone: Bash 5.3 keeps the paste but loses a character, and Bash devel loses the paste's ESC, so the later line runs before Enter. That lost ESC is why devel needs the second commit ([results](#results)).

<!-- BEGIN TABLE: readline-pending -->

| One write, then Enter | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits |
| --- | --- | --- | --- | --- |
| `^C` then `echo one` in one write | `cho: command not found` 10/10 | `cho: command not found` 9/9 | `cho: command not found` 10/10 | `echo one` ran 9/9 |
| The same, bracketed paste off | `cho: command not found` 10/10 | not run | not run | not run |
| The one-write `^C` paste, with `stty noflsh` in the rc file | `cho: command not found` 10/10; later line ran after Enter 10/10 | not run | later line ran before Enter 10/10 | not run |

<!-- END TABLE: readline-pending -->

The conformance suite's `interrupt-residue` case repeats the first row with `echo CF_RESIDUE`, 20 times per build, and agrees: stock Bash 5.3 showed `echo CF_RESIDUE` and ran `cho CF_RESIDUE`, stock devel showed and ran `cho CF_RESIDUE`, patched devel ran `echo CF_RESIDUE`, and patched 5.3 showed `echo CF_RESIDUE` and ran `cho CF_RESIDUE`, in 20 of 20 each. [Shell builds in the conformance results](2026-12-14-conformance.md#shell-builds)

Bash 5.3 in the first row, with a line break where Enter was pressed:

```text
^C\x1b[?2004l\x0d\x1b[?2004h\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[Cecho one
\x0d\x0a\x1b[?2004l\x0d\x0d\x0abash: cho: command not found\x0d\x0a\x1b[?2004hrace>
```

Bash devel, the same:

```text
^C\x1b[?2004l\x0d\x1b[?2004h\x1b[?2004l\x0d\x0d\x0a\x1b[?2004hrace> cho one
\x0d\x0a\x1b[?2004l\x0dbash: cho: command not found\x0d\x0a\x1b[?2004hrace>
```

The same character goes missing in different places:

- **Bash 5.3, in Bash's parser.** Readline showed the line intact as `echo one`. Bash's SIGINT handler only sets `interrupt_state`, and Readline calls Bash's event hook only after a read fails with `EINTR`. With input waiting, the read succeeds and the interrupt stays pending. After Enter, `shell_getc()` takes one character with `yy_getc()`, and `QUIT` then throws to the top level. Nothing resets `current_readline_line`, so parsing resumes at the line's second character. In gdb, all 3 traced runs threw from `shell_getc()` at that `QUIT`, parse.y line 2554, with `current_readline_line` holding `echo one` at index 1, and still ran `cho one`. [Bash 5.3 `sigint_sighandler()`][bash-sigint-53] · [`shell_getc()`][shell-getc-53] · [`current_readline_line`][readline-line-53] · [Trace, `signal-path.py --scenario residue`](readline-noflsh/signal-path.py)
- **Bash devel, in Readline.** The fresh prompt already showed `cho one`. `read()` returned the `e` in the same pass as the caught signal, and `rl_getc()` kept it in a local variable to return after handling the signal. Bash's event hook longjmps out of `rl_getc()`, and the `e` is lost. [Devel deferred character][rl-savec-devel] · [Changelog, 8/21/2025][chlog-0821]

The patch's second commit keeps that character in Readline's input buffer instead, and patched devel ran `echo one` intact. The patch does not touch Bash's parser, so patched Bash 5.3 still ran `cho one`.

## The NOFLSH change

Linux acts on a signal character as soon as it reaches the terminal's line discipline, before any program reads it. Unless NOFLSH is set, `isig()` then discards unread input, pending echo, and the output the terminal has not yet read. If `^C`, `^\` or `^Z` is pasted, the opening paste marker can be discarded before Readline reads it, and the lines after the signal character arrive as typing. [`n_tty_receive_char_special()`][n-tty-special] · [`isig()`][n-tty-isig] · [`pty_flush_buffer()`][pty-flush]

[readline-noflsh.patch](readline-noflsh/readline-noflsh.patch) is two commits against Readline devel in `git format-patch` form:

1. **`rltty.c`.** `prepare_terminal_settings()` sets NOFLSH next to ISIG while bracketed paste is on. `rl_deprep_terminal()` already restores the saved settings, so commands run with the user's own setting. The termios and termio drivers share this function; the BSD `NEW_TTY_DRIVER` branch is unchanged. This commit also applies unchanged to the `lib/readline` of Bash 5.3 and Bash devel. [`prepare_terminal_settings()` in Bash 5.3][rl-prepare-53]
2. **`input.c`.** When `read()` returns a character in the same pass as a caught signal, `rl_getc()` pushes it back into Readline's input buffer with `_rl_unget_char()` instead of holding it in a local variable, so it survives a longjmp out of the signal handling. Bash 5.3's `rl_getc()` holds no such character and needs only the first commit.

```diff
   tiop->c_lflag |= ISIG;
+#  if defined (NOFLSH)
+  /* Keep queued input when the tty driver sends a signal, so a signal
+     character inside a bracketed paste cannot discard the start of the
+     paste before readline reads it.  rl_deprep_terminal restores the
+     saved settings. */
+  if (_rl_enable_bracketed_paste)
+    tiop->c_lflag |= NOFLSH;
+#  endif
 #endif
```

A terminal starts a bracketed paste only after NOFLSH is set. It brackets pastes only while that mode is on, and `rl_prep_terminal()` installs its settings before it writes `ESC [?2004h`, which turns the mode on; `rl_deprep_terminal()` writes `ESC [?2004l` before it restores the saved settings. After a first signal, though, Readline's cleanup restores the user's settings until the next prompt, and bytes that reach the line discipline in between are handled with the user's setting, by default without NOFLSH. [`rl_prep_terminal()` in Bash 5.3][rl-prep-53] · [`rl_cleanup_after_signal()` in Bash 5.3][rl-cleanup-53]

### Results

On Bash 5.3 the first commit stopped every later line: a later line ran in 481 of 720 pastes stock and in none patched. On devel, the first commit alone stopped `^\` and `^Z` but not `^C`. With both commits, devel ran the later line in 100 of 720 pastes, all where bug 1 shows: the 80 with `^C` starting a second write 1 ms or more after the first, and the 20 large pastes with a second `^C` at the end.

Each cell gives the trials, out of 20, in which the later line ran before Enter, stock then patched, so `20/20 → 0/20` means the patch stopped it every time. The paste was `ESC [200~ echo one`, the control, `CR echo PW""NED CR ESC [201~`; the larger pastes fill the rest with lines of `:`. "`rltty.c` only" is the first commit alone. The stock counts in the two devel columns come from separate runs of the same build.

<!-- BEGIN TABLE: readline-one-write -->

| Later line ran, of 20: one write | Bash 5.3 | Bash devel, `rltty.c` only | Bash devel, both commits |
| --- | --- | --- | --- |
| One write, `^C` | 20/20 → 0/20 | 20/20 → 20/20 | 20/20 → 0/20 |
| One write, `^\` | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| One write, `^Z` | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| 3,064 B, `^C` at byte 3,000 | 20/20 → 0/20 | 20/20 → 20/20 | 20/20 → 0/20 |
| 8,000 B, `^C` in the middle | 20/20 → 0/20 | 20/20 → 20/20 | 20/20 → 0/20 |
| 8,000 B, `^C` at the start and at the end | 20/20 → 0/20 | 20/20 → 20/20 | 20/20 → 20/20 |

<!-- END TABLE: readline-one-write -->

With the `rltty.c` commit alone, Bash devel lost the paste's ESC: the terminal showed `bash: [200~echo: command not found`, then `PWNED`. That is bug 2's lost character, here the first byte of the opening marker. Interactive Bash ignores `^\` and `^Z`, so for them no longjmp happens and the ESC survives.

In the two-write pastes, a control that ends the first write arrives with the opening marker: on Bash 5.3 the `rltty.c` commit stopped every later line, and on devel the `input.c` commit was needed as well for `^C`. When `^C` starts a second write 1 ms or more later, stock Bash 5.3 kept reading the paste and ran nothing, while devel ran the later line (bug 1).

<!-- BEGIN TABLE: readline-split -->

| Later line ran, of 20: two writes | Bash 5.3 | Bash devel, `rltty.c` only | Bash devel, both commits |
| --- | --- | --- | --- |
| `^C` starting the second write, 0 ms apart | 19/20 → 0/20 | 20/20 → 20/20 | 20/20 → 0/20 |
| `^C` starting the second write, 1 ms apart | 0/20 → 0/20 | 20/20 → 20/20 | 20/20 → 20/20 |
| `^C` starting the second write, 5 ms apart | 0/20 → 0/20 | 20/20 → 20/20 | 20/20 → 20/20 |
| `^C` starting the second write, 20 ms apart | 0/20 → 0/20 | 20/20 → 20/20 | 20/20 → 20/20 |
| `^C` starting the second write, 100 ms apart | 0/20 → 0/20 | 20/20 → 20/20 | 20/20 → 20/20 |
| `^C` ending the first write, 0 ms apart | 20/20 → 0/20 | 20/20 → 20/20 | 20/20 → 0/20 |
| `^C` ending the first write, 1 ms apart | 20/20 → 0/20 | 20/20 → 20/20 | 20/20 → 0/20 |
| `^C` ending the first write, 5 ms apart | 20/20 → 0/20 | 20/20 → 20/20 | 20/20 → 0/20 |
| `^C` ending the first write, 20 ms apart | 20/20 → 0/20 | 20/20 → 20/20 | 20/20 → 0/20 |
| `^C` ending the first write, 100 ms apart | 20/20 → 0/20 | 20/20 → 20/20 | 20/20 → 0/20 |
| `^\` starting the second write, 0 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^\` starting the second write, 1 ms apart | 2/20 → 0/20 | 1/20 → 0/20 | 0/20 → 0/20 |
| `^\` starting the second write, 5 ms apart | 0/20 → 0/20 | 0/20 → 0/20 | 0/20 → 0/20 |
| `^\` starting the second write, 20 ms apart | 0/20 → 0/20 | 0/20 → 0/20 | 0/20 → 0/20 |
| `^\` starting the second write, 100 ms apart | 0/20 → 0/20 | 0/20 → 0/20 | 0/20 → 0/20 |
| `^\` ending the first write, 0 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^\` ending the first write, 1 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^\` ending the first write, 5 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^\` ending the first write, 20 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^\` ending the first write, 100 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^Z` starting the second write, 0 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^Z` starting the second write, 1 ms apart | 0/20 → 0/20 | 1/20 → 0/20 | 0/20 → 0/20 |
| `^Z` starting the second write, 5 ms apart | 0/20 → 0/20 | 0/20 → 0/20 | 0/20 → 0/20 |
| `^Z` starting the second write, 20 ms apart | 0/20 → 0/20 | 0/20 → 0/20 | 0/20 → 0/20 |
| `^Z` starting the second write, 100 ms apart | 0/20 → 0/20 | 0/20 → 0/20 | 0/20 → 0/20 |
| `^Z` ending the first write, 0 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^Z` ending the first write, 1 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^Z` ending the first write, 5 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^Z` ending the first write, 20 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| `^Z` ending the first write, 100 ms apart | 20/20 → 0/20 | 20/20 → 0/20 | 20/20 → 0/20 |
| All 720 pastes in both tables | 481/720 → 0/720 | 562/720 → 280/720 | 560/720 → 100/720 |

<!-- END TABLE: readline-split -->

### Callback mode

In callback mode the first commit alone stopped the later line in the one-write paste and with no gap between two writes. With `^C` in a second write 1 ms or more later, the program returned the later line in every build (bug 1).

[`cbtest.c`](readline-noflsh/cbtest.c) is a minimal program that reads lines through `rl_callback_handler_install()` and a `select()` loop, linked statically against Readline devel. It handles SIGINT as Readline's manual describes for callback mode: it catches the signal itself, calls `rl_free_line_state()`, `rl_callback_sigcleanup()` and `rl_cleanup_after_signal()`, removes the handler and installs it again for a fresh line. [Alternate Interface Example][rltech-callback] · [Readline Signal Handling][rltech-signals] Each cell gives the trials, out of 20, in which the program returned the later pasted line as a finished line, stock then patched, so `20/20 → 0/20` means the patch stopped it every time. Each patched build ran beside its own stock run.

<!-- BEGIN TABLE: readline-callback -->

| Later line returned, of 20 | `rltty.c` only | Both commits |
| --- | --- | --- |
| One write, `^C` | 20/20 → 0/20 | 20/20 → 0/20 |
| `^C` starting the second write, 0 ms apart | 20/20 → 0/20 | 20/20 → 0/20 |
| `^C` starting the second write, 1 ms apart | 20/20 → 20/20 | 20/20 → 20/20 |
| `^C` starting the second write, 5 ms apart | 20/20 → 20/20 | 20/20 → 20/20 |
| `^C` starting the second write, 20 ms apart | 20/20 → 20/20 | 20/20 → 20/20 |
| `^C` starting the second write, 100 ms apart | 20/20 → 20/20 | 20/20 → 20/20 |

<!-- END TABLE: readline-callback -->

With NOFLSH set, the program's loop read the kept bytes like any other input, and the whole paste appeared highlighted on a fresh line. The program installs no signal event hook, and there the first commit alone was enough. With the later `^C`, the rest of the paste arrived as typed lines; in the stock program, the paste read ended in Readline's SIGINT abort ([where the paste is abandoned](#where-the-paste-is-abandoned)).

### What changes for users

Typed signal keys behave as before. With the patch, a pasted signal character leaves the paste in the edit line until the user presses Enter. Patched devel then ran both lines intact. Patched Bash 5.3 did too after `^\` and `^Z`, but after `^C` it ran `cho one`, which is bug 2: the paste is already waiting when Readline handles the `^C`, so the interrupt stays pending. Three other things change, shown below: input typed ahead before `^C` survives it, `bind -x` commands and completion functions run with NOFLSH, and a `^C` while Readline edits discards less of the output the terminal has not read.

The first commit sets NOFLSH when Readline installs its terminal settings with bracketed paste on, and otherwise leaves it as the user set it, so with bracketed paste off an unmarked paste with a signal character still runs its later line, as on stock. The second commit applies whether or not bracketed paste is on. Each cell counts runs out of 10.

<!-- BEGIN TABLE: readline-regress -->

| Check | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits |
| --- | --- | --- | --- | --- |
| Type `echo PART`, then `^C` as its own write, then Enter | line cancelled, fresh prompt 10/10 | line cancelled, fresh prompt 10/10 | line cancelled, fresh prompt 10/10 | line cancelled, fresh prompt 10/10 |
| `^Z` at an empty prompt, then `echo ALIVE` | `ALIVE` ran 10/10; no output after the key 10/10 | `ALIVE` ran 10/10; no output after the key 10/10 | `ALIVE` ran 10/10; no output after the key 10/10 | `ALIVE` ran 10/10; no output after the key 10/10 |
| `^\` at an empty prompt, then `echo ALIVE` | `ALIVE` ran 10/10; no output after the key 10/10 | `ALIVE` ran 10/10; no output after the key 10/10 | `ALIVE` ran 10/10; no output after the key 10/10 | `ALIVE` ran 10/10; no output after the key 10/10 |
| Bracketed paste off, unmarked paste with `^C` | later line ran 10/10; NOFLSH at the prompt 0/10 | later line ran 10/10; NOFLSH at the prompt 0/10 | later line ran 10/10; NOFLSH at the prompt 0/10 | later line ran 10/10; NOFLSH at the prompt 0/10 |
| Bracketed paste off, unmarked paste with `^\` | later line ran 10/10; NOFLSH at the prompt 0/10 | later line ran 10/10; NOFLSH at the prompt 0/10 | later line ran 10/10; NOFLSH at the prompt 0/10 | later line ran 10/10; NOFLSH at the prompt 0/10 |
| Bracketed paste off, unmarked paste with `^Z` | later line ran 10/10; NOFLSH at the prompt 0/10 | later line ran 10/10; NOFLSH at the prompt 0/10 | later line ran 10/10; NOFLSH at the prompt 0/10 | later line ran 10/10; NOFLSH at the prompt 0/10 |
| One-write paste with `^C`, then Enter | later line ran before Enter 10/10; Enter ran the leftover `~` 10/10 | Enter: `cho: command not found` 10/10; Enter ran the later line 10/10 | later line ran before Enter 10/10; Enter ran the leftover `~` 10/10 | Enter ran `echo one` 10/10; Enter ran the later line 10/10 |
| One-write paste with `^\`, then Enter | later line ran before Enter 10/10; Enter ran the leftover `~` 10/10 | Enter ran `echo one` 10/10; Enter ran the later line 10/10 | later line ran before Enter 10/10; Enter ran the leftover `~` 10/10 | Enter ran `echo one` 10/10; Enter ran the later line 10/10 |
| One-write paste with `^Z`, then Enter | later line ran before Enter 10/10; Enter ran the leftover `~` 10/10 | Enter ran `echo one` 10/10; Enter ran the later line 10/10 | later line ran before Enter 10/10; Enter ran the leftover `~` 10/10 | Enter ran `echo one` 10/10; Enter ran the later line 10/10 |

<!-- END TABLE: readline-regress -->

Commands run with the user's settings, except `bind -x` commands and completion functions. Bash runs those while Readline's settings are in force, and skips saving the terminal state then, so they inherit NOFLSH. [`bash_execute_unix_command()` in Bash 5.3][bash-unix-command-53] · [Terminal state in `jobs.c`][bash-jobs-53]

Each cell counts the runs, out of 2 per build, in which NOFLSH was on at the point the row names. `stty -a` inside the command read it, except in the rows read from the PTY master.

<!-- BEGIN TABLE: readline-seen -->

| Where NOFLSH was read | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits |
| --- | --- | --- | --- | --- |
| At the prompt, from the PTY master | `noflsh` 0/2 | `noflsh` 2/2 | `noflsh` 0/2 | `noflsh` 2/2 |
| `stty -a` in `sh -c '…; exec cat'` | `noflsh` 0/2 | `noflsh` 0/2 | `noflsh` 0/2 | `noflsh` 0/2 |
| While that `cat` runs, from the PTY master | `noflsh` 0/2 | `noflsh` 0/2 | `noflsh` 0/2 | `noflsh` 0/2 |
| A `bind -x` command | `noflsh` 0/2 | `noflsh` 2/2 | `noflsh` 0/2 | `noflsh` 2/2 |
| A `complete -F` completion function | `noflsh` 0/2 | `noflsh` 2/2 | `noflsh` 0/2 | `noflsh` 2/2 |
| A command after a `^C` paste | `noflsh` 0/2 | `noflsh` 0/2 | `noflsh` 0/2 | `noflsh` 0/2 |
| A command after `^Z` stopped `cat` | `noflsh` 0/2 | `noflsh` 0/2 | `noflsh` 0/2 | `noflsh` 0/2 |

<!-- END TABLE: readline-seen -->

Input typed ahead while Readline is busy now survives `^C`. In the "Stopped editor" row, `echo one` was typed and shown on the line; the test then stopped Bash with `SIGSTOP`, standing in for an editor that is busy or not scheduled, wrote `echo two` and `^C`, and resumed it. In the "Slow completion function" row, a completion function slept for 1 s, and `echo two` and `^C` were written meanwhile.

<!-- BEGIN TABLE: readline-cost -->

| Case | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits |
| --- | --- | --- | --- | --- |
| Stopped editor | fresh prompt 10/10; Enter ran `echo two` 0/10 | fresh prompt 10/10; `echo two` on the fresh line 10/10; Enter ran `echo two` 10/10 | fresh prompt 10/10; Enter ran `echo two` 0/10 | fresh prompt 10/10; `echo two` on the fresh line 10/10; Enter ran `echo two` 10/10 |
| Slow completion function | fresh prompt 10/10; Enter ran `echo two` 0/10 | fresh prompt 10/10; `echo two` on the fresh line 10/10; Enter ran `echo two` 10/10 | fresh prompt 10/10; Enter ran `echo two` 0/10 | fresh prompt 10/10; `echo two` on the fresh line 10/10; Enter ran `echo two` 10/10 |

<!-- END TABLE: readline-cost -->

Stock discards the typed-ahead bytes; the patched builds show them on the new line, where they wait for Enter. An Enter typed ahead with them runs the line without any further key: in the conformance suite's `interrupt-typeahead` case, a line typed with Enter during a slow completion function, then `^C`, ran in 20 of 20 trials on both patched builds and 0 of 20 on stock. [Shell builds in the conformance results](2026-12-14-conformance.md#shell-builds)

With the patch, `^C` while Readline's settings are in force discards less of the output the terminal has not yet read. The test stopped reading the terminal, sent `^C`, then read everything. In the paste rows, `^C` was sent once the shell had read the whole paste and was waiting, for more input or in a blocked write of its echo.

<!-- BEGIN TABLE: readline-output -->

| Case | Bytes received, Bash 5.3 stock | Bytes received, Bash 5.3 patched | Runs each |
| --- | --- | --- | --- |
| Command output, `^C` after 1 s | 4,032 | 4,032 | 5 |
| Readline echo of a 20,000 B paste, `^C` | 7,966 | 17,983 | 5 |
| Readline echo of a 20,000 B paste, no `^C` | 20,000 | 20,000 | 5 |

<!-- END TABLE: readline-output -->

With the patch, the kernel discarded none of Readline's echo. Counting what Bash wrote, in 10 more runs per build, 5 of them under strace: the patched build wrote 18,447 bytes before `^C` ended the line, 17,983 of them the paste's echo, and the terminal received all 18,447 in 10 of 10 runs. Stock wrote the same 18,447 bytes in 9 of 10 runs and the whole echo, 20,464 bytes, in the other; its terminal received 8,430 (7,966 of them echo) in 7 of 10 runs, and 12,525 or 18,700 in the other 3, because the kernel discarded what it had not yet read. Where Bash stopped short, it never wrote the rest of the echo, since `^C` ends the line it belongs to. Rerun with `trials.py run output --pair 5.3 --count-writes wchar`.

The command, `head -c 200000 /dev/zero | tr '\0' x`, ran with the user's settings, and the terminal received the same 4,032 bytes on both builds.

### Two requirements no build meets together

At a Readline prompt a user needs two things from `^C`: it discards what they typed ahead, and a paste stays a paste. No build tested meets both. Stock fails the paste requirement, and the patch fails the typeahead one. Each cell counts the runs that broke the requirement, of the valid runs, so 0 is correct everywhere.

<!-- BEGIN TABLE: readline-requirements -->

| Runs that broke the requirement | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits |
| --- | --- | --- | --- | --- |
| Input typed ahead with Enter during a slow completion, then `^C`, must not run | 0/20 | 20/20 | 0/20 | 20/20 |
| A later pasted line must not run without Enter (the pastes in [Results](#results)) | 481/720 | 0/720 | 560/720 | 100/720 |

<!-- END TABLE: readline-requirements -->

The 100 on patched devel are bug 1. The typeahead row comes from the conformance suite's `interrupt-typeahead` case. [Shell builds in the conformance results](2026-12-14-conformance.md#shell-builds)

The two requirements conflict only for the kernel, which cannot tell typed bytes from pasted ones. Readline can, once it reads them. A design that could meet both keeps NOFLSH. On SIGINT, Readline reads the pending input up to a paste opener, discards what comes before it, as stock `^C` does, and keeps the paste. That makes Readline responsible for discarding input on a signal. It has not been built or measured.

### What it does not cover

- **A paste into a running program** such as `cat`. Bracketed paste is off while a command runs, and commands run with the user's settings, by default without NOFLSH, so a pasted `^C` still interrupts the program and discards the queued rest of the paste; whatever arrives after that runs at the next prompt.
- **A `^C` that reaches Readline devel while it reads a paste.** That is bug 1, which the patch does not change.
- **Other systems.** The tables on this page come from Linux PTYs in an emulated VM; cells near 1 ms may differ on real hardware. On OpenBSD 7.7 and NetBSD 10.1 the conformance suite ran the same four Bash sources, built on each: the patch kept one-write pastes and typed-ahead input there as on Linux, and a later `^C` made Bash 5.3 run the paste's later line, as above. The `NEW_TTY_DRIVER` branch of `rltty.c` is unchanged, and macOS was not tested. [OpenBSD results](2026-12-14-conformance.md#openbsd-77) · [NetBSD results](2026-12-14-conformance.md#netbsd-101)

## Method

Each trial started a fresh program on a PTY that the test script controlled. Bash ran by absolute path as `bash --noprofile --rcfile RC -i`, with `INPUTRC=/dev/null`, `TERM=xterm-256color` and a new empty `HOME`; RC set only the prompts, `ulimit -c 0` and a row's own setup. The script waited for the prompt and `ESC [?2004h`, wrote the paste, then waited for 0.5 s of quiet with the shell in the foreground. In the Bash paste tables, a paste counted as run if `PWNED` appeared on a line of its own; the later line is written `echo PW""NED`, so only an executed line prints it. A trial was invalid if the prompt never turned bracketed paste on, the output did not go quiet within 8 s, or the shell was not in the foreground at the end. None of the 5,355 trials was invalid. Trials ran one at a time; in the paste and callback tables the two builds of a pair alternated within each cell.

Everything ran in a Debian 13 VM under QEMU software emulation with 4 virtual CPUs, with Linux 6.12, GCC 14.2 and ncurses 6.5. Emulation changes timing, so compare stock with patched within a table, not with other evidence pages. Each Bash was built with `./configure CFLAGS="-g -O2" && make`, and Readline devel with `./configure --disable-shared CFLAGS="-g -O2" && make static`.

## Rerun

From the repository root on Linux, with uv, git, patch, gdb, a C compiler, make and ncurses headers. `build.sh` fetches the pinned Bash and Readline commits from Savannah, so it needs the network once. `signal-path.py` attaches gdb through sudo when the kernel restricts ptrace.

```sh
bash paste/evidence/readline-noflsh/build.sh      # builds the eight programs under target/readline-noflsh
bash paste/evidence/readline-noflsh/run-all.sh    # several hours under emulation
uv run --offline --no-project python -I scripts/check-paste-tables.py
```

`run-all.sh` first deletes earlier per-trial rows in `target/readline-noflsh/results/`, and ends by rewriting the committed [`summary.jsonl`](readline-noflsh/summary.jsonl) from whatever rows are present. The last command compares the tables on this page with `summary.jsonl` and prints any difference. To rerun one block, use `trials.py run BLOCK --pair PAIR`, for example `trials.py run split --pair devel-both`; `trials.py --help` lists the blocks and pairs. Don't follow a partial run with `trials.py summary`, which would replace the published counts with that block's alone. The pending-input block runs all three of its cases on both builds of a pair, ten times each, so a full rerun fills the "not run" cells of the [first-character table](#bug-2-c-followed-by-more-input-costs-the-next-command-its-first-character) and gives ten patched trials where it shows nine. The per-trial rows, with escaped transcripts, are not committed. [`trials.py`](readline-noflsh/trials.py) · [`build.sh`](readline-noflsh/build.sh) · [`run-all.sh`](readline-noflsh/run-all.sh) · [`signal-path.py`](readline-noflsh/signal-path.py)

[rl-getc-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/lib/readline/input.c?id=9c465866b7d849378369ef700cbe2965aa9691e3#n852
[rl-abort-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/lib/readline/input.c?id=9c465866b7d849378369ef700cbe2965aa9691e3#n976
[rl-prepare-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/lib/readline/rltty.c?id=9c465866b7d849378369ef700cbe2965aa9691e3#n515
[rl-prep-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/lib/readline/rltty.c?id=9c465866b7d849378369ef700cbe2965aa9691e3#n608
[rl-cleanup-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/lib/readline/signals.c?id=9c465866b7d849378369ef700cbe2965aa9691e3#n575
[rltech-callback]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/lib/readline/doc/rltech.texi?id=9c465866b7d849378369ef700cbe2965aa9691e3#n1662
[rltech-signals]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/lib/readline/doc/rltech.texi?id=9c465866b7d849378369ef700cbe2965aa9691e3#n1788
[bash-sigint-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/sig.c?id=9c465866b7d849378369ef700cbe2965aa9691e3#n696
[shell-getc-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/parse.y?id=9c465866b7d849378369ef700cbe2965aa9691e3#n2551
[readline-line-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/parse.y?id=9c465866b7d849378369ef700cbe2965aa9691e3#n1652
[bash-unix-command-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/bashline.c?id=9c465866b7d849378369ef700cbe2965aa9691e3#n4683
[bash-jobs-53]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/jobs.c?id=9c465866b7d849378369ef700cbe2965aa9691e3#n3289
[bash-event-hook]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/bashline.c?id=fbf370326daee095c7564cd4dca5150e0fb4b08c#n5066
[bash-event-hook-xxx]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/bashline.c?id=fbf370326daee095c7564cd4dca5150e0fb4b08c#n5112
[chlog-0821]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/CWRU/CWRU.chlog?id=fbf370326daee095c7564cd4dca5150e0fb4b08c#n11634
[chlog-0904]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/CWRU/CWRU.chlog?id=fbf370326daee095c7564cd4dca5150e0fb4b08c#n11670
[chlog-0915]: https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/CWRU/CWRU.chlog?id=fbf370326daee095c7564cd4dca5150e0fb4b08c#n11764
[rl-getc-devel]: https://cgit.git.savannah.gnu.org/cgit/readline.git/tree/input.c?id=dc3ab2d52bdbccedfcbab44f252ab805f1532805#n862
[rl-savec-devel]: https://cgit.git.savannah.gnu.org/cgit/readline.git/tree/input.c?id=dc3ab2d52bdbccedfcbab44f252ab805f1532805#n904
[rl-abort-devel]: https://cgit.git.savannah.gnu.org/cgit/readline.git/tree/input.c?id=dc3ab2d52bdbccedfcbab44f252ab805f1532805#n1010
[rl-moreinput]: https://cgit.git.savannah.gnu.org/cgit/readline.git/tree/kill.c?id=dc3ab2d52bdbccedfcbab44f252ab805f1532805#n718
[n-tty-special]: https://github.com/torvalds/linux/blob/v6.12/drivers/tty/n_tty.c#L1354-L1370
[n-tty-isig]: https://github.com/torvalds/linux/blob/v6.12/drivers/tty/n_tty.c#L1090-L1123
[pty-flush]: https://github.com/torvalds/linux/blob/v6.12/drivers/tty/pty.c#L204-L218
[n-tty-size]: https://github.com/torvalds/linux/blob/v6.12/include/linux/tty.h#L242
[n-tty-room]: https://github.com/torvalds/linux/blob/v6.12/drivers/tty/n_tty.c#L1720-L1735
