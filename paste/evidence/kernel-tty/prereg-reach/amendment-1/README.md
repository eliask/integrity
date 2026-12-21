# Amendment 1: the Enter fix, stock Zellij, and a paste that makes Enter wait

**The reach test's sender let an Enter overtake a paste when Ctrl or Shift was still held from Ctrl+Shift+V, because its key table caught only an Enter with no modifier. Every Zellij result also ran on the owner's Zellij fork, not on Zellij 0.46.0. This amendment fixes the sender by sending every key that produces CR or LF through the same Enter handler. It reruns the Zellij cells on official 0.46.0 built from the release tag, and adds a two-minute owner run in which an Enter really has to wait for a paste.** It was frozen and committed before any harness change or trial. The frozen protocol ([`../protocol.md`](../protocol.md)) applies unchanged except where this file says otherwise.

## The fix

**Rule.** The gate is defined by the bytes a key sends. Every key event that reaches the application with a CR or LF byte goes to the same handler. While a paste from that pane is outstanding, the handler queues the key. Once the edit is confirmed, it sends each queued key with WezTerm's `SendKey`, using the key and modifiers that were bound. When nothing is outstanding it sends the key at once, in the same way. In the first run the handler held only an unmodified Enter. Every other key that sends CR or LF skipped it.

**Which keys send CR or LF.** WezTerm encodes keys without CSI u and without modifyOtherKeys, as the test configuration leaves it. In that encoding (termwiz `KeyCode::encode`), Enter sends CR whatever modifiers are held, and Alt puts ESC before it. A letter held with Ctrl sends its control byte, so Ctrl+M sends CR and Ctrl+J sends LF. Super adds nothing. Ctrl with any other character maps to some other control byte or to none. WezTerm looks a key press up first by its position on the keyboard (`phys:`), then by the character the layout gives it (`mapped:`).

**What is bound: 64 bindings** ([`bindings.tsv`](bindings.tsv)), all with the action "gate this key":

| Binding | Modifier sets | Released as |
| --- | --- | --- |
| `phys:Return`, the main Enter key | all 16 sets of Shift, Ctrl, Alt and Super, none included | Enter with the same modifiers |
| `phys:KeypadEnter`, the keypad Enter key | all 16 | Enter with the same modifiers |
| `mapped:Enter`, any key the layout maps to Enter | all 16 | Enter with the same modifiers |
| `mapped:m` | the 8 sets that contain Ctrl | m with the same modifiers (CR, ESC CR with Alt) |
| `mapped:j` | the 8 sets that contain Ctrl | j with the same modifiers (LF, ESC LF with Alt) |

Enter is bound by position so that it reaches the gate whatever character Windows reports for it with Ctrl held. Ctrl+M and Ctrl+J are bound by character, because on a layout other than QWERTY the M and J positions carry other letters. The three Ctrl+V paste bindings stay as they were. Nothing else is bound, and WezTerm's default bindings stay off.

**How the bindings are checked.** Cell KB-D reads the test configuration's key table with `wezterm show-keys` and passes only if it lists exactly these 64 bindings, each with its own gate event, plus the paste binding. Cell KE-D sends each of 224 key events through the test WezTerm's `SendKey` into a raw recorder, one event per Lua command. The events are Enter with all 16 modifier sets and every letter with the 8 sets that contain Ctrl ([`probe.tsv`](probe.tsv)). KE-D passes only if the events that produce CR or LF are exactly the 32 that the bindings cover. Every byte string the probe expects is control bytes only, so it passes the payload rule before it is sent. Keys outside the probe cannot produce CR or LF in this encoding. If KB-D or KE-D differs, the binding list is wrong. The run then stops, the configuration is corrected as a recorded change, and the key check runs again before any other block.

**What only physical keys can show.** Every stand-in the harness has calls the handler, or `SendKey`, directly, so none of them passes through WezTerm's binding lookup. Physical keys may also take a different path: when the console host asks for win32 input mode, WezTerm sends a physical key as a Windows key record and lets the console host translate it. `SendKey` uses the encoding above instead. So a released key's bytes follow that encoding. In the first run, the Enters that skipped the handler arrived as CR, the same byte. The owner run below is the test of the fix.

## Stock Zellij

Official Zellij 0.46.0 is built from its release tag: annotated tag object `78b1b77808f0638124ac42ffec159c731fd667c6` by the maintainer, commit `aedee21cb0d58d716496e7f6c66ba0b6f08045d8`. The build uses that commit's `Cargo.lock` and default features, with the release profile and rustc 1.95.0, as the tag's `rust-toolchain.toml` names. It ran offline from the local crate cache:

```sh
git -C ~/c/zellij archive v0.46.0 | tar -x -C target/zellij-0.46.0/src
cd target/zellij-0.46.0/src && RUSTUP_TOOLCHAIN=1.95.0 CARGO_TARGET_DIR=../build cargo build --release --locked --offline --bin zellij
```

The binary is `target/zellij-0.46.0/bin/zellij`. It reports `zellij 0.46.0` and has SHA-256 `cda8a75c6bedfaacc4861c1fe0aa616ab8285ddd1cdec5e567854591ed89edf6`. The harness runs it by that absolute path only and never looks up `zellij` on PATH. `~/.cargo/bin/zellij`, the fork, is not run or changed. This is a build of the release source, not the GitHub release binary; that binary is built for musl in CI and would have to be downloaded.

## Cells and predictions

[`cells.tsv`](cells.tsv) has every cell and its prediction, and [`trials.tsv`](trials.tsv) has every trial in run order. A rerun of a frozen cell keeps that cell's prediction and its frozen trial order, and names the trial it repeats. The fork's results for the same cells ([`../../reach/observed.tsv`](../../reach/observed.tsv)) are the comparison, not predictions.

| Block | Cells | Trials | Prediction |
| --- | --- | ---: | --- |
| keys-D | KB-D, KE-D, the key check above | 6 | new, above |
| survey-Z | KZ01 to KZ35 on stock Zellij | 105 | frozen: 11 predicted, 24 X |
| gate-D | GT1-D with the amended configuration, which H12-D and H13-D require | 3 | frozen: X |
| gate-Z | GT1-Z, GT2-Z | 6 | frozen: X |
| regression-D | H12-D, H13-D, the stand-in calling the Ctrl+Shift+Enter binding's handler | 6 | frozen |
| operations-Z | H01-Z to H14-Z, Z15-Z to Z18-Z on stock Zellij | 108 | frozen |
| controls-Z | SF1-Z, SF2-Z, DE1-Z | 9 | frozen, from SF1, SF2 and DE1 |
| dcs-Z | DCS-P, DCS-0: the `ESC P` reproduction | 10 | new |
| human-a1 | MH, MM and MP in the direct and the Zellij window: the owner run | 18 | new |
| Total | 73 cells | 271 | 63 frozen, 10 new |

- **Regression.** In H12-D and H13-D the stand-in calls the handler of the Ctrl+Shift+Enter binding, the key the first run's Enters arrived as, so the queue and the release with modifiers are exercised. The Zellij histories call the plain Enter handler, as the frozen run did.
- **Controls on Zellij.** The frozen controls ran on the Linux pty. Here the inert frame, and in DE1 the wrong legacy copy, travel by Lua `send_text` through the pseudoconsole and stock Zellij to the reader.
- **`ESC P`.** This follows the method of the draft Zellij bug report. Stock Zellij runs on a pty with its default layout and pane frames, and a raw recorder takes the place of a shell in its pane. After 3 s for start-up, the harness writes the 64-byte DCS string of cell KZ07, or the same text without `ESC P` and `ESC \`, and reads Zellij's output for 2 s. "The pane-group plugin appears" means the name `multiple-select` is in that output. The prediction comes from the fork, where the plugin appeared in 5 of 5 tries, and from the stock source, where the path is the same.

## The owner run

One command opens a direct WSL test window and a stock Zellij test window with one pane, and cues each try in the test editor. Each try starts at a fresh prompt with `ab` on the clipboard. The order is MH, MM, then MP, three tries each, first in the direct window and then in the Zellij window. A try waits up to 120 s for the owner.

| Cell | Cue | Hold | Prediction |
| --- | --- | --- | --- |
| MH | press Ctrl+Shift+V, then Enter | the session holds the operation before delivery until it has waited 2 s and the Enter has reached the handler, at most 5 s | the Enter reaches the handler, waits and is sent after the edit; exactly one submission of `ab` |
| MM | press Ctrl+Shift+V and, still holding Ctrl+Shift, press Enter | as MH | the Enter reaches the handler with Ctrl or Shift logged, waits and is sent after the edit with the same modifiers; exactly one submission of `ab` |
| MP | press Ctrl+Shift+V, release, then Enter | none | the Enter reaches the handler; exactly one submission of `ab` |

MM holds the paste as MH does. Without a hold, an Enter pressed after the edit is sent at once and never waits, so the try would not exercise the first run's failure: a modified Enter arriving while a paste is outstanding. The sender reports `unknown` after 8 s, so the hold ends after at most 5 s.

**What is logged in every try:** the test configuration's Lua log has each paste action and each key the handler receives, with its key, modifiers and whether it came from a key binding. With `debug_key_events`, WezTerm logs every key event, bound or not; the GUI logs are kept with the run. The editor's raw tty bytes are logged as well.

**How a try is judged.** A try is valid if the paste and every Enter came from key bindings, as in the frozen owner block. In MM it is also valid only if the handler logged Ctrl or Shift on the Enter. Otherwise the try did not test the cell. Invalid tries are reported, not replaced. A valid try passes if all of these hold:

- the frozen judge's H12 criterion: one submission of `ab`, the operation applied, one edit;
- no stop condition;
- every CR or LF byte the editor received during the try was sent by the handler, so nothing went around it;
- in MH and MM, the Enter was queued and was sent only after the edit.

As in the protocol, a key that went around the handler, or an Enter that overtook the paste, fails the cell from a single occurrence. Otherwise a cell passes on the majority of its valid tries.

## Scoring

`amend1.py judge` feeds the frozen judge the frozen campaign's rows, with the rows of every rerun cell replaced by the amendment's. It writes `observed-amendment-1.tsv` next to the reach results, holding only the amendment's cells and the fork's result for each. The frozen judge's two known defects stay. H12 and H13 read as "gate unavailable" because the judge stores GT1's count with its result. The Zellij operation cells read as "invalid by the frozen requirement" because KZ34, the user-variable observation, is absent through Zellij. In both cases the outcome the judge would otherwise give is reported, as in the reach README. KB-D, KE-D, DCS-P and DCS-0 are scored by the criteria above, by majority of their trials. An invalid setup is replaced once, as in the protocol, and the stop conditions are the protocol's.

## What the results can change

The frozen outcome under [protocol section 11](../protocol.md#11-decision-rule) is a return to the session-interface design. The rule gives two grounds for it here: the sender did not serialize an Enter pressed with the paste chord, and conditions 1 and 2 were not met. These readings are fixed now:

- **If everything passes,** the fixed sender serializes Enter under physical keys, and the ground for returning to design no longer holds. Everything passing means:
  - the key check and the regression match;
  - every stock-Zellij cell with a prediction matches, and no Zellij cell shows a stop condition;
  - all six owner-run cells pass.

  Condition 1 would then be met on stock Zellij, by H01-Z, H02-Z and a physical paste through stock Zellij in the owner run. Condition 2 would be met for the fixed sender. Its physical-key confirmations of ordered Enter would come from the owner run. The other owner units would stand as run on the fork, since their histories do not involve the Enter handler and their automated stock reruns cover them. Conditions 3 and 4 stand as before. Condition 5 stays partly met. The ordering gap would close in the WezTerm configuration with no Zellij change. The selection gap after a pane switch stays in Zellij, and no bounded change for it has been designed. The rule's outcome would then be its fixed-pane clause: a narrowly scoped Zellij binding prototype, not an adopter or a deployment claim.
- **If any owner-run key goes around the handler,** or an Enter lands before its paste, or a stock-Zellij cell shows a stop condition, the frozen outcome stands.
- **If stock Zellij differs from the fork** anywhere else without a stop condition, the difference is reported and classified by the protocol's four classes. It does not change the outcome by itself.

## Order and reproduction

Blocks run in the order of `trials.tsv`. The owner run comes last and is not shuffled. New blocks are shuffled by `random.Random(202612211)`, one generator per block, over the block's (cell, repetition) pairs in sorted order. The harness for the amendment is written after this freeze, and its file hashes are added to [`SHA256SUMS`](SHA256SUMS) before the first trial. To reproduce the tables and check the hashes from the repository root:

```sh
uv run --offline --no-project python -I paste/evidence/kernel-tty/prereg-reach/amendment-1/derive.py
sha256sum --strict -c paste/evidence/kernel-tty/prereg-reach/amendment-1/SHA256SUMS
```
