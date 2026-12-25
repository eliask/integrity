# Check whether a pasted Ctrl+C runs the next line

Paste a harmless demo into `cat` in Bash or zsh. If the date and time appear without pressing Enter, the shell ran the pasted `date` line.

1. In Bash or zsh, run `cat > /dev/null` to wait for input and discard it.
2. Open the [raw demo file](demo.txt?raw=true) in a browser. Continue only if the last command is `date`. Select all and copy (Ctrl+A, Ctrl+C, or Cmd+A, Cmd+C on a Mac). The raw file contains U+0003 (Ctrl+C).
3. Return to the terminal where `cat` is waiting and paste once. If your terminal asks for confirmation, choose the paste option you normally use; canceling ends the check without a result.

## Read the result

- **The date and time appear.** Use a terminal that filters pasted signal characters. [Compare terminal paste filters](../comparisons/terminals.md) · [Prevent pasted commands](../README.md)
- **You completed the paste and saw no date.** The check did not show a later command running. Look up your terminal's paste policy to see whether it filters Ctrl+C. [Compare terminal paste filters](../comparisons/terminals.md)

If `cat` is still waiting, press Ctrl+D to return to the shell.
