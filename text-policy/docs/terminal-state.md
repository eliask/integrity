# What breaks a terminal

Bytes that a program prints, or that you paste, can switch your terminal into a state that outlasts the program: garbled letters, a mouse that types junk, a lost scrollback, a reply typed into your prompt. Pipe untrusted text through `text-inspect filter terminal-output` to see such bytes as inert text instead, and filter the clipboard with `text-inspect filter terminal-paste` before you paste. To repair a terminal that is already broken, type `reset` and press Enter, or Ctrl+J if Enter shows `^M`.

```sh
text-inspect filter terminal-output downloaded.log
tail -f app.log | text-inspect filter terminal-output
```

The filter copies text through unchanged and writes everything that can act on the terminal in the escaped notation of the inspector's reports: `ESC [ 2 J` (clear the screen) arrives as the text `\u{001B}[2J`. It exits 1 when it replaced something and prints one line on standard error that counts what, by the kinds below. [Recipes](recipes.md#view-untrusted-output-safely) · [Exit codes](inspector.md#outcomes-and-exit-codes)

## What printed text can do

Most of it is an escape sequence: the ESC character followed by a few bytes. A CSI sequence (control sequence introducer) starts `ESC [`, an OSC (operating system command) starts `ESC ]`, and DCS, APC, PM and SOS strings start `ESC P`, `ESC _`, `ESC ^` and `ESC X` and run to `ESC \`. Each kind is listed by the name `target terminal-output` and the filter's summary give it.

- **`charset`**: SO (Ctrl+N, byte 0x0E) or `ESC ( 0` switches to the line-drawing character set, so letters print as lines and corners: `lqqk` prints as the top of a box. SI (Ctrl+O, byte 0x0F) or `ESC ( B` switches back, which is why printing ^O fixes garbled text. `ESC % @` leaves UTF-8 altogether.
- **`mode`**: `ESC [ ? n h` turns mode n on and `ESC [ ? n l` turns it off, and the terminal keeps it as set when the program ends.
  - The alternate screen (1049) is the second screen full-screen programs draw on. Left on, your scrollback seems gone.
  - Mouse reporting (1000, 1002, 1003, 1006) left on makes mouse clicks, and with 1003 every move, type text such as `[<0;12;5M` at the prompt.
  - Bracketed paste (2004), at a program that does not expect it, wraps each paste in `[200~` and `[201~`.
  - Focus reporting (1004) types `[I` or `[O` when you switch windows.
  - A keyboard protocol (`ESC [ > 1 u`, or `ESC [ > 4 ; 2 m`) makes keys arrive as escape codes, so Ctrl+C can print `[99;5u` instead of stopping a program.
  - Application cursor keys and keypad (1, and `ESC =`) make the arrow keys send other codes, which programs that do not expect them print as `OA` and the like.
  - A hidden cursor (25), auto-wrap off (7: long lines pile up in the last column), insert mode (`ESC [ 4 h`: text pushes the rest of the line right), a scroll region (`ESC [ 1 ; 5 r`: only those lines scroll) and the cursor shape (`ESC [ 2 SP q`) also stay as set.
- **`query`**: `ESC [ 6 n` (where is the cursor), `ESC [ c` (what terminal is this) or `ESC ] 11 ; ?` (what is the background colour) asks the terminal a question, and the terminal answers by typing into the input, as if you had typed it. A reply such as `^[[24;1R` lands at your prompt or in the program reading.
- **`colour`**: SGR (select graphic rendition, `ESC [ 31 m` and the like) sets colour and style. Without a reset, everything after it keeps the colour, the prompt included.
- **`conceal`**: `ESC [ 8 m` hides the text after it: it takes up space and shows nothing.
- **`csi`**: other CSI sequences move the cursor and erase, so later text covers earlier text. `ESC [ 2 J` clears the screen and `ESC [ 1 A` moves up a line, so a harmless line can be printed over a harmful one.
- **`lone-cr`** and **`backspace`**: a CR without LF returns to the start of the line and a backspace moves back one cell, so what follows prints over what was there.
- **`window`**: `ESC [` … `t` resizes, moves or minimizes the window, or asks for its size, which is typed into the input.
- **`title`**: `ESC ] 0 ;` text sets the window title, which can claim any host or directory.
- **`notification`**: `ESC ] 9 ;` text or `ESC ] 777 ; notify ;` … shows a desktop notification, which can claim to come from any program.
- **`hyperlink`**: `ESC ] 8 ; ;` URL turns the text after it into a link to URL, which can point somewhere other than the text says.
- **`clipboard`**: `ESC ] 52 ; c ;` data sets your clipboard, and where the terminal allows it, reads the clipboard into the input.
- **`osc`**: other OSC sequences, such as `ESC ] 4` and `ESC ] 10`, which change the colour palette, so text can turn invisible.
- **`control-string`**: DCS, APC, PM and SOS strings carry images (sixel, kitty graphics) and messages a multiplexer such as tmux passes to the terminal outside it.
- **`escape-unfinished`**: a sequence cut off before its end, as in a truncated log. The terminal waits for the end and swallows the text after it, often several lines.
- **`c1-control`** and **`raw-csi-byte`**: C1 control characters (U+0080 to U+009F) and the raw byte 0x9B act as escape sequences in a terminal set to 8-bit controls.
- **`bell`**, **`control`**: BEL rings the bell or flashes the window; other control characters may be hidden by a log viewer.
- **`bidi-control`** and **`malformed-utf8`**: direction controls reorder the text around them where the terminal supports right-to-left text, and bytes that are not UTF-8 show as replacement characters or act as controls.

## What a paste can do at a prompt

A prompt reads a paste as typed keys, unless it turns on bracketed paste, which zsh, bash 5.1 and later and most editors do: the terminal then marks the paste's start and end, and the prompt inserts what is between as text. `target terminal-paste` and `filter terminal-paste` use these names.

- **`line-break`**: at a prompt without bracketed paste, each line break runs the line before it, and a final one runs the last line before you can read it.
- **`interrupt`**, **`quit`**, **`suspend`** and **`end-of-input`**: Ctrl+C, Ctrl+\\, Ctrl+Z and Ctrl+D stop or end the program reading the paste, and the lines after them can reach the shell instead.
- **`erase`**, **`tab`** and **`flow-control`**: erase keys delete what was typed, TAB completes a word, and Ctrl+S freezes the terminal's output until Ctrl+Q.
- **`paste-end-marker`**: `ESC [ 201 ~` inside the text ends a bracketed paste early, so the rest arrives as typed keys, line breaks included.

## What no filter can prevent

- **Terminal driver settings.** The kernel's terminal settings, such as echo off or raw mode, are set by a program with a system call, not by bytes it prints. A program that crashes leaves them set: you type and see nothing, or Enter shows `^M`. `stty sane` restores them, and `reset` restores them and the terminal's own state.
- **Frozen output.** Ctrl+S stops output at the terminal driver until Ctrl+Q, whatever the text.
- **Programs that bypass the pipe.** A program that writes to `/dev/tty`, or a full-screen program you run directly, never passes its output through the filter.

## What the filter cannot do

- It cannot undo a state the terminal is already in: run `reset` first.
- With `--allow colour`, colour that matches the background hides text, and whether it does depends on the terminal's palette.
- With `--allow progress`, output can move up and overwrite its own earlier lines, the classic way to hide a line.
- With `--allow links`, the filter shows each link's target next to text that names something else, but whether the target is safe to open is yours to judge.
- It passes characters that deceive without acting on the terminal, such as lookalike letters and invisible characters. `text-inspect FILE` reports those.
- It passes emoji, combining marks and right-to-left letters as they are. A terminal and a multiplexer that disagree on their width can misplace the rest of the line until the screen is redrawn.
- A zsh widget that filters each paste runs only after the terminal device and zsh have read it. Ctrl+C still interrupts the line, and an end marker inside the copied text still ends the paste early. Filter the clipboard itself for those. [Filter pastes in zsh](recipes.md#filter-pastes-in-zsh)

[Inspector commands](inspector.md#choose-an-operation) · [Output-side interpretation](../../docs/failure-classes.md#output-side-interpretation) · [ECMA-48](https://ecma-international.org/publications-and-standards/standards/ecma-48/) · [xterm control sequences](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html)
