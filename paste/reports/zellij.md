# Zellij: filter recognized pastes before writing to a pane

On Zellij upstream main (`34193e275`), a later line ran in 5–9 of 20 marked pastes per case at ready Bash and zsh prompts when the paste carried a control the fork filters. With the filtering fork (`0c60b55fb`), it ran in 0 of 20 in each of the same cases. Port the fork’s filter and remapped-signal check to the interactive paste path. [Measured comparison][filtering] · [Filtering fork revision][zellij-fork] · [Issue #6114][zellij-6114]

## Filter in both pane modes

Change the interactive client’s `InputEvent::Paste` branch to dispatch a single `Action::Paste`. In the server paste handler, remove ASCII control bytes other than tab, line feed and carriage return. Apply the filter whether the pane requests bracketed paste markers or receives the body alone. [Interactive paste dispatch][zellij-client] · [Server paste handler][zellij-server] · [Fork filter][zellij-filter]

VTE’s 2015 fix applied its filter before adding any requested paste markers. [Paste safety history](../docs/prior-art.md#timeline)

## What the filter covers

On Linux and macOS, refuse a marked paste when the pane has an enabled interrupt, quit or suspend character assigned to a byte the filter keeps. Include delayed suspend on macOS when extended input processing is on. Input without host paste markers follows the ordinary key path. [Remapped signal check][zellij-fork] · [Refusal behavior and limits][pane-input]

For marked pastes into `cat` carrying controls the fork filters, a later line ran in 320/360 on upstream main and 0/360 on the fork. In separate job-handoff trials, a later line still ran with the earlier filtering build as the shell took the terminal back from a command. [Measured comparison][filtering] · [Framing at job handoff][framing]

[zellij-client]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-client/src/input_handler.rs#L199-L224
[zellij-server]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-server/src/tab/mod.rs#L5531-L5555
[zellij-6114]: https://github.com/zellij-org/zellij/issues/6114
[zellij-fork]: https://github.com/eliask/zellij/commit/0c60b55fb604be858ddb32cda37b81dfa288546c
[zellij-filter]: https://github.com/eliask/zellij/blob/0c60b55fb604be858ddb32cda37b81dfa288546c/zellij-utils/src/input/paste.rs#L1-L14
[filtering]: ../evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line
[pane-input]: ../evidence/2026-12-10-filtering-sender.md#what-the-pane-receives
[framing]: ../evidence/2026-12-10-filtering-sender.md#framing-at-job-handoff
