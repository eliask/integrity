# Linux man pages: three terminal descriptions that differ from Linux

The Linux man pages describe three terminal behaviours differently from how the Linux kernel implements them:

- termios(3type) says the literal-next character works whenever IEXTEN is set, but Linux honours it only in canonical (line) mode.
- termios(3type) says noncanonical mode performs no input processing, but Linux still turns characters into signals, applies flow control and maps carriage returns.
- TIOCPKT(2const) does not mention the TIOCPKT_IOCTL notification.

Correcting the three passages would let programs that pass text to a terminal rely on the pages. [termios(3type)][page] · [TIOCPKT(2const)][tiocpkt]

## Literal next works only in canonical mode

The VLNEXT entry says the character, usually Ctrl-V, is "Recognized when IEXTEN is set". Linux adds it to the line discipline's receive map only inside `if (L_ICANON(tty))`. In noncanonical mode it arrives as an ordinary byte. The page's IEXTEN entry already says ICANON must also be set for LNEXT, but the VLNEXT entry leaves that condition out. [VLNEXT entry][vlnext] · [IEXTEN entry][iexten] · [Receive map in `n_tty_set_termios()`, v7.4-rc7][ntty-map]

## Noncanonical mode still processes input

The page says that in noncanonical mode "no input processing is performed". Only line editing and the canonical special characters stop, which are erase, kill, end-of-file and the end-of-line characters. Linux still builds the receive map for these in noncanonical mode:

- ISIG: the interrupt, quit and suspend characters raise signals.
- IXON: start and stop control the output.
- ICRNL, INLCR and IGNCR: carriage returns and newlines are mapped or ignored.
- ISTRIP: the eighth bit is cleared.

[Noncanonical mode][noncanon] · [Receive map in `n_tty_set_termios()`, v7.4-rc7][ntty-map]

## TIOCPKT_IOCTL is not documented

In packet mode, the program holding the pty master reads a status byte with each read. Linux sets TIOCPKT_IOCTL in it whenever the slave's settings are written while EXTPROC is set or being cleared. EXTPROC means external processing; it is used by telnet's line mode. The notification says only that a change happened. The reader has to fetch the settings itself. TIOCPKT(2const) lists the other TIOCPKT_* bits but neither this one nor EXTPROC. [`pty_set_termios()`, v7.4-rc7][pty] · [TIOCPKT(2const)][tiocpkt]

## Check it on your own kernel

[`check.py`](../evidence/linux-man-pages/check.py) tests all three on the running kernel with a pseudoterminal and `cat -v`. Given a man-pages checkout, it also searches the pages for TIOCPKT_IOCTL and EXTPROC. All checks passed on Linux 7.4-rc7 in a VM. They passed again on 6.18.58 under WSL2, where the search ran against man-pages at `5196d0a2`. [Result on 7.4-rc7](../evidence/linux-man-pages/result-7.4-rc7.txt)

## How this was found

These came up while comparing how Linux, OpenBSD and NetBSD terminals handle pasted text. The investigation used AI tools. Each statement above links the kernel source lines it rests on, so it can be checked without relying on that work. [Findings F-048 to F-050](../../docs/from-a-pdf-to-the-kernel.md)

[page]: https://git.kernel.org/pub/scm/docs/man-pages/man-pages.git/tree/man/man3type/termios.3type?id=5196d0a232e39b64bb1d1f3a479cafcedef6a387
[iexten]: https://git.kernel.org/pub/scm/docs/man-pages/man-pages.git/tree/man/man3type/termios.3type?id=5196d0a232e39b64bb1d1f3a479cafcedef6a387#n535
[vlnext]: https://git.kernel.org/pub/scm/docs/man-pages/man-pages.git/tree/man/man3type/termios.3type?id=5196d0a232e39b64bb1d1f3a479cafcedef6a387#n637
[noncanon]: https://git.kernel.org/pub/scm/docs/man-pages/man-pages.git/tree/man/man3type/termios.3type?id=5196d0a232e39b64bb1d1f3a479cafcedef6a387#n804
[tiocpkt]: https://git.kernel.org/pub/scm/docs/man-pages/man-pages.git/tree/man/man2const/TIOCPKT.2const?id=5196d0a232e39b64bb1d1f3a479cafcedef6a387
[ntty-map]: https://github.com/torvalds/linux/blob/v7.4-rc7/drivers/tty/n_tty.c#L1796-L1832
[pty]: https://github.com/torvalds/linux/blob/v7.4-rc7/drivers/tty/pty.c#L238-L263
