# Your two-minute run for amendment 1

1. From WSL in the repository root, run `uv run --offline --no-project python -I paste/experiments/operation-model/reach/owner1.py`. In about 20 seconds two test windows open, `integrity-reach direct` and `integrity-reach zellij`. Your own WezTerm, Zellij and configuration are not touched.
2. Do what the `cue:` line in the test editor says, nine times in the direct window and then nine times in the Zellij window. Use only Ctrl+Shift+V and Enter.
3. In the HELD and MODS tries the line is submitted about two seconds after Enter. Press Enter once and wait.
4. While it runs the clipboard holds only `ab`, and it is cleared at the end. Everything closes by itself; if you stop it with Ctrl+C or anything is left, run the same command with `--teardown`.
