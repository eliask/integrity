# What GUI terminals deliver on paste

Bracketed paste can still deliver the usual interrupt, quit and suspend bytes. Check the delivered bytes for the gesture and dialog choice you use. Xfce Terminal’s clipboard and middle-click paste replaced all three with visible symbols, while text drops kept them and sent no framing in either mode. [Matrix captures](gui-terminals/results/matrix-2026-12-11/captures.jsonl) · [Terminal settings](../mitigations/terminals.md)

## Bytes delivered by action

Clipboard uses the paste shortcut, primary uses middle-click on the primary selection, and drop drags plain text into the terminal. The Debian 13 guest ran X11 on Xvfb with Openbox and native Wayland on Sway. A recorder read the terminal’s pseudoterminal in raw mode, which keeps the kernel from interpreting the paste as signals. The 638-byte fixture uses printable labels for embedded paste markers. [Fixture](gui-terminals/results/matrix-2026-12-11/fixture.bin) · [Raw recorder](gui-terminals/guest/record.py)

Each cell has three attempts unless a count is shown. P1–P13 identify exact payloads. **+ frame** adds the opening and closing bracketed-paste markers. **Frame only** has the markers and no payload. **0 B** is an empty stream. **†** means a dialog choice delivered the indicated payload. The guest ran foot only on Wayland and xterm, stterm and rxvt-unicode only on X11. [Captured streams and byte offsets](gui-terminals/results/matrix-2026-12-11/captures.jsonl)

| Terminal and version | Display | Clipboard off | Clipboard on | Primary off | Primary on | Drop off | Drop on |
| --- | --- | --- | --- | --- | --- | --- | --- |
| xterm `398-1` | X11 | P1 | P1 + frame | P1 | P1 + frame | 0 B ×1 | 0 B ×1 |
| gnome-terminal `3.56.2-2` | X11 | P2 | P2 + frame | P2 | P2 + frame | P2 | P2 + frame |
| gnome-terminal `3.56.2-2` | Wayland | P2 | P2 + frame | P2 | P2 + frame | P2 | P2 + frame |
| xfce4-terminal `1.1.4-1` | X11 | P2 † | P2 + frame † | P2 † | P2 + frame † | P3 | P3 |
| xfce4-terminal `1.1.4-1` | Wayland | P2 | P2 + frame | P2 † | P2 + frame † | P3 | P3 |
| konsole `4:25.04.2-1` | X11 | P4 † | P5 + frame † | P4 † | P5 + frame † | P4 † | P5 + frame † |
| konsole `4:25.04.2-1` | Wayland | P4 † | P5 + frame † | P4 † | P5 + frame † | P4 † | P5 + frame † |
| alacritty `0.15.1-3` | X11 | P4 | P6 + frame | P4 | P6 + frame | 0 B ×1 | 0 B ×1 |
| alacritty `0.15.1-3` | Wayland | P4 | P7 + frame | P4 | P7 + frame | 0 B | 0 B |
| kitty `0.41.1-2+deb13u2` | X11 | P4 † | P8 + frame † | P4 † | P8 + frame † | P4 | P8 + frame |
| kitty `0.41.1-2+deb13u2` | Wayland | P4 † ×2, 0 B ×1 | P8 + frame † ×2, 0 B ×1 | P4 † | P8 + frame † | P4 | P8 + frame |
| foot `1.21.0-2` | Wayland | P9 | P10 + frame | P9 | P10 + frame | P9 | P10 + frame |
| stterm `0.9.2-1` | X11 | P11 | P11 + frame | P11 | P11 + frame | 0 B ×1 | 0 B ×1 |
| rxvt-unicode `9.31-3+b2` | X11 | P12 † | P12 + frame † | P12 † | P12 + frame † | 0 B ×1 | 0 B ×1 |
| sakura `3.8.9-1` | X11 | P2 | P2 + frame | P2 | P2 + frame | 0 B ×1 | 0 B ×1 |
| sakura `3.8.9-1` | Wayland | P2 | P2 + frame | P2 | P2 + frame | 0 B | 0 B |
| lxterminal `0.4.1-1` | X11 | P2 | P2 + frame | P2 | P2 + frame | 0 B ×1 | 0 B ×1 |
| lxterminal `0.4.1-1` | Wayland | P2 | P2 + frame | P2 | P2 + frame | 0 B | 0 B |
| wezterm `20240203-110809-5046fc22` | X11 | P4 | P8 + frame | P4 ×2, 0 B ×1 | P8 + frame | 0 B ×1 | 0 B ×1 |
| wezterm `20240203-110809-5046fc22` | Wayland | P4 | P13 + frame | P4 | P13 + frame | 0 B | Frame only |

- **P1** replaces Ctrl+C, Ctrl+backslash and Ctrl+Z with spaces. **P2** uses the visible symbols `␃`, `␜` and `␚`. **P9** and **P10** remove all three.
- **P6** and **P7** remove Ctrl+C and Escape and keep Ctrl+backslash and Ctrl+Z. **P5** removes Escape and keeps all three signal bytes.
- **P3**, **P4**, **P8**, **P11**, **P12** and **P13** keep all three and Escape. P8 is byte-for-byte identical to the fixture. The others change line endings, truncate at NUL, or both. [All tagged byte changes and payload lengths](gui-terminals/results/matrix-2026-12-11/summary.md#changes-to-tagged-bytes)

Kitty used **Paste anyway**, Konsole used **Paste everything**, rxvt-unicode used `p` (paste unchanged), and Xfce Terminal used **Paste** where prompted. The settings captures include the filtered payloads from kitty’s replacement setting, Konsole’s saved **Paste without control characters** choice and rxvt-unicode’s sanitized choice. [Settings captures](gui-terminals/results/settings-2026-12-11/summary.md#raw-mode-captures)

The fourteen one-attempt cells are X11 drags that reported no drop target. The remaining zero-byte captures record only what reached the recorder. The matrix has 332 attempts across 120 cells, with 291 delivering payload, 38 delivering zero bytes and 3 delivering only framing. [Capture diagnostics](gui-terminals/results/matrix-2026-12-11/summary.md#coverage-and-variation)

## Rebuild the rig and rerun a cell

Use an amd64 Linux host with QEMU, `qemu-img`, `cloud-localds`, OpenSSH, `curl`, system Python 3 and `uv`. The launcher uses KVM when available and QEMU software emulation otherwise. Run from the repository root. The following commands create a scratch copy and generate a dedicated key for the VM, whose SSH port is 22213 on loopback. [VM launcher](gui-terminals/vm.sh) · [Debian cloud build](https://cdimage.debian.org/images/cloud/trixie/20261209-2687/)

```sh
sha256sum --strict -c paste/evidence/gui-terminals/SHA256SUMS
mkdir -p target
rig=$(mktemp -d "$PWD/target/gui-paste.XXXXXXXX")
cp -R paste/evidence/gui-terminals/. "$rig/"
cd "$rig"

release=https://cdimage.debian.org/images/cloud/trixie/20261209-2687
image=debian-13-genericcloud-amd64-20261209-2687.qcow2
curl -fLo "vm/$image" "$release/$image"
curl -fsSL "$release/SHA512SUMS" |
    (cd vm && awk -v image="$image" '$2 == image' | sha512sum --strict -c -)
chmod a-w "vm/$image"
qemu-img create -f qcow2 -F qcow2 -b "$PWD/vm/$image" vm/overlay.qcow2 16G
ssh-keygen -q -t ed25519 -N '' -C gui-paste-rig -f vm/id_ed25519
{
    cat vm/user-data
    printf '  - %s\n' "$(cat vm/id_ed25519.pub)"
} > vm/user-data.local
cloud-localds vm/seed.img vm/user-data.local vm/meta-data
./vm.sh start
./vm.sh wait
./vm.sh ssh sudo cloud-init status --wait
```

Install the guest packages and uv. Compare the installed terminal version with the table before comparing captures, since Debian package mirrors advance. [uv 0.13.7 release](https://github.com/astral-sh/uv/releases/tag/0.13.7)

```sh
./vm.sh ssh 'sudo apt-get update &&
    sudo apt-get install -y --no-install-recommends \
    xvfb xauth xdotool xclip x11-utils openbox sway wtype wl-clipboard dbus-x11 \
    fonts-dejavu-core python3 python3-gi gir1.2-gtk-3.0 \
    python3-pywayland python3-cffi-backend libwayland-dev qt6-wayland \
    libegl-mesa0 mesa-libgallium jq pkgconf \
    xterm gnome-terminal xfce4-terminal konsole alacritty kitty foot \
    stterm rxvt-unicode sakura lxterminal'
uv_asset=uv-x86_64-unknown-linux-musl.tar.gz
uv_release=https://github.com/astral-sh/uv/releases/download/0.13.7
curl -fLO "$uv_release/$uv_asset"
curl -fLO "$uv_release/$uv_asset.sha256"
sha256sum --strict -c "$uv_asset.sha256"
tar -xOf "$uv_asset" uv-x86_64-unknown-linux-musl/uv |
    ./vm.sh ssh 'install -d "$HOME/.local/bin" &&
        install -m 755 /dev/stdin "$HOME/.local/bin/uv"'
```

For WezTerm cells, install the Debian 12 amd64 release package in the guest with `apt`. [WezTerm 20240203-110809-5046fc22 release](https://github.com/wezterm/wezterm/releases/tag/20240203-110809-5046fc22)

Rerun the GNOME Terminal X11 clipboard cell with bracketed paste on. The expected stream is P2 with framing, 698 bytes in total. The driver prints the hex and saves `received.bin` and `bytes.tsv` under the results directory it names. Use `./run-case.sh --help` for the other gestures and modes. The single-case driver sends the gesture without clicking through confirmation dialogs. [Single-case driver](gui-terminals/run-case.sh)

```sh
./run-case.sh x11 gnome-terminal clipboard results/matrix-2026-12-11/fixture.bin on
```

After inspecting the capture, stop the VM and remove the scratch copy.

```sh
./vm.sh stop
cd ../..
rm -r -- "$rig"
```
