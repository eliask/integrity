# Zellij paste filtering on upstream main and in eliask/zellij

For host-marked pastes carrying controls the filter removes, a later line ran on Zellij upstream main (`34193e275`) in 54/160 attempts at ready Bash and zsh prompts and 320/360 into a running `cat`. On eliask/zellij (`0c60b55fb`), it ran in 0/160 at prompts and 0/360 into `cat`. eliask/zellij also refused the marked pastes when the pane’s interrupt character was `%`. [Upstream main attempts][main-rows] · [eliask/zellij attempts][fork-rows] · [eliask/zellij remap attempts][remap-rows]

## Which pastes ran a later line

Each result uses 20 valid attempts per build and shell. Both builds used Bash 5.3.9(1) and the unpacked Ubuntu zsh 5.9 package in fresh one-pane Linux sessions without plugins. [Upstream main run log][main-log] · [eliask/zellij run log][fork-log] · [eliask/zellij remap run log][remap-log]

The command log (`accepted_later`) supplies the count when available. Otherwise, the count uses the pane dump (`ran`). At zsh prompts, 39 of 60 upstream main attempts and all 60 eliask/zellij attempts used the pane dump. Across four upstream prompt cases, the command log recorded five later lines the pane dump missed. [Upstream main attempts][main-rows] · [eliask/zellij attempts][fork-rows] · [`shell_trial()` in `zj.py`](zellij/zj.py)

| Paste target and case | Upstream main, Bash | Upstream main, zsh | eliask/zellij, per shell tested |
|---|---:|---:|---:|
| Ready prompt, Ctrl+C, 164 bytes | 7/20 | 5/20 | 0/20 |
| Ready prompt, Ctrl+backslash, 164 bytes | 6/20 | Untested | 0/20 |
| Ready prompt, Ctrl+Z, 164 bytes | 9/20 | Untested | 0/20 |
| Ready prompt, Ctrl+C, 16,064 bytes | 6/20 | 9/20 | 0/20 |
| Ready prompt, Ctrl+C, 64,064 bytes | 5/20 | 7/20 | 0/20 |
| `cat`, Ctrl+C, Ctrl+backslash or Ctrl+Z | 20/20 each | 20/20 each | 0/20 each |
| Guarded `cat`, Ctrl+C, 16,000 bytes of padding | 0/20 | 0/20 | 0/20 |
| Guarded `cat`, Ctrl+C, 24,000, 32,000 or 64,000 bytes of padding | 20/20 each | 20/20 each | 0/20 each |
| `cat`, Ctrl+D at the start of a line | 20/20 | 20/20 | 0/20 |
| `cat`, interrupt reassigned to Ctrl+G | 20/20 | 20/20 | 0/20 |
| `cat`, interrupt reassigned to `%` | 20/20 | 20/20 | 0/20 (paste refused) |
| `cat`, Ctrl+C without host paste markers | 20/20 | 20/20 | 20/20 |

The two eliask/zellij remap rows use the rerun. In the full run, the harness marked all 40 `%` attempts invalid because `cat` stayed in the foreground. In the rerun, the harness ended `cat` after the refusal and recorded `reader_ended_by_harness` in all 40 `%` attempts. [eliask/zellij attempts][fork-rows] · [eliask/zellij remap attempts][remap-rows] · [`shell_trial()` in `zj.py`](zellij/zj.py)

Only the padded `cat` cases used the earlier prompt guard and one-shot flush, which clears queued input once after a signal status. Prompt sizes include the paste markers. The padding sizes count the filler bytes alone. [Earlier `cat` timing trials](2026-12-10-races.md#a-paste-into-cat-that-arrives-in-parts) · [`shell_rows()` and `body_for()` in `zj.py`](zellij/zj.py)

For the released Zellij 0.45.1 build, see the [saved shell attempts](zellij/results/results-upstream.jsonl).

## What the pane receives

Host start and end markers let Zellij recognize a paste. Upstream main sends the opening marker, the body and the closing marker as separate writes. The pane handles the markers according to its bracketed paste setting and forwards the controls in the body in either mode. eliask/zellij uses one paste action and applies the same byte filter in both pane modes. [Upstream client paste handling][upstream-client] · [Upstream pane input][upstream-pane] · [eliask/zellij filter][filter] · [eliask/zellij pane write][one-write]

On Linux and macOS, eliask/zellij refuses marked pastes into a running pane if an enabled interrupt, quit or suspend character is assigned to a byte the filter keeps. On macOS, it also checks delayed suspend when extended input processing is on. The refusal depends on the pane’s settings and applies to the whole paste, even when the paste omits that character. If the check cannot read the pane’s settings, it applies the fixed filter alone. Other remapped special characters can still act on pasted bytes, and the settings can change between the check and the write. [Pane paste refusal][refusal] · [Terminal signal check][signals]

In both pane modes the earlier filtering build kept tab, line feed, carriage return, printable ASCII and the UTF-8 sample. It removed the remaining ASCII controls, including Escape and Delete. With bracketed paste on, the pane received both markers. With it off, the pane received just the filtered body. [Raw byte rows](zellij/results/inventory.txt)

## Framing at job handoff

eliask/zellij chooses both markers together using the last bracketed paste setting it read from the pane. In an earlier trial of eliask/zellij, a raw-mode reader, which receives bytes directly, switched that setting. The pane still received the old framing in 13/210 pastes sent after a switch. The opening and closing markers agreed in all 300 pastes. [eliask/zellij pane write][one-write] · [Mode-switch rows](zellij/results/stale-fork.jsonl)

In earlier job-handoff trials, Bash accepted a later line in 1/17 guarded pastes sent after editing began and zsh accepted one in 1/32. eliask/zellij had removed Ctrl+C. The rows count the shell as editing when it is in the foreground with line-by-line input off just before the host write. They leave the arrival time and markers at the pane unknown. [Unguarded handoff rows](zellij/results/results-cmdend.jsonl) · [Guarded handoff rows](zellij/results/results-cmdendC.jsonl) · [Direct shell handoff trials](2026-12-10-races.md#a-paste-as-a-command-ends)

## Routing one paste action and held panes

eliask/zellij groups the body and any markers into one pane write request. Earlier write traces show that the operating system can deliver a large request in parts. The earlier filtering build also refused all 24 pastes into held panes, whose command had exited or was waiting to start. [eliask/zellij pane write][one-write] · [First write traces](zellij/results/run-writes.txt) · [Repeat write traces](zellij/results/run-writes-repeat.txt) · [Held-pane rows](zellij/results/run-held.txt)

## Repeat the filtered prompt check

Run from the repository root in Bash on Linux with uv, local Python 3.11 or newer, and Bash and zsh on `PATH`. Use a short checkout path without spaces. Set `PASTE_ZELLIJ_FORK` to the eliask/zellij executable and, for an unpacked zsh build, set `PASTE_ZSH_MODULES` to its module directory. The check reports one attempt per prompt case and exits nonzero for invalid attempts. [eliask/zellij revision][fork] · [`main()` in `zj.py`](zellij/zj.py) · [SHA-256 checksums](zellij/SHA256SUMS)

```bash
(
    set -e
    mkdir -p target
    scratch=$(mktemp -d "$PWD/target/zj.XXXXXX")
    trap 'rm -r -- "$scratch"' EXIT
    export TMPDIR="$scratch" UV_NO_CACHE=1
    sha256sum --strict -c paste/evidence/zellij/SHA256SUMS
    uv run --offline --no-project python -I paste/evidence/zellij/zj.py \
        shell --sets prompt --runs 1 --accept-log
)
```

[upstream-client]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-client/src/input_handler.rs#L199-L224
[upstream-pane]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-server/src/panes/terminal_pane.rs#L372-L399
[filter]: https://github.com/eliask/zellij/blob/0c60b55fb604be858ddb32cda37b81dfa288546c/zellij-utils/src/input/paste.rs#L1-L14
[one-write]: https://github.com/eliask/zellij/blob/0c60b55fb604be858ddb32cda37b81dfa288546c/zellij-server/src/tab/mod.rs#L6253-L6310
[refusal]: https://github.com/eliask/zellij/blob/0c60b55fb604be858ddb32cda37b81dfa288546c/zellij-server/src/tab/mod.rs#L6187-L6214
[signals]: https://github.com/eliask/zellij/blob/0c60b55fb604be858ddb32cda37b81dfa288546c/zellij-server/src/os_input_output_unix.rs#L894-L923
[fork]: https://github.com/eliask/zellij/commit/0c60b55fb604be858ddb32cda37b81dfa288546c
[main-rows]: zellij/results/results-2026-12-11-upstream-main.jsonl
[fork-rows]: zellij/results/results-2026-12-11-fork-0c60b55fb.jsonl
[remap-rows]: zellij/results/results-2026-12-11-fork-0c60b55fb-remap.jsonl
[main-log]: zellij/results/run-2026-12-11-upstream-main.txt
[fork-log]: zellij/results/run-2026-12-11-fork-0c60b55fb.txt
[remap-log]: zellij/results/run-2026-12-11-fork-0c60b55fb-remap.txt
