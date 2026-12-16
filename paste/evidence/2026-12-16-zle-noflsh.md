# zsh 5.9: effects of setting NOFLSH while ZLE is active

zsh 5.9 was patched to set NOFLSH in the terminal settings that ZLE, its line editor, uses while editing. NOFLSH is a terminal setting: with it on, an interrupt no longer discards input that is queued but not yet read. The change stopped later pasted lines from running in the prompt cases tested, including when the paste arrived as two writes. It kept normal interrupt behaviour during ordinary external commands, because zsh restores its own settings before running them: `^C` during `sleep` still discards a line typed ahead. It changed what happens when an interrupt arrives while ZLE itself is running code. Testing also exposed an existing terminal-settings leak in stock zsh 5.9.

Three cases stay open:
- **Typing ahead while ZLE runs code.** If ZLE is running a widget, a completion function, a hook or a `sched` event, a line typed ahead now survives `^C` and runs.
- **A forged end marker.** A paste containing `ESC [ ^C 201~` still ends early. The terminal device removes the `^C` before ZLE reads anything, and NOFLSH cannot change that.
- **A leak through `zle -I`.** A widget that calls `zle -I` after `zle -M` or after a warning copies ZLE's settings into the ones zsh uses for commands. Stock 5.9 already loses `^Z` and `^\` in later commands that way. With the patch, `^C` during `sleep` would then no longer discard a line typed ahead.

[zsh report](../reports/zsh.md)

## The change

In `zsetterm()`, ZLE copies the shell's saved terminal settings, `shttyinfo`, into `ti`, adjusts the copy for editing and applies it. The patch adds NOFLSH to the copy, next to the existing `FLOW_CONTROL` handling. [`zsetterm()` in `zle_main.c`][zsetterm] · [`noflsh.patch`](zle-noflsh/noflsh.patch)

```diff
--- a/Src/Zle/zle_main.c
+++ b/Src/Zle/zle_main.c
@@ -238,6 +238,11 @@
 #ifdef HAS_TIO
     if (unset(FLOWCONTROL))
 	ti.tio.c_iflag &= ~IXON;
+# ifdef NOFLSH
+    /* An interrupt while editing must not discard queued input such as
+     * the opening marker of a bracketed paste. */
+    ti.tio.c_lflag |= NOFLSH;
+# endif
     ti.tio.c_lflag &= ~(ICANON | ECHO
 # ifdef FLUSHO
 			| FLUSHO
```

## Results

Each cell counts trials out of 20 per build; no trial was invalid. "Ran" means the later line printed its marker without another Enter. A count of 0/20 bounds the rate at about 14% (one-sided 95%) if the trials are independent and share a common rate.

### At the prompt

The paste was `ESC [200~ echo one ^C CR echo PW""NED CR ESC [201~`. Two-write rows split it after `echo one`, or after the `^C`.

<!-- BEGIN TABLE: zle-prompt -->

| Paste | Stock ran | Patched ran | Patched edit buffer afterwards |
| --- | --- | --- | --- |
| One write | 20/20 | 0/20 | empty 20/20 |
| Two writes 0 ms apart, `^C` starting the second | 20/20 | 0/20 | empty 20/20 |
| Two writes 1 ms apart, `^C` starting the second | 0/20 | 0/20 | empty 20/20 |
| Two writes 5 ms apart, `^C` starting the second | 0/20 | 0/20 | empty 20/20 |
| Two writes 20 ms apart, `^C` starting the second | 0/20 | 0/20 | empty 20/20 |
| Two writes 50 ms apart, `^C` starting the second | 0/20 | 0/20 | empty 20/20 |
| Two writes 100 ms apart, `^C` starting the second | 0/20 | 0/20 | empty 20/20 |
| Two writes 50 ms apart, `^C` ending the first | 20/20 | 0/20 | empty 20/20 |

<!-- END TABLE: zle-prompt -->

With the patch, ZLE read the opening marker, collected the whole paste, then dropped the line because of the interrupt. That held even when the rest arrived 50 ms after the `^C`. Nothing ran, and nothing was left to edit. Stock zsh ran the later line when the `^C` arrived while the opening marker was still unread. The interrupt then discarded the marker, and the rest arrived as typing; the leftover `~` is the tail of the stray end marker. With the writes 1 ms or more apart, stock ZLE had already read the marker before the `^C` came, and nothing ran in either build.

### During a command

While a command ran, a test typed `echo R""AN` and Enter, then `^C`. This is the case the patch must not change: a line typed ahead of `^C` should still be discarded.

<!-- BEGIN TABLE: zle-command -->

| Command | Stock ran | Patched ran | NOFLSH during it, stock | NOFLSH during it, patched | Suspend character undefined |
| --- | --- | --- | --- | --- | --- |
| `sleep 3` | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `sleep 3` after `stty noflsh` | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 |
| `vared -c v; sleep 2`, with `sleep` running | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `sleep 3` after a widget ran `zle -I` | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `sleep 3` after a widget ran `zle -M hi; zle -I` | 0/20 | 20/20 | 0/20 | 20/20 | 20/20 |
| `sleep 3` after a widget ran `cd` to a missing directory, then `zle -I` | 0/20 | 20/20 | 0/20 | 20/20 | 20/20 |

<!-- END TABLE: zle-command -->

`stty noflsh` is the control. With NOFLSH on during the command, the typed line runs. zsh restores its saved settings before each command, and `vared` restores them when it returns, so in both builds NOFLSH was off during the command.

The last two rows are the leak. The widget's `zle -M`, or the warning from `cd`, clears ZLE's display without restoring the terminal. `zle -I` then skips its own restore, because the display is already cleared, but still asks ZLE to re-read the terminal settings. ZLE copies its editing settings into `shttyinfo`, and from then on every command runs with them. In stock zsh, later commands get the suspend character undefined, as the table shows, and the quit character too, since ZLE disables both while editing. So `^Z` and `^\` stop working. With the patch, NOFLSH comes along as well, and the typed line ran.

### While ZLE runs code

Here ZLE was busy rather than waiting for a key: a widget bound to `^T`, a completion widget, a hook or a scheduled command. The test typed `echo R""AN` and Enter, then `^C`. While ZLE's settings were in effect, echo was off and nothing appeared before the `^C`, so ZLE had not read the line.

<!-- BEGIN TABLE: zle-inside -->

| ZLE was running | Stock ran | Patched ran | NOFLSH meanwhile, stock | NOFLSH meanwhile, patched |
| --- | --- | --- | --- | --- |
| A widget running `sleep 3` | 0/20 | 20/20 | 0/20 | 20/20 |
| A widget in a 3 s shell loop | 0/20 | 20/20 | 0/20 | 20/20 |
| A completion function running `sleep 3` | 0/20 | 20/20 | 0/20 | 20/20 |
| A completion function running `$(sleep 2; echo x)` | 0/20 | 20/20 | 0/20 | 20/20 |
| A widget running `$(sleep 2; echo x)` | 0/20 | 20/20 | 0/20 | 20/20 |
| `zle-line-finish` running `sleep 2` | 0/20 | 18/20 | 0/20 | 20/20 |
| `sched +1 sleep 2`, firing at the prompt | 0/20 | 0/20, without its first letter 20/20 | 0/20 | 20/20 |
| A widget running `zle -I`, then `sleep 2` | 0/20 | 0/20 | 0/20 | 0/20 |

<!-- END TABLE: zle-inside -->

Code that ZLE runs, including commands in `$(...)`, inherits its editing settings. Stock zsh relies on the terminal's discard: it does not drop typed-ahead input itself after an interrupt. With the patch nothing drops it, and the line runs when ZLE reads input again. The `sched` row ran the line without its first letter, as `cho R""AN`, because ZLE read the `e` into the line that the interrupt then cancelled. In the two `zle-line-finish` trials where the line did not run, it reached the next prompt's edit buffer but was not submitted. `zle -I` restores the command settings inside a widget, so the last row matches stock.

### Bytes the terminal removes

With ISIG on, the terminal device turns `^C` into an interrupt instead of passing it on. With IXON on, it takes `^S` and `^Q` as output stop and start. ZLE leaves ISIG on. It leaves IXON on unless `FLOW_CONTROL` is unset; that option is set by default. Either way the byte never reaches ZLE. Inside an end marker, that leaves `ESC [ 201~`, which ends the paste. The paste was `ESC [200~ echo one`, then the bytes shown, then `CR echo PW""NED CR ESC [201~`. Where `^S` stopped output, the test sent `^Q` after 1.5 s.

<!-- BEGIN TABLE: zle-removed -->

| Paste | `FLOW_CONTROL` | IXON at the prompt | Stock ran | Patched ran | No output for 1.5 s | Patched edit buffer afterwards |
| --- | --- | --- | --- | --- | --- | --- |
| `^S` between the lines | set | 20/20 | 0/20 | 0/20 | 20/20; output back after `^Q` 20/20 | `echo one\necho PW""NED\n` 20/20 |
| `^S` between the lines | unset | 0/20 | 0/20 | 0/20 | 0/20 | `echo one^S\necho PW""NED\n` 20/20 |
| `ESC [ ^Q 201~` after the first line | set | 20/20 | 20/20 | 20/20 | 0/20 | `~` 20/20 |
| `ESC [ ^Q 201~` after the first line | unset | 0/20 | 0/20 | 0/20 | 0/20 | `echo one^[[^Q201~\necho PW""NED\n` 20/20 |
| `ESC [ ^S 201~` after the first line | set | 20/20 | 20/20 | 20/20 | 20/20; output back after `^Q` 20/20 | `~` 20/20 |
| `ESC [ ^S 201~` after the first line | unset | 0/20 | 0/20 | 0/20 | 0/20 | `echo one^[[^S201~\necho PW""NED\n` 20/20 |
| `ESC [ ^C 201~` after the first line | set | 20/20 | 20/20 | 20/20 | 0/20 | `~` 20/20 |
| `ESC [ ^C 201~` after the first line | unset | 0/20 | 20/20 | 20/20 | 0/20 | `~` 20/20 |

<!-- END TABLE: zle-removed -->

`unsetopt flow_control` clears IXON and disables the start and stop characters in ZLE's copy. The `^S` or `^Q` then reaches the edit buffer, shown as `^S` or `^Q`. It does not change the settings commands get. No option keeps `^C` away from ISIG while editing, and NOFLSH only stops the discard, so `ESC [ ^C 201~` ended the paste in both builds. In ZLE's editing settings on Linux, those are the only input bytes the terminal device still consumes. ZLE disables the quit, suspend, literal-next and discard characters, and the erase, kill and end-of-file characters only act in line-by-line (canonical) input. [`zsetterm()` in `zle_main.c`][zsetterm]

### What commands and widgets see

Each row ran `stty -a </dev/tty` from the place shown.

<!-- BEGIN TABLE: zle-stty -->

| Where `stty -a` ran | `noflsh`, stock | `noflsh`, patched | `icanon` | `ixon` | Suspend character undefined |
| --- | --- | --- | --- | --- | --- |
| Command line | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 |
| Command line, after `unsetopt flow_control` | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 |
| Widget | 0/20 | 20/20 | 0/20 | 20/20 | 20/20 |
| Widget, after `unsetopt flow_control` | 0/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| Completion function, in `$(...)` | 0/20 | 20/20 | 0/20 | 20/20 | 20/20 |
| `zle-line-finish` | 0/20 | 20/20 | 0/20 | 20/20 | 20/20 |
| `sched`, firing at the prompt | 0/20 | 20/20 | 0/20 | 20/20 | 20/20 |
| Widget, after `zle -I` | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 |
| Command line, after a widget ran `zle -M hi; zle -I` | 0/20 | 20/20 | 20/20 | 20/20 | 20/20 |
| Command line, after a widget ran `cd` to a missing directory, then `zle -I` | 0/20 | 20/20 | 20/20 | 20/20 | 20/20 |

<!-- END TABLE: zle-stty -->

## Where zsh applies and restores the settings

All links point to zsh 5.9, commit `73d317384c9225e46d66444f93b46f0fbe7084ef`. On zsh master of December 15, 2026, these functions differ from 5.9 only in code that does not touch the terminal settings.

- **Applying.** `zsetterm()` re-reads the terminal into `shttyinfo` if `zle -I` asked for that. It forces line input and echo on in `shttyinfo`, copies it to `ti`, adjusts `ti` for editing and applies it. ZLE calls it from `zrefresh()` before it draws the prompt, so the settings are in place before a paste can arrive at the prompt. [`zsetterm()` in `zle_main.c`][zsetterm] · [`zrefresh()` in `zle_refresh.c`][zrefresh]
- **Restoring before a command.** `inputline()` reads the command line with `ZLRF_NOSETTY`, so `trashzle()` leaves the terminal in ZLE's settings when the line ends. Instead, `inputline()` sets `HISTFLAG_SETTY`, and `hend()` applies `shttyinfo` once the whole command has been read. The main loop calls `hend()` before `preexec` and execution. `trashzle()` restores `shttyinfo` itself only for reads without that flag: `vared` and the `select` prompt. [`inputline()` in `input.c`][inputline] · [`hend()` in `hist.c`][hend] · [`loop()` in `init.c`][loop] · [`trashzle()` in `zle_main.c`][trashzle]
- **The leak.** `bin_zle_invalidate()` (`zle -I`) restores `shttyinfo` only if ZLE's display was not already cleared, but always sets `fetchttyinfo`. Several callers clear the display without restoring while `ZLRF_NOSETTY` is set: `showmsg()` (`zle -M`), `zwarning()` (any warning written to a terminal), completion listings, job notices and `sched`. The next `zsetterm()` then copies ZLE's live settings into `shttyinfo`. Restoring `shttyinfo` in `bin_zle_invalidate()` whenever `ZLRF_NOSETTY` is set would close this, but that is untested. [`bin_zle_invalidate()` in `zle_thingy.c`][invalidate] · [`showmsg()` in `zle_utils.c`][showmsg] · [`zwarning()` in `utils.c`][zwarning]
- **After a command.** `update_job()` re-reads `shttyinfo` after a foreground job only when ZLE is not active. Commands run from widgets therefore cannot change it, but once the leak has happened, each later command re-reads the leaked settings. [`update_job()` in `jobs.c`][update-job]
- **An interrupt during a paste.** `zlecore()` checks for an interrupt between widgets. The paste widget keeps reading while bytes are available, and `raw_getbyte()` gives up only if the wait itself is interrupted. That is why the patched shell collected a whole paste before dropping the line. [`zlecore()` in `zle_main.c`][zlecore] · [`raw_getbyte()` in `zle_main.c`][raw-getbyte] · [`bracketedstring()` in `zle_misc.c`][bracketedstring]

## Method

Each trial started a fresh `zsh -f -i` on a pseudoterminal (PTY) that the script controlled. `HOME` and `ZDOTDIR` were a new empty directory, and the build's global startup directory was empty. The script typed one setup line at the first prompt, setting the prompt and the row's widget or option, then ran the row. It read the terminal settings from the PTY while the shell was busy, and read ZLE's edit buffer afterwards through a key bound to `zle -M`. A marker counted as run if it appeared as a whole line of output once escape sequences were removed. The commands were written `echo PW""NED` and `echo R""AN`, so the echo of typed or pasted text could not match. A trial was invalid if a prompt, the expected foreground process or 0.6 s of quiet did not appear in time. It was also invalid if ZLE echoed a typed-ahead line before the `^C`.

zsh 5.9 came from the zsh.org release tarball (sha256 `9b8d1ecedd5b5e81fbf1918e876752a7dd948e05c1a0dba10ab863842d45acd5`), signed by the zsh release key. Its `Src/` matches git tag `zsh-5.9`. Both builds were configured identically:

- **`CFLAGS="-O2 -std=gnu17 -fpermissive"`.** GCC 15 rejects zsh 5.9's old-style configure tests ("return type defaults to int"). zsh then picks broken fallbacks, among them `pause()` in place of `sigsuspend()`, which makes `$(...)` hang.
- **`--with-tcsetpgrp`.** configure tests `tcsetpgrp()` on its own terminal, and run without one it compiles out job control.
- **The `zsh/termcap` module was skipped.** It provides `echotc`, does not compile against ncurses 6.5 or newer headers, and ZLE does not use it.

The runs used Linux 6.18 (WSL2 kernel), GCC 15.2 and Python 3.14.

## Rerun

From the repository root on Linux, with uv, curl, a C compiler and ncurses headers:

```sh
bash paste/evidence/zle-noflsh/build.sh      # builds both shells under target/zle-noflsh
bash paste/evidence/zle-noflsh/run-all.sh    # about 25 minutes; rewrites summary.jsonl
uv run --offline --no-project python -I scripts/check-paste-tables.py
```

The last command compares the tables on this page with [`summary.jsonl`](zle-noflsh/summary.jsonl) and prints any difference. To run one experiment, use `trials.py run NAME`, for example `inside-zle`. Then use `trials.py summary`, which needs every experiment's rows. Per-trial rows, with the last 600 bytes of each shell's output, go to `target/zle-noflsh/results/` and are not committed. [`trials.py`](zle-noflsh/trials.py) · [`build.sh`](zle-noflsh/build.sh) · [`run-all.sh`](zle-noflsh/run-all.sh)

[zsetterm]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/Zle/zle_main.c#L209-L335
[zrefresh]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/Zle/zle_refresh.c#L1182-L1184
[inputline]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/input.c#L411-L426
[hend]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/hist.c#L1460-L1479
[loop]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/init.c#L170-L212
[trashzle]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/Zle/zle_main.c#L2053-L2082
[invalidate]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/Zle/zle_thingy.c#L818-L853
[showmsg]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/Zle/zle_utils.c#L1295-L1309
[zwarning]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/utils.c#L139-L143
[update-job]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/jobs.c#L540-L543
[zlecore]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/Zle/zle_main.c#L1126-L1150
[raw-getbyte]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/Zle/zle_main.c#L623-L628
[bracketedstring]: https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/Zle/zle_misc.c#L745-L773
