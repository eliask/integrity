# The operation-reach test on Windows: results

A paste sent as one identified operation through a side channel reached the test editor from real WezTerm on Windows: directly into WSL, inside Zellij, and in a pane hosted by a WSL WezTerm mux server. Every automated history ended as [the frozen prediction](../prereg-reach/README.md) said. Neither those histories nor the owner's physical key presses produced a wrong recipient, a duplicate effect, a silent loss or a falsely successful result. Escape-sequence frames cannot carry the operation across the Windows pseudoconsole that WezTerm 20240203 bundles, the 2024 console host between WezTerm and `wsl.exe`. It drops the first 256 bytes of any input frame longer than 256 bytes and passes the rest on as typed text. Newer console hosts passed the same frames whole in both directions.

The owner's physical keys found a failure the automated arms could not reach. When he pressed Enter together with Ctrl+Shift+V, the Enter arrived with Ctrl or Shift still held. The test configuration binds Enter only with no modifier, so that Enter skipped the sender's hold and went straight to the application. In three tries in the direct window WezTerm had already started the paste, and the Enter overtook it: the editor submitted its prompt, and the paste was refused as expired. By [the decision rule](../prereg-reach/protocol.md#11-decision-rule) frozen before the test, this sends the work back to the session-interface design, not on to an adopter in Zellij. [Amendment 1](#amendment-1-the-enter-fix-and-stock-zellij) fixed the sender. Under the owner's physical keys every Enter then waited for its paste, plain or with Ctrl+Shift still held, in 18 of 18 tries, directly and through official Zellij.

The frozen run's Zellij results ran on the owner's Zellij fork (0.46.0 plus 279 commits, 78f82c29), not on stock 0.46.0; the fork rewrites Zellij's stdin and paste code. [Amendment 1](#amendment-1-the-enter-fix-and-stock-zellij) reran every automated Zellij cell on official 0.46.0, built from its release tag. Every cell gave the fork's result except the pane-switch challenges, where stock Zellij refused more pastes and still delivered none to the wrong pane. The amendment also fixed the sender, and the owner's run with physical keys passed.

Nothing in WezTerm, Zellij or Windows was changed for the test, so none of the 300-line Zellij budget was used. A Zellij change would serve availability after a pane switch. When a paste followed a switch immediately, the sender still saw the previous pane's label for a moment. It refused 27 of 60 such automated pastes through the fork and 41 of 60 through stock Zellij, and it never delivered one to the wrong pane.

## Why the side channel, and what the frames tell us

An operation has to reach the right interaction once, be ordered against Enter, and report back. The design sends it outside the terminal byte stream: a clipboard helper on Windows hands it over a loopback socket to a session service in WSL, which delivers it to the editor that published the label shown on screen. The terminal stream carries only what it carries today. The survey measured whether an in-band carrier (the operation as an escape-sequence frame in the byte stream) would be cheaper. It would not be:

- **Into the application**, WezTerm's bundled console host passes a frame of up to 256 bytes intact. In a longer frame it loses the first 256 bytes, introducer included, and delivers the rest as ordinary input: the body arrives as typed text followed by a stray `ESC \`. This happened in all 53 trials with 4 KiB and 64 KiB frames, and at each size tested from 257 bytes up. A Windows console recorder in place of `wsl.exe` sees the same loss, so it happens in the console host, not in `wsl.exe`. The inbox Windows console host passes at least 304 bytes but loses the first 4,096 bytes of a 4,100-byte frame. An in-band carrier that ever exceeds the limit turns paste content into typed input, the failure this project is about. Both losses belong to these two hosts. Three newer builds, measured at the console host alone, passed every frame whole up to 70,000 bytes: ConPTY 1.25.261218001 and 1.26.261218002-preview from NuGet, and the OpenConsole in Windows Terminal Canary of 2026-12-19. Their versions, sources and hashes, the per-trial tables and the scripts are in [`newer-conpty/`](newer-conpty/).
- **Out of the application**, APC and DCS frames, and OSC frames without a numeric command, never leave the console host, at any size. WezTerm's user variable (OSC 1337 SetUserVar) and the window title (OSC 2) do arrive, so a short reply can travel back. The round-trip gate GT2 passed on the direct arm. The three newer console hosts let APC, DCS and unnumbered OSC frames of 64, 4,096 and 65,536 bytes out intact, and the title as sent. The bundled and inbox hosts re-emit the title as OSC 0.
- **Through the owner's Zellij fork**, no frame and no user variable from the application arrives. Only its window title reaches WezTerm, inside the title Zellij sets. Zellij keeps bracketed paste on at the outer terminal from its own start and frames pastes for the inner application according to that application's mode.
- **Through the mux server**, the pane's pty is in WSL and no console host is in the path. Frames into the application arrive intact at every size, and the user variable arrives from it.

A side channel therefore works everywhere the operation must go, and the mux arm ran the same 14 histories with the same results. Of the routes run end to end, an in-band carrier of unrestricted size works only through the mux. A newer console host may remove the pseudoconsole's limit, but neither the `wsl.exe` relay nor a newer WezTerm was run with one, and Zellij reads a DCS string's `ESC P` as the key Alt+P whatever host is in front of it.

## Automated results

Every trial below ran with synthetic payloads that passed [the payload validator](../../../experiments/operation-model/reach/payload.py). Every possible cut of every payload is an empty string or a `: reach-...` no-op ([`payloads.tsv`](payloads.tsv)), and every shell that read one ran without rc files, with an empty PATH, in a scratch HOME. [`observed.tsv`](observed.tsv) has every cell, the frozen judge's verdict and every trial.

### Carrier survey (507 trials)

| Arm | What it is | Cells | Predicted | Observed |
| --- | --- | ---: | ---: | --- |
| L | Linux pty, no Windows | 32 | 32 | 32 match |
| C | own instrument hosting WezTerm's console host, both directions recorded | 32 | 0 | all 32 X resolved |
| D | real WezTerm into WSL | 35 | 0 | all 35 X resolved |
| Z | real WezTerm into the owner's Zellij fork | 35 | 11 | 10 match, KZ20 differs; 24 X resolved, KZ30 without a majority |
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

### Disagreements and judge defects in the automated arms

| Cell | What happened | Class |
| --- | --- | --- |
| KZ20 | The prediction (mode 2004 reaches WezTerm) came from a published run that counted Zellij's own `ESC [?2004h` at client start. Here, during the trial, the application's own 2004h never crossed Zellij; the tap shows Zellij setting it only when a Zellij client starts. | Contract underspecified: whether a mode the multiplexer sets on its own counts as "reaching" the terminal |
| H01-Z to Z18-Z | The frozen requirement ties every Z operation cell to KZ34, the survey's user-variable observation, which Zellij drops. The Z sender never used user variables. It bound through the label the editor draws, read from the screen by Lua, and that works through Zellij. | Contract underspecified: the requirement does not say which Lua observation establishes the binding |
| H12, H13 on D and Z | The frozen judge compares GT1's result with "holds Enter until the signal", but it stores X-prediction results with their count ("... signal 3"), so the gate never reads as passed. GT1 passed 3 of 3 on both arms. | Implementation misses the contract, in the judge. Left unfixed because the judge is frozen. The outcomes all match. |
| KZ30 | Two of its three trials, and four trials of other control-byte cells, began with the tail of a 64 KiB frame from an earlier trial. Zellij passed that text on at about 5 KB/s, after the earlier trial had timed out. In five of the six the cell's own byte followed the leftover intact; in the sixth (T0397) it arrived intact only in the next trial's recording. | Measurement does not establish the outcome |

Zellij also read the introducer of a 64-byte DCS frame (`ESC P`) as Alt+P, its key for pane-group selection. In two of the four deliveries, the text that followed, typed in that mode, closed the test pane. The tap captures and Zellij's log are kept outside the repository. The pane's session was replaced, and the trials that had failed against the missing pane ran again.

## The owner's physical-key block

The owner ran [the block](OWNER.md) twice with physical keys, after two starts that ended at the first cue. [`owner_runs.py`](../../../experiments/operation-model/reach/owner_runs.py) judges one run at a time with the frozen judge. The judge pools every row of a unit, so on both runs together it would score each ORDER unit as one pass and one failure, with no majority. [`observed.tsv`](observed.tsv) holds the second run, which is the primary confirmation. The first run is kept as a first attempt with a misread cue. The cue said "press Ctrl+Shift+V and then Enter at once", and the owner pressed the two keys together; in the second run he pressed Enter after the paste.

| Unit | Window and cue | First run | Second run |
| --- | --- | --- | --- |
| U01 | direct, ONE | applied, one edit, empty after Undo | the same |
| U02 | direct, TWO | invalid: no paste in the 120 s the cue waits; the owner was in the wrong window | `a` after Undo, two edits |
| U03 | direct, ORDER | **Enter overtook the paste** (the second of two tries) | one submission of `ab` |
| U04 | direct, ORDER | **Enter overtook the paste** | one submission of `ab` |
| U05 | direct, ORDER | **Enter overtook the paste** (two tries) | not established: the paste came before the unit's record began |
| U06 | direct, EXPIRE | expired, no edit | the same |
| U07 | Zellij, ONE | applied, one edit, empty after Undo | the same |
| U08 | Zellij, TWO | `a` after Undo, two edits | the same |
| U09 to U11 | Zellij, ORDER | empty line, then the paste expired; which key came first is not recoverable | one submission of `ab` each |
| U12 | Zellij, EXPIRE | expired, no edit | the same |
| U13 | Zellij, LEGACY | one ordinary paste, no operation | the same |
| U14 to U16 | Zellij, SWITCH | delivered to the new pane, 3 of 3 | the same |
| U17 | Zellij, REATTACHED | applied once | the same |

### ORDER: why Enter overtook the paste

In the first run no Enter pressed together with the paste chord reached the sender's Enter handler. For each of them the test configuration's Lua log, whose sequence numbers have no gaps, holds the paste action and no Enter, while the editor received a bare CR. The 16 other Enters in the two runs' records, all pressed apart from the chord, went through the handler. The configuration binds Enter only with no modifier (`mods = 'NONE'`) and turns WezTerm's default bindings off. An Enter pressed while Ctrl or Shift was still down from Ctrl+Shift+V therefore matched no binding, and WezTerm encoded it its default way, as a bare CR, and wrote it to the pane. (With Alt it would have sent ESC first.) The paste was already marked outstanding, since the paste action sets that flag before it starts the clipboard helper, so an Enter that reached the handler would have been queued. The helper took 23 to 51 ms to hand the operation to the session. The Enter got there first, the editor submitted its prompt, and the session refused the operation as expired because that prompt had ended.

| First-run try | Enter at the editor, after the paste action | Operation at the session, after the paste action | Result |
| --- | ---: | ---: | --- |
| U03, first | no Enter | 23 ms | applied |
| U03, second | 38 ms | 51 ms | the Enter submitted the first try's `ab`; the paste expired |
| U04 | 22 ms | 31 ms | empty line; the paste expired |
| U05, first | 15 ms | 37 ms | empty line; the paste expired |
| U05, second | 6 ms | 39 ms | empty line; the paste expired |
| U09, Zellij | 22 ms | 32 ms | empty line; the paste expired |
| U10, Zellij | 6 ms | 24 ms | empty line; the paste expired |
| U11, Zellij | 6 ms | 25 ms | empty line; the paste expired |

Which key WezTerm handled first can be read from the first column. The paste action's time comes from the Lua log on the Windows clock and the editor's from WSL. A CR written by the Lua handler reached the direct editor 0.3 to 1.8 ms after the handler logged it in 19 of 20 Enters, and 9.1 ms after in one; it reached the editor inside Zellij 1.0 to 25.9 ms after (14 Enters). Had WezTerm sent the Enter before running the paste action, the Enter would have reached the direct editor within about 9 ms of the paste action. In the direct tries with gaps of 38, 22 and 15 ms, WezTerm therefore ran the paste action first, and the Enter overtook an outstanding paste. For the direct try at 6 ms and the three Zellij tries the trace cannot tell. Where Enter came first, an empty line followed by an expired paste is the correct outcome.

The automated H12 and H13 trials issued paste and Enter in the same Lua tick, with the operation held back, and Enter was queued every time; GT1 held Enter until its signal. Their stand-in called the Enter handler from a command and so skipped WezTerm's binding lookup, the step where the modifiers decided whether the handler ran.

In the second run the owner pressed Enter 0.21 to 0.54 s after the paste key, and every paste had been applied 26 to 31 ms after its key. Each Enter went through the handler, found nothing outstanding and submitted `ab` once. The second run confirms the outcome with physical keys, and that a plain Enter reaches the handler. No Enter in it had to wait, so it does not test the hold. Two of its tries came before their cue, on the fresh prompt the harness had just drawn. Before U05 the paste was applied and the Enter followed 0.14 s later, but the unit's record began between the two, so it holds only the Enter. Before U11 the paste read the prompt the harness was replacing at that moment and was refused as expired; an empty line followed, and the owner then did U11 as cued.

### Classification

| Units | Class | Evidence |
| --- | --- | --- |
| U03, U04, U05, first run | Implementation misses the contract | The ordered sender must queue Enter while a paste is outstanding. WezTerm ran the paste action first (gaps of 38, 22 and 15 ms, against at most 9 ms for an Enter sent first), and the Enter reached the application without reaching the handler, because the configuration intercepts only an Enter with no modifier. Reading "Enter" in the contract as the unmodified key would not rescue it: the owner pressed Enter, and the application received Enter. |
| U09, U10, U11, first run | Measurement does not establish the outcome | The same bypass, but a CR's delay through Zellij spans the gaps, so the order of the two keys is unknown. Logging every Enter key event with its modifiers, in WezTerm's own order, would settle it: `debug_key_events = true` in the test configuration, or a binding for each modifier combination as in the fix below. |
| U05, second run | Measurement does not establish the outcome | Its record lacks the paste. The editor journal and the session trace show it applied 0.14 s before the Enter, which submitted `ab` once, but the Lua log that would show it came from a key press was deleted with the test directory at teardown. |
| U02, first run | Invalid | No paste action reached the test window in the 120 s the cue waits; the owner was in the wrong window. |

U03's final status in the first run, expired, is correct and not a false completion. It belongs to the second paste, which the session refused at admission because the Enter had submitted its prompt 12 ms earlier; that paste made no edit. The `ab` that was submitted came from the first paste, which the sender had shown as applied 9 s before. The frozen judge's stop check pairs the unit's one edit with its last status and flags a silent loss, because it assumes one paste per unit. It also flags an ordering violation for U05 of the second run, whose paste lies before the record.

## The decision rule

[Protocol section 11](../prereg-reach/protocol.md#11-decision-rule) proceeds to an adopter in Zellij only if five conditions hold.

1. A real WezTerm paste reaches the editor through stock Zellij with distinct undo boundaries and application-derived completion evidence. **Not met as stated.** It does through the owner's fork (H01-Z, H02-Z, U07, U08). Amendment 1 reran H01-Z and H02-Z on stock 0.46.0 with the same results, and its owner run's 9 physical pastes through stock Zellij all passed.
2. All primary identity, expiry, retry, fallback and ordered-Enter histories pass, including the human confirmations. **Not met.** The protocol never votes an ordering violation away, and the first run has three on the direct arm. The second run's ORDER units pass, but none of them held an Enter. After amendment 1 the fixed sender passed all 18 owner tries.
3. No wrong recipient, duplicate, silent loss or false completion. **Met.** Every overtaken paste was refused before delivery and shown as expired.
4. Ordinary typing and confirmed legacy paste work. **Met** (H05, H06, U13).
5. The remaining selection or ordering gap is localized to a specific Zellij integration point with a credible, bounded implementation. **Partly.** The selection gap, after a pane switch, is in Zellij. The ordering gap is in the sender's key binding in WezTerm.

The rule continues: "Return to the session-interface design if the sideband works but the sender cannot establish the displayed interaction, serialize Enter, or resolve the disappearance of support without an unsafe fallback." The side channel works, and the sender as built did not serialize an Enter pressed with the paste chord. **The result is a return to the session-interface design.** Amendment 1, below, fixes the sender, but the rule judges the sender that was measured, and the fix has not yet met physical keys. The miss also shows what a sender that holds keys must carry. The application submits on the CR byte, while a WezTerm key binding matches one key with one set of modifiers, so the sender has to list every key that reaches the application as CR or LF; a layer that sees the bytes would not.

**After amendment 1.** Every owner try passed, so the fixed sender serializes Enter under physical keys, and the ground for returning to design no longer holds for it. The amendment froze what "everything passes" means, and one item on that list is not met: every stock-Zellij cell with a prediction must match, and KZ20 still differs, as it did on the fork. KZ20 asks whether an application's bracketed-paste mode reaches WezTerm through Zellij. It is classified above as contract underspecified, and it does not involve the operation path. The freeze did not exempt it, so read as written the outcome stays a return to the session-interface design. Had it been exempted, the outcome would have been the rule's fixed-pane clause: a narrowly scoped Zellij binding prototype for pane switches. The owner decided not to build that prototype. The refusals after a pane switch cost availability, not safety, and they stay a documented limit of a sender that binds by reading the screen.

## Amendment 1: the Enter fix and stock Zellij

[Amendment 1](../prereg-reach/amendment-1/README.md) was frozen before any harness change or trial. Its automated part has run. Every new cell matched its prediction, and every rerun cell kept the verdict it had on the fork. The owner's two-minute run with physical keys ([`OWNER-amendment-1.md`](OWNER-amendment-1.md)) passed every try; [what that does to the outcome](#the-decision-rule) is in the decision-rule section. [`observed-amendment-1.tsv`](observed-amendment-1.tsv) has every cell, scored by the frozen judge, with the fork's result beside it.

- **The fix.** The amended test configuration, [`reach-a1.lua`](../../../experiments/operation-model/reach/reach-a1.lua), sends every key that produces CR or LF through the Enter handler, and releases each held key with its own key and modifiers. That takes 64 bindings: Enter, by position and by character, with all 16 sets of Shift, Ctrl, Alt and Super, and Ctrl+M and Ctrl+J with the 8 sets that contain Ctrl. In 3 of 3 trials, `wezterm show-keys` listed exactly these bindings and the paste binding. Each of 224 key events was also sent into a raw recorder: Enter with every modifier set, and every letter with Ctrl. In 3 of 3 trials every event produced the predicted bytes, and exactly the 32 bound events produced CR or LF.
- **Regression.** In H12-D and H13-D the stand-in called the handler of the Ctrl+Shift+Enter binding. In H12-D the Enter was queued and released as Ctrl+Shift+Enter after the edit, giving one submission of `ab` (3 of 3). In H13-D it was withheld when the interaction expired (3 of 3). GT1-D held Enter in 3 of 3. The frozen judge still marks H12 and H13 "gate unavailable", the defect described above, with the outcome "matches".
- **Stock Zellij 0.46.0.** This build comes from the v0.46.0 tag (commit `aedee21c`) and runs by absolute path. On it, all 35 survey cells, both gates, the 3 failure controls and 16 of the 18 operation cells gave the fork's result:
  - KZ20 differs as before.
  - KZ30 again has no majority, because the tail of an earlier 64 KiB frame reached two of its trials.
  - H01-Z to H14-Z, Z17-Z and Z18-Z ended as predicted.
  - GT2-Z made no round trip.
  - Apart from DE1-Z, whose duplicate is the point of the control, no trial stopped.

  The other two, Z15 and Z16, paste right after a pane switch, and their counts differ. Stock Zellij refused 41 of 60 immediate pastes (23 of 30 in Z15, 18 of 30 in Z16), against the fork's 27. The reasons were the same as on the fork: the old pane's label still on screen, or two labels at once. No paste went to the wrong pane.
- **`ESC P` on stock.** With the Zellij bug draft's method, stock Zellij runs on a pty with its default layout and a byte recorder in the pane. The pane-group plugin appeared in 5 of 5 tries with a 64-byte DCS string, and in 0 of 5 with the same text alone. The program never received `ESC P`. Through WezTerm (KZ07) the string entered Zellij intact, and the program received it without `ESC P` (3 of 3). The first five bytes of the next text sent to the pane, `: rea`, never arrived (3 of 3). In 2 of 3 trials, that tab's Zellij session had ended by the next such trial.
- **The owner run.** Every stand-in calls the handler directly, and only physical keys go through WezTerm's binding lookup, where the first run's Enters were lost. The owner made 18 tries, 9 in a direct window and 9 in a stock Zellij window: three each with the paste held for 2 s and a plain Enter, held with Ctrl+Shift still down on the Enter, and not held. All 18 were valid and all passed. Every Enter reached the handler, the handler logged Ctrl and Shift on each held-modifier Enter, and no CR or LF reached the editor except through the handler. In the held tries the Enter was queued and sent after the edit. Every try gave one submission of `ab`.

## How it was run, and what stood in for what

- **Stand-ins.** On D, Z and M, a command file polled by the test configuration's Lua calls the same functions as the Ctrl+Shift+V and Enter bindings, so no keystroke reaches the desktop. Every row says so. On L a Python sender replaces Lua and the helper, and the driver writes the terminal's bytes. On C the instrument replaces WezTerm and hosts the same console host. Pane switches use `zellij action move-focus` in place of the key. Calling the handlers skips WezTerm's key-binding lookup, which the owner's block showed decides whether an Enter reaches the sender at all.
- **Zellij.** The `zellij` the harness found was the owner's fork at commit 78f82c29: it reports 0.46.0 but is 279 commits past that tag, and it rewrites the stdin and paste code. Every Z cell and the owner's Zellij window ran on it. Results that pass through Zellij's input path could depend on those changes: the ORDER cells, frames sent into the application, pasted control bytes and bracketed-paste framing, `ESC P` read as Alt+P, and the slow drain of the 64 KiB leftover. The side channel does not pass through Zellij; only the label the sender reads off the screen does. Amendment 1's rerun on official 0.46.0 gave the same results for all of these except the ORDER cells, which wait for its owner run.
- **The owner's block** writes its rows outside the repository. The editor journals and the session trace are appended across runs and kept, but each test window's Lua log is deleted with the test directory at teardown, so a key press outside a unit's record survives only through its effects.
- **Order.** Blocks ran in the order of [`trials.tsv`](../prereg-reach/trials.tsv), as the protocol says: survey, gates, operations, controls, then the conditional M arm once the judge had qualified it.
- **M route.** `wezterm cli proxy` lost its connection, so the GUI reached the WSL mux server, a Linux build of the same release unpacked from its package, through a TLS domain on 127.0.0.1 with throwaway certificates. While the proxy was still in use it started an unwanted default mux server, which was stopped by its PID.
- **OSC frames** sent into the application carry no numeric command (`ESC ] : reach-... ESC \`), because the payload rule forbids the `;` that a numbered OSC needs in anything a shell could read.
- **Expired results.** When an Enter overtook a submission before admission (H11, and the owner's first run), the session refused the operation as expired and the sender shows "expired". This was decided before the freeze.
- **Changed after the freeze** (the freeze commit, the first to add [`SHA256SUMS`](SHA256SUMS), holds the frozen hashes; the judge and the payload rules did not change):
  - The L arm's pty is now drained by a thread. Without it, nine 64 KiB upstream trials blocked in both attempts.
  - The Z arm now starts a fresh Zellij session when a trial has ended the previous one, which the DCS frame above did. Twenty trials had failed in both attempts against the missing pane.
  - The 29 trials ran a third time and are reported from that attempt. T0383 failed again, so KZ05 has two valid trials.
  - `driver.py --isolate` and [`winrec.c`](../../../experiments/operation-model/reach/winrec.c) were added after the survey, for the placement probe.
  - [`owner_runs.py`](../../../experiments/operation-model/reach/owner_runs.py) was added after the owner's block, to judge one run at a time.

  [`SHA256SUMS`](SHA256SUMS) now lists the current files.
- **Before the judge was frozen** the harness was checked with at most two trials per cell in a separate directory. The predictions had been frozen before the harness existed, but some outcomes had been seen when the judge was frozen.
- **The clipboard** held only synthetic values while the test ran and was cleared at the end. It was not saved or restored. WezTerm's start-up housekeeping removed one old WezTerm log file of the owner's from its shared runtime directory.

The harness, 3,606 lines, is in [`reach/`](../../../experiments/operation-model/reach/):

| Component | Estimate | Lines |
| --- | ---: | ---: |
| Test WezTerm Lua configuration (`reach.lua`) | 100 to 180 | 256 |
| Windows clipboard helper (`clip.c`) | 100 to 180 | 196 |
| WSL session service (`service.py`) | 180 to 300 | 333 |
| Editor adapter and pane host (`editor.py`, `host.py`) | 100 to 180 | 267 |
| Raw recorder, Zellij tap and survey procedure (`recorder.py`, `tap.py`, `driver.py`) | 100 to 180 | 481 |
| Pseudoconsole instrument and Windows recorder (`conpty.c`, `winrec.c`) | 200 to 350 | 121 |
| Campaign procedures, process control, judge, payload rules and their test (`ops.py`, `rig.py`, `judge.py`, `payload.py`, `scripts/test-reach-payloads.py`) | 200 to 350 | 1,628 |
| Owner session and judging it run by run (`owner.py`, `owner_runs.py`, not estimated) | | 324 |

The first four rows are the route a deployment would need, about 1,050 lines including their logging and test hooks. The rest is instrumentation, and it is well over its estimate. Most of the excess is process control on two operating systems, fault and barrier schedules, and the mux and Zellij set-ups. Nothing was installed: the Windows programs were built with the mingw-w64 cross compiler already in WSL, and the Linux mux server was unpacked from the release package into the build directory.
