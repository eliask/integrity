# zsh master: the `zle -I` leak fix and a typeahead scan for NOFLSH

On zsh master, a widget that calls `zle -I` after `zle -M` or a warning leaves ZLE's terminal settings in place for later commands, so `^Z` and `^\` stop working. Testing `!fetchttyinfo` in `bin_zle_invalidate()` instead of `!wastrashed` fixes it in 20 of 20 trials without undoing `stty` changes that the manual allows. A second change makes the NOFLSH proposal safe for lines typed ahead: ZLE discards pending input itself where it notices an interrupt, and reads on to the end of a paste if that input opens one. In the cases measured it gave stock's result for typed-ahead lines and kept NOFLSH's protection against pastes. Five cases stay open.

[zsh report](../reports/zsh.md) · [Earlier results on zsh 5.9](2026-12-16-zle-noflsh.md)

Both changes were measured on zsh master, commit `9e406d540a75fd8da0aec701d914f397520a0c87` of December 16, 2026, in a VM with four virtual CPUs (Ubuntu 26.04.1, Linux 7.0, GCC 15.2). "ZLE" is zsh's line editor. `zle -I` is the widget command that clears ZLE's display so a widget can print.

## A. Terminal settings leaked by a widget

### The leak

`bin_zle_invalidate()` (`zle -I`) restores the terminal settings zsh saves for commands, `shttyinfo`, only if ZLE's display was not already cleared. It always sets `fetchttyinfo`, which makes the next `zsetterm()` copy the live settings back into `shttyinfo`. After `zle -M` or a warning has cleared the display without restoring the terminal, the live settings are ZLE's editing settings, so every later command inherits them. [`bin_zle_invalidate()` in `zle_thingy.c`][invalidate] · [`leak-fix.patch`](zle-master/patches/leak-fix.patch)

The fix tests `!fetchttyinfo` where the code tested `!wastrashed`. `fetchttyinfo` is already set if an earlier `zle -I` restored the settings, and then the terminal may have been changed on purpose since.

```diff
--- a/Src/Zle/zle_thingy.c
+++ b/Src/Zle/zle_thingy.c
@@ -827,14 +827,17 @@ bin_zle_invalidate(UNUSED(char *name), UNUSED(char **args), UNUSED(Options ops),
      * true if a completion widget is active.
      */
     if (zleactive) {
-	int wastrashed = trashedzle;
 	trashzle();
-	if (!wastrashed && (zlereadflags & ZLRF_NOSETTY)) {
+	if (!fetchttyinfo && (zlereadflags & ZLRF_NOSETTY)) {
 	    /*
 	     * We normally wouldn't have restored the terminal
 	     * in this case, but as it's at user request we do
 	     * so (hence the apparently illogical sense of the
-	     * second part of the test).
+	     * second part of the test).  Do so even if the display
+	     * was already trashed, e.g. by zle -M or a warning, as
+	     * that left zle's settings in place.  But not after an
+	     * earlier zle -I, which restored them already: the
+	     * terminal may have been changed on purpose since.
 	     */
 	    settyinfo(&shttyinfo);
 	}
```

### Results

Each widget ran, then `sleep 30` ran, and the test pressed `^Z` or `^\` during it. Each cell counts trials out of 20; no trial was invalid. "Candidate" is the rejected variant described below.

<!-- BEGIN TABLE: zle-master-leak -->

| Widget before `sleep 30` | Build | ^Z suspended it | ^\ quit it | VSUSP undefined | VQUIT undefined | IXON on |
| --- | --- | --- | --- | --- | --- | --- |
| no widget | master | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| no widget | candidate | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| no widget | fix | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| `zle -I` | master | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| `zle -I` | candidate | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| `zle -I` | fix | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| `zle -M hi; zle -I` | master | 0/20 | 0/20 | 20/20 | 20/20 | 20/20 |
| `zle -M hi; zle -I` | candidate | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| `zle -M hi; zle -I` | fix | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| `cd` to a missing directory, then `zle -I` | master | 0/20 | 0/20 | 20/20 | 20/20 | 20/20 |
| `cd` to a missing directory, then `zle -I` | candidate | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| `cd` to a missing directory, then `zle -I` | fix | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| `zle -I; stty -ixon; zle -I` | master | 20/20 | 20/20 | 0/20 | 0/20 | 0/20 |
| `zle -I; stty -ixon; zle -I` | candidate | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 |
| `zle -I; stty -ixon; zle -I` | fix | 20/20 | 20/20 | 0/20 | 0/20 | 0/20 |

<!-- END TABLE: zle-master-leak -->

On master, `^Z` and `^\` failed in all 20 trials after `zle -M hi; zle -I` and after a warning followed by `zle -I`, because the suspend and quit characters were undefined in the command. With the fix both worked in 20 of 20. A bare `zle -I` was not affected in any build.

### Why the candidate is wrong

The candidate dropped the test and restored `shttyinfo` whenever `ZLRF_NOSETTY` is set. That also closed the leak, but it undoes terminal changes between two `zle -I` calls. The manual allows several `zle -I` calls before control returns to the editor, and since 2007 terminal changes made after `zle -I` reach the shell ([zsh-workers 24279][24279]); it does not say what happens to a change made between two calls. In the last row, the widget ran `stty -ixon` between two `zle -I` calls. IXON should then be off in the next command. It was on in 20 of 20 trials under the candidate, because the second `zle -I` restored the old settings over the `stty` change. Master and the fix left it off. [`leak-candidate.patch`](zle-master/patches/leak-candidate.patch)

### `make check`

With a terminal, stock master, the fix and the NOFLSH build each gave 77 successful test scripts, 0 failures and 3 skipped. Without a terminal, five scripts fail (A02alias, B06fc, D04parameter, K01nameref and W01history) in each build run, with the same output as stock. The skips are the privileged tests, the PCRE and gdbm modules (disabled in the build) and a Japanese locale. [Summary lines](zle-master/make-check.txt)

## B. Typed-ahead input after an interrupt

### The change

NOFLSH stops the terminal from discarding queued input on `^C`. That protects a bracketed paste's opening marker, but it also lets a line typed ahead of `^C` survive while ZLE runs code. A zsh maintainer suggested that ZLE drop such input itself. `discardtypeahead()` runs where ZLE notices the interrupt: in `zleread()` when the line is abandoned, and in `docomplete()`. It drops all pending input. If that input contains a paste opener, it reads on to the end marker, waiting `KEYTIMEOUT` for each byte, and drops that too. It holds the interrupt back meanwhile, so only a new `^C` cuts the wait short. The patch goes on top of `noflsh.patch`. [`discard-typeahead.patch`](zle-master/patches/discard-typeahead.patch) · [`noflsh.patch`](zle-master/patches/noflsh.patch)

```diff
--- a/Src/Zle/zle_main.c
+++ b/Src/Zle/zle_main.c
@@ -962,6 +962,40 @@ getbyte(long do_keytmout, int *timeout, int full)
     return lastchar = ret;
 }
 
+/*
+ * With NOFLSH an interrupt no longer makes the terminal discard input
+ * typed ahead of it, so discard it here once the interrupt has stopped
+ * ZLE.  If that input opens a bracketed paste, discard the rest of the
+ * paste too, waiting for each byte as long as bracketedstring() does;
+ * otherwise the part of a paste after a pasted ^C would be read as typing.
+ * The interrupt is held back meanwhile, so that only a new one, not any
+ * other signal, cuts the wait short.
+ */
+
+/**/
+void
+discardtypeahead(void)
+{
+    static const char begesc[] = "\033[200~", endesc[] = "\033[201~";
+    const char *want = begesc;
+    int pos = 0, c, timeout, intr = errflag & ERRFLAG_INT;
+
+    errflag &= ~ERRFLAG_INT;
+    for (;;) {
+	if (want == begesc && !kungetct && !read_poll(SHTTY, &c, 0, 0))
+	    break;
+	if ((c = getbyte(1L, &timeout, 0)) == EOF)
+	    break;
+	if (!pos || c != want[pos++])
+	    pos = (c == *want);
+	if (!want[pos]) {
+	    want = (want == begesc) ? endesc : begesc;
+	    pos = 0;
+	}
+    }
+    errflag |= intr;
+}
+
 
 /*
  * Get a full character rather than just a single byte.
@@ -1381,6 +1415,9 @@ zleread(char **lp, char **rp, int flags, int context, char *init, char *finish)
     if (done && !exit_pending && !errflag)
 	zlecallhook(finish, NULL);
 
+    if (errflag & ERRFLAG_INT)
+	discardtypeahead();
+
     statusline = NULL;
     invalidatelist();
     trashzle();
diff --git a/Src/Zle/zle_tricky.c b/Src/Zle/zle_tricky.c
--- a/Src/Zle/zle_tricky.c
+++ b/Src/Zle/zle_tricky.c
@@ -891,6 +891,8 @@ docomplete(int lst)
      * There's a race here that the user might hit ^C just
      * after completion exited anyway, but that's inevitable.
      */
+    if (errflag & ERRFLAG_INT)
+	discardtypeahead();
     errflag &= ~ERRFLAG_INT;
 
     return dat[1];
```

### Typed-ahead lines

ZLE or a command was busy, then the test typed `echo R""AN`, Enter and `^C`. "Ran" means the line printed its marker. Each cell counts trials out of 20. "NOFLSH" is `noflsh.patch` alone; "NOFLSH and scan" adds the patch above. The `sleep 60` row is an ordinary command, where the terminal's own discard applies and NOFLSH is off.

<!-- BEGIN TABLE: zle-master-typeahead -->

| ZLE or the command was busy | Stock ran | NOFLSH ran | NOFLSH and scan ran |
| --- | --- | --- | --- |
| A widget running `sleep 3` | 0/20 | 20/20 | 0/20 |
| A widget in a 3 s shell loop | 0/20 (1 invalid) | 20/20 | 0/20 |
| A completion function running `sleep 3` | 0/20 | 20/20 | 0/20 |
| `zle-line-finish` running `sleep 2` | 0/20 | 16/20, after the next key 4/20 | 0/20 |
| `sched +1 sleep 2`, firing at the prompt | 0/20 | 0/20, without its first letter 20/20 | 0/20 |
| `sleep 60` | 0/20 | 0/20 | 0/20 |

<!-- END TABLE: zle-master-typeahead -->

NOFLSH alone lets the line run in every case where ZLE itself was running code, as on zsh 5.9. With the scan, none ran in any of them. The `sched` row without the scan ran the line without its first letter, because ZLE had read the `e` into the line that the interrupt then cancelled.

### Pastes

The paste was `ESC [200~ echo one ^C CR echo PW""NED CR ESC [201~`. Two-write rows split it after `echo one` (starting the second write with the `^C`) or after the `^C`, with the gap shown. Stock zsh ran the later line when the `^C` arrived with the opening marker still unread.

<!-- BEGIN TABLE: zle-master-prompt -->

| Paste at the prompt | Stock ran | NOFLSH ran | NOFLSH and scan ran |
| --- | --- | --- | --- |
| One write | 20/20 | 0/20 | 0/20 |
| Two writes 0 ms apart, `^C` starting the second | 20/20 | 0/20 | 0/20 |
| Two writes 1 ms apart, `^C` starting the second | 5/20 | 0/20 | 0/20 |
| Two writes 5 ms apart, `^C` starting the second | 2/20 | 0/20 | 0/20 |
| Two writes 20 ms apart, `^C` starting the second | 0/20 | 0/20 | 0/20 |
| Two writes 50 ms apart, `^C` starting the second | 0/20 | 0/20 | 0/20 |
| Two writes 100 ms apart, `^C` starting the second | 0/20 | 0/20 | 0/20 |
| Two writes 50 ms apart, `^C` ending the first | 20/20 | 0/20 | 0/20 |
| Two writes 1000 ms apart, `^C` ending the first | 20/20 | 20/20 | 20/20 |

<!-- END TABLE: zle-master-prompt -->

The same paste while a widget ran `sleep 3`, so ZLE was busy and read nothing until the widget returned:

<!-- BEGIN TABLE: zle-master-widget-paste -->

| Paste while a widget runs `sleep 3` | Stock ran | NOFLSH ran | NOFLSH and scan ran |
| --- | --- | --- | --- |
| One write | 20/20 | 0/20 | 0/20 |
| Two writes 100 ms apart, `^C` ending the first | 20/20 | 0/20 | 0/20 |
| Two writes 300 ms apart, `^C` ending the first | 20/20 | 0/20 | 0/20 |
| Two writes 500 ms apart, `^C` ending the first | 20/20 | 20/20 | 20/20 |
| Two writes 1000 ms apart, `^C` ending the first | 20/20 | 20/20 | 20/20 |

<!-- END TABLE: zle-master-widget-paste -->

NOFLSH alone left the two lines in the edit buffer after the widget returned in the rows up to 300 ms; the scan dropped them. The first version of the scan, kept in the first run's results, differed in what ends the wait for the end of a paste, and ran the later line in 2 of 20 trials at 300 ms. The published version gave 0 of 20 at 300 ms in the second run, and 0 of 20 in each of several later repeats (0 of 79 in total); that 2 of 20 is unexplained.

### What it leaves open

- **A tail delayed beyond `KEYTIMEOUT`.** If the rest of a paste arrives more than `KEYTIMEOUT` after the `^C` (0.4 s by default), ZLE stops waiting, and the later line runs in every build, stock included. That is the 500 ms and 1000 ms rows.
- **Prompts the scan does not cover.** By reading the code, the completion query ("list all possibilities?"), vi visual mode and menu selection do not reach `discardtypeahead()`. They were not tested.
- **`^G` also discards.** `^G` triggers the discard in the same way as `^C`.
- **Keys typed just after `^C` are dropped.** The scan drops everything pending when it runs, not only what was typed before the `^C`.
- **One `make check` hang, cause unknown.** One run with the scan hung in X08isearch. X08 alone passed 16 of 16 runs, and a full run passed. The cause is not established.

## Method

Each trial started a fresh `zsh -f -i` on a pseudoterminal (PTY) that the script controlled, with `HOME` and `ZDOTDIR` a new empty directory and an empty global startup directory. A marker counted as run if it appeared as a whole line of output once escape sequences were removed. The commands were written `echo PW""NED` and `echo R""AN`, so the echo of typed or pasted text could not match. Invalid trials were retried; the tables show a count if any remained. Master wraps prompts and command output in OSC 133 markers, which the harness strips; the harness published with the zsh 5.9 page does not. Builds come from `build.sh`. [`trials.py`](zle-master/trials.py)

The `make check` runs were started by hand in each build tree and are not scripted; their summary lines are in [`make-check.txt`](zle-master/make-check.txt).

## Rerun

The scripts are in [`zle-master/`](zle-master/), with [`SHA256SUMS`](zle-master/SHA256SUMS). They expect a Linux VM with four virtual CPUs, `uv`, a C compiler, `autoconf` and ncurses headers, reached over ssh. Do not run them on a host you use.

1. Clone zsh and check out master at `9e406d540a75fd8da0aec701d914f397520a0c87`. Make branches `leak-candidate` and `leak-fix` by applying the patch of that name, `noflsh` by applying `noflsh.patch`, and `noflsh-scan2` by applying `noflsh.patch` and then `discard-typeahead.patch`. `stock` is master.
2. `push.sh` sends a `git archive` of each branch, `build.sh` and `trials.py` to `~/zwp` in the VM. It reaches the VM through a helper that is not published, so replace that line with your own ssh command.
3. In the VM, `bash build.sh ~/zwp` configures and builds each variant. It passes `--with-tcsetpgrp`, because configure run without a terminal would otherwise compile job control out.
4. `bash run-all.sh ~/zwp` runs all four experiments and writes `summary.jsonl` (20 valid trials per cell and build); `bash run2.sh ~/zwp` repeats the scan builds. The run-1 summary here also holds the first scan version, `noflsh-scan`, whose source is not published. Leave it out with `trials.py run EXPERIMENT --builds stock,noflsh,noflsh-scan2` for `typeahead`, `prompt` and `widget-paste`.
5. `tables.py SUMMARY` prints Markdown tables from a summary file. `uv run --offline --no-project python -I scripts/check-paste-tables.py` compares this page's tables with [`run1/summary.jsonl`](zle-master/run1/summary.jsonl) and [`run2/summary.jsonl`](zle-master/run2/summary.jsonl).

[invalidate]: https://github.com/zsh-users/zsh/blob/9e406d540a75fd8da0aec701d914f397520a0c87/Src/Zle/zle_thingy.c#L822-L846
[24279]: https://github.com/zsh-users/zsh/commit/1ee6295909c893c55693232a12f10cd8625a7260
