# Your part of the reach test (about five minutes)

1. From WSL in the repository root run `uv run --offline --no-project python -I paste/experiments/operation-model/reach/owner.py`. It takes about 20 seconds to open two test windows, `integrity-reach direct` and `integrity-reach zellij`; your own WezTerm, Zellij and configuration are not touched.
2. Do what the `cue:` line on the second row of the test editor says, in the window the terminal names. Use only Ctrl+Shift+V, Enter, Ctrl+Z, typing `xy`, and in the Zellij window Alt+Left and Alt+Right to change pane.
3. At U17, close the Zellij test window with its close button; it comes back by itself for the last paste.
4. The clipboard holds only the test values `ab`, `a` and `b` while it runs, and is cleared at the end.
5. Everything closes and is removed when it finishes. If you stop it with Ctrl+C or anything is left, run the same command with `--teardown`.
