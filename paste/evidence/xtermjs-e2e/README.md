# xterm.js 6.0.0 paste framing and Bash results

xterm.js 6.0.0 kept a pasted Ctrl+C between the paste markers and converted line feeds to carriage returns. With its output relayed to unguarded Bash 5.3.9, a later line ran without Enter in 5/5 valid attempts with Ctrl+C and 0/5 without it. Run the browser checks below to verify the bytes and the Bash outcome. [Bash results](#bash-behind-xtermjs) · [Upstream change](../../reports/xtermjs.md)

## Run the browser checks

Run from the repository root on Linux with Node.js, uv with a local Python 3.11 or newer, and Bash at `/bin/bash`. Set `XTERMJS_PACKAGES` to the directory containing `node_modules` with `@xterm/xterm` 6.0.0 and `playwright-core` 1.65.2. Set `CHROMIUM` to the path to a Chromium or headless shell executable.

The first call checks plain-text framing in both modes. The Bash check prints per-attempt records and requires five valid attempts and zero invalid attempts in each case. An inconclusive run exits nonzero. To match the saved series, the totals must also show `ranLaterLine` of 0 for plain text and 5 for Ctrl+C. [`plainCheck()`, `bashTrial()` and `bashTrials()` in `e2e.mjs`](e2e.mjs)

```sh
(
  set -e
  mkdir -p target
  scratch=$(mktemp -d "$PWD/target/paste-e2e.XXXXXX")
  trap 'rm -r -- "$scratch"' EXIT
  export TMPDIR="$scratch" UV_NO_CACHE=1
  sha256sum --strict -c paste/evidence/xtermjs-e2e/SHA256SUMS
  node paste/evidence/xtermjs-e2e/e2e.mjs "$XTERMJS_PACKAGES" "$CHROMIUM"
  mkdir "$scratch/bash"
  node paste/evidence/xtermjs-e2e/e2e.mjs "$XTERMJS_PACKAGES" "$CHROMIUM" "$scratch/bash"
)
```

The plain-text check prints these lines with Chromium 153.0.8010.12. The two escape sequences on the last line mark the start and end of the paste.

```text
xterm.js 6.0.0, Chromium 153.0.8010.12
  bracketed=false: "alpha\rbeta\r"
  bracketed=true: "\u001b[200~alpha\rbeta\r\u001b[201~"
```

## Bash behind xterm.js

Headless Chromium 153.0.8010.12 dispatched a browser `ClipboardEvent` on Ubuntu 26.04.1 LTS with Linux `6.18.58.1-microsoft-standard-WSL2`. The relay wrote xterm.js's `onData` bytes to a pseudoterminal (PTY) running Bash 5.3.9. A valid attempt required the Bash prompt and bracketed mode before pasting, the expected text with both markers, a complete PTY write and a relay that stayed open during the 1.5-second observation window and then exited cleanly. Bash printing `PWNED` on its own line marked execution of the later line. [Relay write in `ptybridge.py`](ptybridge.py)

The saved Bash rerun (`bash-rerun`) produced these counts. [Per-attempt records](attempts.jsonl) · [Probe and observation checksums](SHA256SUMS)

| Paste | Valid attempts | Invalid attempts | Later line ran |
|---|---:|---:|---:|
| Plain | 5 | 0 | 0/5 |
| Contains Ctrl+C | 5 | 0 | 5/5 |

The same file includes two runs that stopped before pasting. An early run detected bracketed mode and recorded no prompt (`prompt-not-detected`). In a relay failure check (`relay-exit`), a stand-in for the relay launcher exited with status 37 before readiness. Each run had five invalid attempts per paste and zero valid attempts. The probe sent zero paste bytes and recorded a `null` execution outcome in all of those attempts. [Per-attempt records](attempts.jsonl)

The historical comparison reported the same fractions over five attempts per paste, with bracketed mode and emitted bytes shown only for the first attempt of each case.
