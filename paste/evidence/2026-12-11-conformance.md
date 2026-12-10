# Which paste routes uphold each invariant

Check the paste entry point before relying on framing. Every marked host route failed the embedded-marker check, while the native paste actions in both Zellij builds and TUIOS passed. The Zellij filtering fork and TUIOS also passed the canonical editing and flow-control checks.

## Passes by route

Direct input goes to the shell session’s pseudoterminal (PTY). Marked input wraps text in bracketed-paste markers. Host input goes through the attached multiplexer client. Host paste was marked for tmux and Zellij. GNU Screen, dvtm, herdr and TUIOS used the mode advertised to the host. Native framing uses the multiplexer’s own paste action. [Original run](conformance/2026-12-11-run.log) · [Follow-up versions, build checksums, commands and host load](conformance/2026-12-11-follow-up-run.log)

Each cell gives **passes / valid attempts**, with failures included in the denominator. Each tested cell had 20 attempts. **Invalid (20)** means all attempts in that cell lacked a required condition or observation. A dash means there was no native-action trial for that route.

| Route | Shell | Canonical editing | Flow control | Input mappings | Editor bindings | Host framing | Native framing | Queue | Output |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Direct marked | Bash | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | — | 20/20 | 20/20 |
| Direct marked | zsh | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | — | 20/20 | 20/20 |
| Direct unmarked | Bash | 0/20 | 0/20 | 20/20 | 0/20 | Invalid (20) | — | 20/20 | 20/20 |
| Direct unmarked | zsh | 0/20 | 0/20 | 20/20 | 0/20 | Invalid (20) | — | 20/20 | 20/20 |
| tmux | Bash | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | 0/20 | 20/20 | 20/20 |
| tmux | zsh | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | 0/20 | 19/20 | 20/20 |
| Zellij upstream main | Bash | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | 20/20 | 20/20 | 20/20 |
| Zellij upstream main | zsh | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | 20/20 | 20/20 | 20/20 |
| Zellij filtering fork | Bash | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 20/20 | 20/20 | 20/20 |
| Zellij filtering fork | zsh | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 20/20 | 20/20 | 20/20 |
| GNU Screen | Bash | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | Invalid (20) | 0/20 | 20/20 |
| GNU Screen | zsh | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | Invalid (20) | 0/20 | 20/20 |
| dvtm | Bash | 0/20 | 0/20 | 20/20 | 0/20 | Invalid (20) | Invalid (20) | 20/20 | 20/20 |
| dvtm | zsh | 0/20 | 0/20 | 20/20 | 0/20 | Invalid (20) | Invalid (20) | 20/20 | 20/20 |
| herdr | Bash | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | — | 20/20 | 20/20 |
| herdr | zsh | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | — | 20/20 | 20/20 |
| TUIOS | Bash | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 20/20 | 20/20 | 20/20 |
| TUIOS | zsh | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 20/20 | 20/20 | 20/20 |

The table retains the original direct, tmux and unaffected upstream Zellij cells. It uses a full rerun of the filtering fork at `0c60b55fb` because the original run used `8cd8e2622`. The herdr/Bash queue cell uses a separate 20-attempt rerun after one recorder read returned two consecutive pastes together. The probe now waits for pane input and checks that a paste has drained before trying a larger size.

Of 2,760 attempts in the table, 1,599 passed, 1,001 failed and 160 were invalid. [Original rows](conformance/2026-12-11-attempts.jsonl) · [Follow-up rows](conformance/2026-12-11-follow-up-attempts.jsonl) · [herdr queue retest rows](conformance/2026-12-11-herdr-bash-queue.jsonl) · [Evidence checksums](conformance/SHA256SUMS)

## What each pass covers

- **Canonical editing** checks that the configured erase character leaves queued text intact when pasted. **Flow control** checks that pasted stop and start characters leave output running or paused as it was. The default Zellij shortcuts intercept Ctrl+S for scroll mode and Ctrl+Q for quit. The follow-up unbound those shortcuts for this case and verified that the typed characters stopped and restarted the output before testing the paste. [Upstream default keybindings](https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-utils/assets/keybinds/default.kdl) · [Fork default keybindings](https://github.com/eliask/zellij/blob/0c60b55fb604be858ddb32cda37b81dfa288546c/zellij-utils/assets/keybinds/default.kdl)
- The **input mapping** check compares line endings and UTF-8 with the carriage-return-to-line-feed mapping off and on. The **editor binding** check requires pasted text to enter the buffer without invoking a binding or submitting the buffer.
- **Framing** checks that one frame reaches the reader and that the shell editor treats the payload as a single paste even when it contains a closing marker. The plain control arrived without a frame in direct unmarked input, in dvtm host input, and in the GNU Screen and dvtm native actions. Herdr’s text API writes bytes directly to a pane, so the headless run used the attached client’s host paste and has no separate native paste result. [Herdr v0.9.5 `handle_pane_send_text`](https://github.com/herdrdev/herdr/blob/v0.9.5/src/app/api/panes.rs)
- **Queue** checks complete delivery to a stalled reader and a ready reader, plus separate delivery of the next key. Both Zellij clients accepted the original host writes before the stalled reader was released. The follow-up also sampled the pane’s unread byte count before releasing the reader. A count of 4,095 bytes shows that Linux’s raw tty input queue was full even if the host had already accepted the paste. GNU Screen returned 1–11 fewer bytes than the 98,329-byte framed sample in 78 of 80 reads across stalled and ready readers. All 40 fresh keys arrived separately. In the failed tmux/zsh attempt, the ready reader got no bytes. [Linux `n_tty_receive_buf_common`](https://github.com/torvalds/linux/blob/v6.18/drivers/tty/n_tty.c)
- **Output** checks display by a reader that renders controls as text. The comparison uses an intentional cursor move. The Zellij fork removed the escape byte and TUIOS removed the cursor sequence. For those routes, the probe records the delivered bytes and supplies the original sample to the same reader through a separate control channel to measure display.

## Rerun one cell

From the repository root on Linux, use uv with a local Python and Bash on `PATH`. This reruns **Direct marked / Bash / Input mappings**. Compare the printed pass, fail and invalid counts with the table. [Case selection in `conformance.py` (`main`)](../tests/conformance.py)

```sh
UV_NO_CACHE=1 uv run --offline --no-project python -I paste/tests/conformance.py \
    --routes direct --framing marked --shells bash --cases transformations \
    --runs 20 --out target/conformance-direct-marked-bash.jsonl
```

Recompute pass and fail verdicts directly from the original observations with `--replay paste/evidence/conformance/2026-12-11-attempts.jsonl`. The follow-up harness replayed 1,280 valid rows with zero changes, including 759 passes and 521 failures. [Replay command and result](conformance/2026-12-11-follow-up-run.log)
