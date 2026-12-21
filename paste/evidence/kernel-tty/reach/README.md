# The operation-reach test on Windows: automated results (interim)

**Interim: the owner's 17 physical-key units have not run yet. Every other scheduled arm has.** A paste sent as one identified operation through a side channel reached the test editor from real WezTerm on Windows: directly into WSL, inside stock Zellij 0.46.0, and in a pane hosted by a WSL WezTerm mux server. Every automated history ended as [the frozen prediction](../prereg-reach/README.md) said. There was no wrong recipient, duplicate effect, silent loss or falsely successful result. Escape-sequence frames cannot carry the operation across the Windows pseudoconsole (the console host between WezTerm and `wsl.exe`). WezTerm's bundled console host drops the first 256 bytes of any input frame longer than 256 bytes and passes the rest on as typed text.

Nothing in WezTerm, Zellij or Windows was modified, so none of the 300-line Zellij budget was used. The gap left for a Zellij change is availability after a pane switch. When a paste followed a switch immediately, the sender still saw the previous pane's label for a moment. It refused 27 of 60 such pastes, and it never delivered one to the wrong pane.

## Why the side channel, and what the frames tell us

An operation has to reach the right interaction once, be ordered against Enter, and report back. The design sends it outside the terminal byte stream: a clipboard helper on Windows hands it over a loopback socket to a session service in WSL, which delivers it to the editor that published the label shown on screen. The terminal stream carries only what it carries today. The survey measured whether an in-band carrier (the operation as an escape-sequence frame in the byte stream) would be cheaper. It would not be:

- **Into the application**, WezTerm's bundled console host passes a frame of up to 256 bytes intact. In a longer frame it loses the first 256 bytes, introducer included, and delivers the rest as ordinary input: the body arrives as typed text followed by a stray `ESC \`. This happened in all 53 trials with 4 KiB and 64 KiB frames, and at each size tested from 257 bytes up. A Windows console recorder in place of `wsl.exe` sees the same loss, so it happens in the console host, not in `wsl.exe`. The inbox Windows console host passes at least 304 bytes but loses the first 4,096 bytes of a 4,100-byte frame. An in-band carrier that ever exceeds the limit turns paste content into typed input, the failure this project is about.
- **Out of the application**, APC and DCS frames, and OSC frames without a numeric command, never leave the console host, at any size. WezTerm's user variable (OSC 1337 SetUserVar) and the window title (OSC 2) do arrive, so a short reply can travel back. The round-trip gate GT2 passed on the direct arm.
- **Through Zellij**, no frame and no user variable from the application arrives. Only its window title reaches WezTerm, inside the title Zellij sets. Zellij keeps bracketed paste on at the outer terminal from its own start and frames pastes for the inner application according to that application's mode.
- **Through the mux server**, the pane's pty is in WSL and no console host is in the path. Frames into the application arrive intact at every size, and the user variable arrives from it.

A side channel therefore works everywhere the operation must go, an in-band carrier of unrestricted size works only through the mux, and the mux arm ran the same 14 histories with the same results.

## Results

Every trial below ran with synthetic payloads that passed [the payload validator](../../../experiments/operation-model/reach/payload.py). Every possible cut of every payload is an empty string or a `: reach-...` no-op ([`payloads.tsv`](payloads.tsv)), and every shell that read one ran without rc files, with an empty PATH, in a scratch HOME. [`observed.tsv`](observed.tsv) has every cell, the frozen judge's verdict and every trial.

### Carrier survey (507 trials)

| Arm | What it is | Cells | Predicted | Observed |
| --- | --- | ---: | ---: | --- |
| L | Linux pty, no Windows | 32 | 32 | 32 match |
| C | own instrument hosting WezTerm's console host, both directions recorded | 32 | 0 | all 32 X resolved |
| D | real WezTerm into WSL | 35 | 0 | all 35 X resolved |
| Z | real WezTerm into stock Zellij | 35 | 11 | 10 match, KZ20 differs; 24 X resolved, KZ30 without a majority |
| M | real WezTerm, pane hosted by a WSL mux server | 35 | 0 | all 35 X resolved |

Where a frame entered Zellij intact (64-byte frames), the published Zellij behaviour held: APC intact, OSC absent, DCS altered. Pasted control bytes (`^C`, `^Z`, `^\`, CR, LF) arrived unchanged in every arm, framed or bare as the mode said, with one exception. With bracketed paste off, WezTerm rewrites a bare pasted CR or LF to CRLF on the direct arm and a bare LF to CR on the mux arm, its newline canonicalisation for pastes.

**Placing the Windows-side losses**, by the protocol's table:

| Observation | Placement |
| --- | --- |
| L intact, C loses the first 256 bytes of long frames | Windows side; a Windows console recorder shows the same loss without `wsl.exe` (supplementary probe, 42 frames), so it happens in the bundled console host's input path |
| C and D lose the same bytes | WezTerm adds no frame loss of its own |
| C keeps a bare CR or LF, D turns it into CRLF | WezTerm's paste newline canonicalisation |
| D loses long frames, M keeps them | bypassing the console host with the mux server avoids the loss |
| Frames fail, the side channel succeeds | carrier limitation, not an operation-model failure |

### Operation histories

| Arm | Cells | Frozen judge | Outcomes |
| --- | ---: | --- | --- |
| L (Python stand-in for the Lua sender) | 14 | 14 match | all as predicted |
| D | 14 | 12 match; H12, H13 marked "gate unavailable" | all 14 as predicted (see judge defect below) |
| Z | 18 | 16 "invalid by the frozen requirement", H12 and H13 "gate unavailable" | all 16 predicted cells as predicted |
| M (conditional, qualified) | 14 | 14 match | all as predicted |

Z15 (switch between two cooperating panes, paste at once) delivered 15 of 30 to the new pane and refused 15. Each refusal was the sender seeing the old pane's label, whose publication had already ended. Z16 (switch from an editor to a legacy pane, paste at once) gave 18 ordinary pastes to the legacy pane and 12 refusals, all with two labels on screen. That makes 60 switches with no wrong recipient, and the judge could classify every one. Z17 (old publication after a WezTerm restart) was refused, and Z18 (fresh binding after reattach) applied once.

**Gates.** GT1 (the test configuration holds Enter until a signal releases it): held in 3 of 3 on D and 3 of 3 on Z. GT2 (a publication-shaped reply to Lua and back): intact in 3 of 3 on D, no round trip in 3 of 3 on Z.

**Conditional arms.** The in-band carrier on D does not qualify, because no frame kind arrives intact at all three sizes. The in-band carrier on Z does not qualify, as predicted. M qualifies and ran (above). The mux-native carrier MN also qualifies by the frozen check, because frames are intact downstream and the user variable is intact upstream. It did not run: it needs an operation carrier implemented in the frames themselves, and the build did not include one.

**Failure controls.** SF1: the inert frame survived as bytes at the legacy recorder and was flagged. SF2: across a reader transition the frame was absent in 3 of 3. DE1: the judge flagged the deliberate duplicate in 3 of 3.

**Stop conditions:** none outside DE1, where the duplicate is the point of the control.

### Disagreements and judge defects

| Cell | What happened | Class |
| --- | --- | --- |
| KZ20 | The prediction (mode 2004 reaches WezTerm) came from a published run that counted Zellij's own `ESC [?2004h` at client start. Here, during the trial, the application's own 2004h never crossed Zellij; the tap shows Zellij setting it only when a Zellij client starts. | Contract underspecified: whether a mode the multiplexer sets on its own counts as "reaching" the terminal |
| H01-Z to Z18-Z | The frozen requirement ties every Z operation cell to KZ34, the survey's user-variable observation, which Zellij drops. The Z sender never used user variables. It bound through the label the editor draws, read from the screen by Lua, and that works through Zellij. | Contract underspecified: the requirement does not say which Lua observation establishes the binding |
| H12, H13 on D and Z | The frozen judge compares GT1's result with "holds Enter until the signal", but it stores X-prediction results with their count ("... signal 3"), so the gate never reads as passed. GT1 passed 3 of 3 on both arms. | Implementation misses the contract, in the judge. Left unfixed because the judge is frozen. The outcomes all match. |
| KZ30 | Two of its three trials, and four trials of other control-byte cells, began with the tail of a 64 KiB frame from an earlier trial. Zellij passed that text on at about 5 KB/s, after the earlier trial had timed out. In five of the six the cell's own byte followed the leftover intact; in the sixth (T0397) it arrived intact only in the next trial's recording. | Measurement does not establish the outcome |

Zellij also read the introducer of a 64-byte DCS frame (`ESC P`) as Alt+P, its key for pane-group selection. In two of the four deliveries, the text that followed, typed in that mode, closed the test pane. The tap captures and Zellij's log are kept outside the repository. The pane's session was replaced, and the trials that had failed against the missing pane ran again.

## How it was run, and what stood in for what

- **Stand-ins.** On D, Z and M, a command file polled by the test configuration's Lua calls the same functions as the Ctrl+Shift+V and Enter bindings, so no keystroke reaches the desktop. Every row says so. On L a Python sender replaces Lua and the helper, and the driver writes the terminal's bytes. On C the instrument replaces WezTerm and hosts the same console host. Pane switches use `zellij action move-focus` in place of the key.
- **Order.** Blocks ran in the order of [`trials.tsv`](../prereg-reach/trials.tsv), as the protocol says: survey, gates, operations, controls, then the conditional M arm once the judge had qualified it.
- **M route.** `wezterm cli proxy` lost its connection, so the GUI reached the WSL mux server, a Linux build of the same release unpacked from its package, through a TLS domain on 127.0.0.1 with throwaway certificates. While the proxy was still in use it started an unwanted default mux server, which was stopped by its PID.
- **OSC frames** sent into the application carry no numeric command (`ESC ] : reach-... ESC \`), because the payload rule forbids the `;` that a numbered OSC needs in anything a shell could read.
- **Expired results.** When an Enter overtook a submission before admission (H11), the session refused the operation as expired and the sender shows "expired". This was decided before the freeze.
- **Changed after the freeze** (the freeze commit, the first to add [`SHA256SUMS`](SHA256SUMS), holds the frozen hashes; the judge and the payload rules did not change):
  - The L arm's pty is now drained by a thread. Without it, nine 64 KiB upstream trials blocked in both attempts.
  - The Z arm now starts a fresh Zellij session when a trial has ended the previous one, which the DCS frame above did. Twenty trials had failed in both attempts against the missing pane.
  - The 29 trials ran a third time and are reported from that attempt. T0383 failed again, so KZ05 has two valid trials.
  - `driver.py --isolate` and [`winrec.c`](../../../experiments/operation-model/reach/winrec.c) were added after the survey, for the placement probe.

  [`SHA256SUMS`](SHA256SUMS) now lists the current files.
- **Before the judge was frozen** the harness was checked with at most two trials per cell in a separate directory. The predictions had been frozen before the harness existed, but some outcomes had been seen when the judge was frozen.
- **The clipboard** held only synthetic values while the test ran and was cleared at the end. It was not saved or restored. WezTerm's start-up housekeeping removed one old WezTerm log file of the owner's from its shared runtime directory.

The harness, 3,556 lines, is in [`reach/`](../../../experiments/operation-model/reach/):

| Component | Estimate | Lines |
| --- | ---: | ---: |
| Test WezTerm Lua configuration (`reach.lua`) | 100 to 180 | 256 |
| Windows clipboard helper (`clip.c`) | 100 to 180 | 196 |
| WSL session service (`service.py`) | 180 to 300 | 333 |
| Editor adapter and pane host (`editor.py`, `host.py`) | 100 to 180 | 267 |
| Raw recorder, Zellij tap and survey procedure (`recorder.py`, `tap.py`, `driver.py`) | 100 to 180 | 481 |
| Pseudoconsole instrument and Windows recorder (`conpty.c`, `winrec.c`) | 200 to 350 | 121 |
| Campaign procedures, process control, judge, payload rules and their test (`ops.py`, `rig.py`, `judge.py`, `payload.py`, `scripts/test-reach-payloads.py`) | 200 to 350 | 1,628 |
| Owner session (`owner.py`, not estimated) | | 274 |

The first four rows are the route a deployment would need, about 1,050 lines including their logging and test hooks. The rest is instrumentation, and it is well over its estimate. Most of the excess is process control on two operating systems, fault and barrier schedules, and the mux and Zellij set-ups. Nothing was installed: the Windows programs were built with the mingw-w64 cross compiler already in WSL, and the Linux mux server was unpacked from the release package into the build directory.

## The owner's block, and how to finish this page

The owner runs [`OWNER.md`](OWNER.md): one command opens a direct and a Zellij test window, the test editor shows each cue, and everything is torn down at the end. Then:

```sh
uv run --offline --no-project python -I paste/experiments/operation-model/reach/judge.py
```

fills U01 to U17 in `observed.tsv`. Only units completed with physical key presses count. The decision rule (protocol section 11) waits on them. So far the automated arms meet its conditions 3 and 4 (no unsafe event; typing and confirmed legacy paste work). They meet conditions 1 and 2 with stand-in key presses. For condition 5 they localize the remaining gap to the pane switch. A sender, or a Zellij integration that tells it which pane has focus, has to stop reading the previous pane's label in the moment after a switch.
