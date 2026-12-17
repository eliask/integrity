# zsh 5.9: a terminal's own paste shortcut can run a line after a pasted ^C

When a terminal pastes with its own shortcut (Ctrl+Shift+V) into a zsh 5.9 prompt, a later pasted line ran after a pasted `^C` in 20/20 WezTerm trials, 20/20 kitty trials and 16/20 st trials with a 33-byte paste. With `stty noflsh` every terminal gave 0/20, and GNOME Terminal gave 0/20 without it because it replaces `^C` with U+2403. In a 16 KB paste it happened only when the `^C` was within the first few KB of one write. [zsh report](../reports/zsh.md) · [NOFLSH patch results](2026-12-16-zle-noflsh.md)

zsh's line editor (ZLE) reads the opening paste marker `ESC [ 200~` and then the text. Here the kernel terminal device handled the `^C` first: it raised SIGINT and discarded the input queued but not yet read, which included the unread opening marker. zsh then read the rest of the paste as typed lines. `noflsh` is a terminal setting that stops the discard.

## Results

Each cell is 20 valid trials of a fresh terminal window and a fresh `zsh -d -i` with an empty startup directory. The clipboard held `echo one`, `^C`, a line break, then `echo ran >/tmp/rtz/ran` and a line break. A trial counts as "ran" if that file existed after the paste. A trial was valid if zsh read any bytes after the paste; two attempts were discarded because the terminal started no shell. "Stock" is zsh as shipped, 5.9-8+b25 from Debian 13. "`noflsh`" ran `stty noflsh` in `.zshrc`, and `stty -a` at the prompt confirmed it. [Per-cell counts](real-terminal-zsh/results)

The short paste is 33 bytes. The 16 KB pastes are 15,905 bytes: 248 filler lines of 64 bytes with the `echo one` and `^C` pair inserted, so the `^C` is at byte 520, 3,080, 5,128, 7,944 or 15,880. The terminals add the opening and closing markers around it.

Stock zsh, later line ran:

| Terminal | 33 bytes | 16 KB, `^C` at 520 | at 3,080 | at 5,128 | at 7,944 | at 15,880 |
| --- | --- | --- | --- | --- | --- | --- |
| WezTerm 20240203 | 20/20 | 20/20 | 18/20 | 0/20 | 0/20 | 0/20 |
| kitty 0.41.1 | 20/20 | 20/20 | - | - | 0/20 | 0/20 |
| st 0.9.2 | 16/20 | 18/20 | - | - | 0/20 | 0/20 |
| GNOME Terminal 3.56.2 | 0/20 | 0/20 | - | - | 0/20 | 0/20 |

With `stty noflsh`, later line ran:

| Terminal | 33 bytes | 16 KB, `^C` at 520 | at 7,944 | at 15,880 |
| --- | --- | --- | --- | --- |
| WezTerm | 0/20 | 0/20 | 0/20 | 0/20 |
| kitty | 0/20 | 0/20 | 0/20 | 0/20 |
| st | 0/20 | 0/20 | 0/20 | 0/20 |
| GNOME Terminal | 0/20 | 0/20 | 0/20 | 0/20 |

A dash means not run. With 0/20, the rate is below about 14% (one-sided 95%) if the trials are independent. [`analyze.py table`](real-terminal-zsh/scripts/analyze.py) rebuilds these counts from the `trials.tsv` files.

## What each terminal wrote

strace on the terminal's writes to the pseudoterminal (PTY) master gave the write pattern, with two trials per cell. One representative trace per terminal is in [`results`](real-terminal-zsh/results).

| Terminal | 33-byte paste, as bytes written | 16 KB paste |
| --- | --- | --- |
| WezTerm | One 45-byte write: opening marker, the 33 bytes, closing marker | One 15,917-byte write |
| kitty | One 45-byte write | 11,776 bytes, then 4,141 bytes |
| st | Three writes: 6 bytes (opening marker), 33 bytes, 6 bytes (closing marker) | 6 bytes, 256-byte writes, then 33 and 6 bytes |
| GNOME Terminal | One 47-byte write with U+2403 (3 bytes) where `^C` was | 11,776 bytes, then 4,143 bytes, with no U+0003 |

The terminals also turned the line breaks into CR (carriage return), as terminals do for typed Enter.

## Mechanism

bpftrace on the kernel (`sys_exit_write` on the PTY master, `sys_exit_read` in zsh and the `signal_generate` tracepoint) recorded, per trial, how many bytes zsh had read when SIGINT was generated. Five trials per cell were traced, and traced runs are not in the counts above.

- **One write, `^C` early.** For WezTerm and kitty with the 33-byte paste, and WezTerm with the `^C` at byte 520, SIGINT came 56 to 4,152 microseconds after the write began and zsh had read 0 bytes in every traced trial. zsh read the whole paste afterwards, without its opening marker. The terminal device handles one write in a single pass, up to its 4 KB input buffer, and the `^C` was inside that pass.
- **One write, `^C` later.** With the `^C` at byte 7,944, the device filled its 4 KB buffer and waited for zsh to read. zsh read about 3.9 to 4.1 KB, which included the opening marker, before SIGINT, 60 to 146 ms after the write began. The flush then discarded only bytes after the `^C`, and nothing ran. That matches 18/20 at byte 3,080 and 0/20 at byte 5,128 for WezTerm.
- **st.** st writes the opening marker as its own 6-byte write, then the text a few tens of microseconds later. That makes it a race. In the traced short-paste trials the later line ran in 4/5, and in the one trial where it did not, zsh had read the 6-byte opening marker before SIGINT. With the 16 KB paste it ran in 3/5, and zsh had read the marker in the other two. The counted runs gave 16/20 and 18/20.
- **GNOME Terminal.** No U+0003 reached the PTY, so no SIGINT was generated in the traced trials, and the later line did not run.
- **`stty noflsh`.** The interrupt no longer discards queued input, so zsh reads the opening marker first, collects the paste and drops the line.

[Trace analysis](real-terminal-zsh/scripts/analyze.py) prints these lines from the committed traces, for example `analyze.py stterm-short-stock-bpf`.

## Limits

- **System.** Debian 13 with Linux 6.12.122 as a QEMU guest under KVM, on an X11 display (Xvfb with Openbox). Wayland was not run.
- **Shell.** `zsh -d -i` with an empty startup directory, no plugins and no prompt theme. A configured `.zshrc` was not run.
- **Builds.** Debian 13 packages for kitty, st and GNOME Terminal, and the WezTerm 20240203 release package. Newer builds may write differently.
- **kitty.** Tested with its paste confirmation off (`paste_actions=quote-urls-at-prompt`), as if **Paste anyway** had been chosen. With the confirmation on, a person must answer it.
- **Load.** The host was heavily loaded during part of the runs. That can change st's rate, because the gap between its writes decides the race.
- **Tracing.** strace slows the terminal enough to change st's result: 1/2 and 0/2 ran in the strace trials against 16/20 and 18/20 untraced. The counts therefore come from untraced trials only. Traced trials are used for write sizes and read order.
- **Paste path.** The paste was sent as the key Ctrl+Shift+V to the focused terminal window with xdotool, so the terminal read the clipboard itself, as it does for a person. The clipboard held UTF8_STRING text from xclip.
- **Not tested.** Other zsh versions, other kernels, Wayland, other terminals, pastes from a browser or editor with different clipboard formats, and WezTerm or kitty with confirmation prompts.

## Rerun

The rig is the one from [What GUI terminals deliver on paste](2026-12-11-gui-terminals.md#rebuild-the-rig-and-rerun-a-cell), with its own overlay image on the same Debian 13 base image. Follow that page's steps up to and including `cloud-init status --wait` to create the scratch rig directory `$rig`, the overlay, the key and the VM. Then install the packages this experiment needs:

```sh
cd "$rig"
./vm.sh ssh 'sudo apt-get update &&
    sudo apt-get install -y --no-install-recommends \
    xvfb xauth xdotool xclip x11-utils openbox dbus-x11 fonts-dejavu-core \
    python3 python3-gi gir1.2-gtk-3.0 \
    zsh kitty stterm gnome-terminal strace bpftrace'
```

Install the WezTerm 20240203-110809-5046fc22 Debian 12 amd64 package with `apt` as on that page. uv in the guest is used only for the screenshot of the first trial, which is skipped if it is missing. The traced cells run bpftrace with `sudo`, which the guest's `debian` user can do without a password.

Then copy the scripts to a scratch directory, without the committed results, generate the payloads and run a cell:

```sh
cd <repository root>
work=$(mktemp -d "$PWD/target/rtz.XXXXXXXX")
cp -R paste/evidence/real-terminal-zsh/. "$work/"
rm -r -- "$work/results"
bash "$work/scripts/make-payloads.sh"
export RIG=$rig
"$work/scripts/run-cell.sh" wezterm short stock 20      # expect 20/20 ran
"$work/scripts/run-cell.sh" wezterm short noflsh 20     # expect 0/20
"$work/scripts/run-cell.sh" stterm short stock 20       # expect about 16/20
uv run --no-project python -I "$work/scripts/analyze.py" table
```

`run-cell.sh TERMINAL PAYLOAD RC N [TRACE]` takes the terminal (`wezterm`, `kitty`, `stterm`, `gnome-terminal`), a payload name from `payloads/` (`short`, `large-start`, `large-3k`, `large-5k`, `large-middle`, `large-end`), `stock` or `noflsh`, the number of valid trials, and optionally `strace` or `bpf`. [`run-matrix.sh N`](real-terminal-zsh/scripts/run-matrix.sh) runs the counted matrix for WezTerm, st and GNOME Terminal, and [`run-traces.sh`](real-terminal-zsh/scripts/run-traces.sh) runs the traced cells. kitty and the WezTerm 3 KB and 5 KB cells were run one cell at a time. A cell takes several minutes in a KVM guest and much longer under software emulation, which the launcher falls back to when `/dev/kvm` is unavailable. Emulation changes timing, so st's rate may differ.

The scripts: [`trials.sh`](real-terminal-zsh/scripts/guest/trials.sh) drives one cell inside the guest, [`trace.bt`](real-terminal-zsh/scripts/guest/trace.bt) is the bpftrace program, and [`make-payloads.sh`](real-terminal-zsh/scripts/make-payloads.sh) writes the clipboard payloads. Check the committed files with `sha256sum --strict -c paste/evidence/real-terminal-zsh/SHA256SUMS` from the repository root. The committed results hold `trials.tsv` for each cell, and the traces named above. The screenshots and the full traces stay outside the repository.
