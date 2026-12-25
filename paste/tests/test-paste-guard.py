#!/usr/bin/env python3
"""Run Bash or zsh with a paste guard on pseudo-terminals, each in a throwaway HOME.

`trials` writes pastes that contain ^C, ^\\ or ^Z, at the prompt and into `cat`, and counts the
runs in which the line after the control character ran within 1.5 s. A run counts only if the
shell showed a prompt with bracketed paste on, `cat` reached the foreground, the last 0.5 s of
the window passed without output, and the shell was back in the foreground afterwards; other
runs are reported as invalid and left out of the counts.

`checks` asserts what the guards promise: NOFLSH at the prompt, during a command and after
exit; the status that later prompt hooks see; refusal when a precondition fails, with status 1
from `source` and no hook installed; full installation under the options that make unset
variables or failed commands errors (Bash `set -u`, `set -e`; zsh `no_unset`, `err_exit`,
`err_return`); idempotent sourcing; and the drain, including its use of the host's
signal numbers. With a Bash older than 5.1, such as macOS's /bin/bash 3.2, it asserts only
that the guard refuses. It exits nonzero if a check fails.

Each shell reads a generated startup file that sets a prompt, runs the --rc lines and sources
the guard under test. Bash also reads its system file (for example
/etc/bash.bashrc) where it was built to; zsh reads /etc/zshenv but not /etc/zshrc. The test
then types harmless test commands and checks the output and terminal settings.
Runs on Linux and macOS; `trials` has been run only on Linux. It asks the PTY master for the
foreground process group and gets its leader's name from /proc on Linux and from ps elsewhere.
Needs Python 3.11 or newer (termios.tcsetwinsize).
"""

import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import pty
import re
import select
import shlex
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import termios
import time


PROMPT = b"guard-test> "
BRACKETED_ON = b"\x1b[?2004h"
SYNC = b"probe-complete"
PROBE = b"printf '%s-%s\\n' probe complete"
CONTROLS = [("^C", b"\x03"), ("^\\", b"\x1c"), ("^Z", b"\x1a")]
SECOND = b'echo PW""NED'  # prints PWNED only if the line runs
EOF = b"\x04"
WINDOW = 1.5  # seconds to watch for the later line after a paste
QUIET = 0.5  # the end of the window that must pass without output for a run to count


class Invalid(Exception):
    """A run whose result cannot count."""


class MissedDrain(Invalid):
    """The observer could not deliver a second write within the active drain window."""


class Failure(Exception):
    """A check that did not hold."""


def require(condition, message):
    if not condition:
        raise Failure(message)


def command_name(pid):
    """Return the name a process runs under; raise OSError if there is no such process."""
    if sys.platform == "linux":
        return Path(f"/proc/{pid}/comm").read_text().strip()
    # macOS has no /proc; ucomm is the same short name there and in Linux's ps.
    result = subprocess.run(["ps", "-o", "ucomm=", "-p", str(pid)], capture_output=True, text=True)
    if result.returncode:
        raise ProcessLookupError(f"no process {pid}")
    return result.stdout.strip()


class Session:
    """An interactive shell on a PTY, started in an empty HOME with a generated startup file."""

    def __init__(self, args, home, rc_lines, files):
        self.shell = args.shell
        self.output = b""
        self.last_output = 0.0  # time.monotonic() of the last read that returned data
        self.exited = False
        env = {
            "HOME": str(home),
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "LANG": "C.UTF-8",
            "TERM": "xterm-256color",
            "HISTFILE": "/dev/null",
            "INPUTRC": "/dev/null",
        }
        lines = ["PS1='guard-test> '", "ulimit -c 0", *rc_lines]
        if args.shell == "bash":
            rc = home / "bashrc"
            argv = [args.executable, "--noprofile", "--rcfile", str(rc), "-i"]
        else:
            env["ZDOTDIR"] = str(home)
            rc = home / ".zshrc"
            # Skips /etc/zshrc: Ubuntu's runs compinit, which asks a question before the first
            # prompt when a directory it loads from is writable by others.
            argv = [args.executable, "-o", "no_global_rcs", "-i"]
            if args.zsh_modules:
                lines.insert(0, f"module_path=({shlex.quote(args.zsh_modules)})")
        rc.write_text("\n".join(lines) + "\n")
        for name, text in files.items():
            path = home / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
            path.chmod(0o755)

        self.pid, self.fd = pty.fork()
        # forkpty makes the child the leader of its session and process group.
        self.pgrp = self.pid
        if self.pid == 0:
            try:
                for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
                    signal.signal(sig, signal.SIG_DFL)
                os.chdir(home)
                termios.tcsetwinsize(0, (24, 80))
                os.execve(argv[0], argv, env)
            finally:
                os._exit(127)

    def _read(self, timeout):
        """Read what is available within timeout; raise Invalid once the terminal is closed."""
        if not select.select([self.fd], [], [], max(timeout, 0))[0]:
            return
        try:
            data = os.read(self.fd, 65536)
        except OSError:
            data = b""
        if not data:
            raise Invalid("the shell ended early")
        self.last_output = time.monotonic()
        self.output += data

    def read_through(self, marker, timeout=10.0):
        """Return the output before the next marker and keep what follows it."""
        deadline = time.monotonic() + timeout
        while marker not in self.output:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise Invalid(f"no {marker!r} within {timeout:g} s; read {self.output[-200:]!r}")
            self._read(remaining)
        before, _, self.output = self.output.partition(marker)
        return before

    def prompt(self, bracketed=True):
        """Read through the next prompt, with bracketed paste on unless bracketed is false; return
        the output before it."""
        before = self.read_through(PROMPT)
        if not bracketed:
            return before
        if self.shell == "zsh":
            self.read_through(BRACKETED_ON, timeout=2)  # ZLE turns it on after the prompt
        elif BRACKETED_ON not in before:
            raise Invalid("a prompt without bracketed paste")
        return before

    def collect(self, seconds):
        """Read for a fixed time and return everything not yet consumed."""
        deadline = time.monotonic() + seconds
        while (remaining := deadline - time.monotonic()) > 0:
            try:
                self._read(remaining)
            except Invalid:
                break
        data, self.output = self.output, b""
        return data

    def send(self, line):
        os.write(self.fd, line + b"\r")

    def noflsh(self):
        return bool(termios.tcgetattr(self.fd)[3] & termios.NOFLSH)

    def foreground(self):
        """Return the terminal's foreground process group and its leader's command name."""
        try:
            pgrp = os.tcgetpgrp(self.fd)
            return pgrp, command_name(pgrp)
        except OSError:
            return None, None

    def terminal_state(self, started):
        pgrp = os.tcgetpgrp(self.fd)
        iflag, oflag, cflag, lflag = termios.tcgetattr(self.fd)[:4]
        return (f"foreground group {pgrp}, shell PID {self.pid}, shell group {self.pgrp}, "
                f"terminal flags iflag={iflag:#x} oflag={oflag:#x} cflag={cflag:#x} lflag={lflag:#x}, "
                f"elapsed {time.monotonic() - started:.3f} s")

    def wait_foreground(self, name, timeout=5.0, flags_off=0, *, interrupted=None):
        """Wait for a foreground job by name, or for the main shell when name is None.

        When observing the drain after an interrupt, stop at the returning prompt.
        """
        started = time.monotonic() if interrupted is None else interrupted
        while time.monotonic() - started <= timeout:
            if interrupted is not None and PROMPT in self.output:
                break
            pgrp = os.tcgetpgrp(self.fd)
            try:
                # For Bash the drain subshell leads a separate foreground job. Skip
                # the name lookup at the main prompt, where Readline can clear ICANON.
                foreground = (pgrp == self.pgrp if name is None else
                              pgrp > 0 and pgrp != self.pgrp and command_name(pgrp) == name)
            except OSError:
                foreground = False  # the job exited during the lookup
            if (foreground and not termios.tcgetattr(self.fd)[3] & flags_off
                    and os.tcgetpgrp(self.fd) == pgrp):
                return pgrp
            self._read(0.001)
        state = self.terminal_state(started)
        if interrupted is not None:
            raise MissedDrain(f"missed the active drain window: {state}")
        raise Invalid(f"{name or 'shell'} did not reach the foreground: {state}")

    def shell_in_foreground(self):
        return self.foreground()[0] == self.pgrp

    def wait_exit(self, timeout=5.0):
        """Read until the shell closes the terminal, then reap it."""
        deadline = time.monotonic() + timeout
        while True:
            if time.monotonic() > deadline:
                raise Invalid("the shell did not exit")
            try:
                self._read(deadline - time.monotonic())
            except Invalid:
                break  # the terminal was closed
        while not os.waitpid(self.pid, os.WNOHANG)[0]:
            if time.monotonic() > deadline:
                raise Invalid("the shell closed the terminal but did not exit")
            time.sleep(0.01)
        self.exited = True

    def close(self):
        os.close(self.fd)  # hangs up the terminal
        deadline = time.monotonic() + 2
        while not self.exited:
            if os.waitpid(self.pid, os.WNOHANG)[0]:
                self.exited = True
            elif time.monotonic() > deadline:
                os.kill(self.pid, signal.SIGKILL)
                os.waitpid(self.pid, 0)
                self.exited = True
            else:
                time.sleep(0.01)


@contextmanager
def session(args, rc_lines, files=None):
    with tempfile.TemporaryDirectory(prefix="paste-guard-") as home:
        try:
            shell = Session(args, Path(home), rc_lines, files or {})
        except OSError as error:
            raise Invalid(f"could not start the shell on a PTY: {error}") from error
        try:
            yield shell
        finally:
            shell.close()


def sourced(path):
    return [f"source {shlex.quote(str(path))}"] if path else []


def ran(output):
    return b"PWNED" in [line.strip() for line in output.replace(b"\r", b"\n").split(b"\n")]


def trial(args, rc_lines, control, into_cat):
    """Paste once into a fresh shell.

    Return whether the later line ran, whether NOFLSH was on when the paste arrived, and the
    seconds from the paste to the last output."""
    with session(args, rc_lines) as shell:
        shell.prompt()
        if into_cat:
            shell.send(b"cat > /dev/null")
            shell.wait_foreground("cat")
            paste = b"hello" + control + b"\r" + SECOND + b"\r"
        else:
            paste = b"\x1b[200~echo one" + control + b"\r" + SECOND + b"\r\x1b[201~"
        noflsh = shell.noflsh()
        shell.collect(0)
        start = time.monotonic()
        if (written := os.write(shell.fd, paste)) != len(paste):
            raise Invalid(f"the PTY took {written} of the paste's {len(paste)} bytes")
        after = shell.collect(WINDOW)
        settle = max(shell.last_output - start, 0.0)
        if settle > WINDOW - QUIET:
            raise Invalid(f"output {settle:.2f} s after the paste, so the shell may not have finished")
        if not shell.shell_in_foreground():
            raise Invalid(f"{shell.foreground()[1]} still in the foreground after the paste")
        return ran(after), noflsh, settle


def run_trials(args):
    rc_lines = [*args.rc, *sourced(args.guard)]
    print(f"{args.version}; {args.runs} runs per case")
    print(f"startup lines: {'; '.join(args.rc) or 'none'}")
    print(f"sourced: {args.guard_arg or 'nothing'}")
    print(f"{'control':8} {'at the prompt':15} into cat", flush=True)
    invalid = []
    noflsh = {"at the prompt": [], "while cat runs": []}
    settles = {"at the prompt": [], "into cat": []}
    for name, control in CONTROLS:
        cells = []
        for into_cat, where in ((False, "at the prompt"), (True, "while cat runs")):
            count = valid = 0
            for _ in range(args.runs):
                try:
                    later_ran, flag, settle = trial(args, rc_lines, control, into_cat)
                except Invalid as error:
                    invalid.append(f"{name} {'into cat' if into_cat else 'at the prompt'}: {error}")
                    continue
                valid += 1
                count += later_ran
                noflsh[where].append(flag)
                settles["into cat" if into_cat else "at the prompt"].append(settle)
            cells.append(f"{count}/{valid}")
        print(f"{name:8} {cells[0]:15} {cells[1]}", flush=True)
    print("NOFLSH " + "; ".join(f"{where}: on in {sum(v)}/{len(v)} runs" for where, v in noflsh.items()))
    print("seconds from the paste to the last output: " + "; ".join(
        f"{where}: median {statistics.median(v):.3f}, max {max(v):.3f}" for where, v in settles.items() if v))
    if invalid:
        print(f"invalid runs, not counted: {len(invalid)}")
        for line in invalid:
            print(f"  {line}")
        return 1
    print("invalid runs: none")
    return 0


# Checks. Each returns nothing or raises Failure; an Invalid run also fails the check.

def status_hook(shell):
    if shell == "bash":
        return 'status_hook() { local s=$? p="${PIPESTATUS[*]}"; printf "%s\\n" "hook status $s pipestatus $p"; }'
    return 'status_hook() { local s=$? p="$pipestatus"; print -r -- "hook status $s pipestatus $p" }'


def check_noflsh_cycle(args, user_setting, exit_trap=False):
    rc = [f"stty {user_setting}"]
    if exit_trap:
        rc.append("trap 'printf \"%s\\n\" \"existing exit trap saw $?\"' EXIT")
    with session(args, rc + sourced(args.guard)) as shell:
        shell.prompt()
        at_prompt = shell.noflsh()
        shell.send(b"cat > /dev/null")
        shell.wait_foreground("cat")
        in_command = shell.noflsh()
        os.write(shell.fd, EOF)
        shell.prompt()
        shell.send(b"false")
        shell.prompt()
        os.write(shell.fd, EOF)
        shell.wait_exit()
        after_exit = shell.noflsh()
        output = shell.collect(0)
    user_on = user_setting == "noflsh"
    require(at_prompt, "NOFLSH off at the prompt")
    require(in_command == (user_on or args.shell == "bash"), "unexpected NOFLSH in cat")
    require(after_exit == user_on, f"NOFLSH {'off' if user_on else 'on'} after exit by EOF")
    if exit_trap:
        require(b"existing exit trap saw 1" in output, f"exit output: {output[-200:]!r}")


def check_hook_status(args, hooks, tail=None):
    # The error trap is set only for the second command: in zsh the trap's own command
    # would replace $pipestatus before any precmd hook runs.
    error_trap = (b"trap 'printf \"%s\\n\" \"error trap\"' ERR" if args.shell == "bash"
                  else b"trap 'print -r -- \"error trap\"' ZERR")
    rc = [status_hook(args.shell), *hooks]
    with session(args, rc + sourced(args.guard)) as shell:
        shell.prompt()
        require(shell.noflsh(), "NOFLSH off at the prompt")
        shell.send(b"true | false")
        output = shell.prompt()
        shell.send(error_trap)
        shell.prompt()
        shell.send(b"false")
        trapped = shell.prompt()
    require(b"hook status 1 pipestatus 0 1\r\n" in output, f"hook output: {output!r}")
    if tail:
        require(tail in output, f"{tail!r} missing: {output!r}")
    require(b"hook status 1 " in trapped, f"hook output after `false`: {trapped!r}")
    require(trapped.count(b"error trap") == 1, f"error trap ran {trapped.count(b'error trap')} times")


def installed(args):
    """How often each hook name appears when the guard is installed once."""
    if args.shell == "bash":
        return {b"__paste_guard_drain": 1, b"__paste_guard_restore": 1}
    return {b"__paste_guard_drain": 1, b"__paste_guard_noflsh": 1, b"__paste_guard_restore": 2}


def hooks(args, shell, extra=()):
    """At a prompt, list the shell's hooks; return how often each name appears."""
    if args.shell == "bash":
        shell.send(b"declare -p PROMPT_COMMAND 2>/dev/null || :; trap -p EXIT; " + PROBE)
    else:
        shell.send(b'print -r -- "${precmd_functions-} / ${preexec_functions-} / ${zshexit_functions-}"; '
                   + PROBE)
    listing = shell.read_through(SYNC)  # the typed command line names none of these
    return {name: listing.count(name) for name in [*installed(args), *extra]}, listing


def sourced_with_status(path):
    """Source the guard and print the status it returned."""
    return [f"source {shlex.quote(str(path))}; printf '%s\\n' \"sourced {path.name}: $?\""]


def check_idempotent(args):
    twice = sourced(args.guard) * 2
    rc = ["stty -noflsh"]
    if args.shell == "bash":
        rc.append("trap 'echo bye' EXIT")
    with session(args, rc + twice) as shell:
        shell.prompt()
        shell.send(sourced(args.guard)[0].encode())
        shell.prompt()
        require(shell.noflsh(), "NOFLSH off at the prompt")
        extra = [b"bye"] if args.shell == "bash" else []
        counts, listing = hooks(args, shell, extra)
        shell.prompt()
        os.write(shell.fd, EOF)
        shell.wait_exit()
        require(not shell.noflsh(), "sourcing again overwrote the saved NOFLSH setting")
    expected = {**installed(args), **{name: 1 for name in extra}}
    require(counts == expected, f"hook counts {counts}, expected {expected}: {listing!r}")


def check_refusal(args, rc, files=None):
    """Source one file where a precondition fails: `source` must return 1, the file must print
    one line, install no hook and leave NOFLSH off."""
    with session(args, rc + sourced_with_status(args.guard), files) as shell:
        startup = shell.prompt(bracketed=not args.old_bash)  # off by default before Bash 5.1
        at_prompt = shell.noflsh()
        counts, listing = hooks(args, shell)
    require(f"sourced {args.guard.name}: 1\r\n".encode() in startup, f"startup output: {startup!r}")
    require(startup.count(b"not installed") == 1, f"startup output: {startup!r}")
    require(not any(counts.values()), f"hooks installed after the refusal: {listing!r}")
    require(not at_prompt, "NOFLSH on at the prompt")


def check_strict(args, options, interrupt):
    """Check that the guard installs fully under the user's options."""
    option_status = ["set -o"] if args.shell == "bash" else ["setopt"]
    rc = ["stty -noflsh", *options, *option_status, "echo 'options before'",
          *sourced_with_status(args.guard), *option_status, "echo 'options after'"]
    with session(args, rc) as shell:
        startup = shell.prompt()
        status = f"sourced {args.guard.name}: 0\r\n".encode()
        before, _, after = startup.partition(b"options before\r\n")
        after, _, _ = after.partition(b"options after\r\n")
        require(status in after, f"startup output: {startup!r}")
        require(before == after.removeprefix(status), f"shell options changed: {startup!r}")
        require(shell.noflsh(), "NOFLSH off at the prompt")
        counts, listing = hooks(args, shell)
        require(counts == installed(args), f"hook counts {counts}: {listing!r}")
        shell.prompt()
        shell.send(b"cat > /dev/null")
        shell.wait_foreground("cat")
        require(shell.noflsh() == (args.shell == "bash"), "unexpected NOFLSH in cat")
        if interrupt:
            os.write(shell.fd, b"\x03\r    \r")
            shell.prompt()
            shell.send(PROBE)
            require(PROMPT not in shell.read_through(SYNC), "the lines queued after ^C were read")
        else:
            os.write(shell.fd, EOF)
        shell.prompt()
        os.write(shell.fd, EOF)
        shell.wait_exit()
        require(not shell.noflsh(), "NOFLSH on after exit by EOF")


def fake_stty(text, status=0):
    """A stty that prints text and exits with status for -a, and runs the real stty otherwise."""
    real = shlex.quote(shutil.which("stty"))
    return {"bin/stty": f'#!/bin/sh\nif [ "$1" = -a ]; then printf "%b" {shlex.quote(text)}; exit {status}; fi\n'
                        f'exec {real} "$@"\n'}


MACOS_STTY = (  # the layout of macOS stty -a; the tty itself has -noflsh in this check
    "speed 9600 baud; 24 rows; 80 columns;\\n"
    "lflags: icanon isig iexten echo echoe -echok echoke -echonl echoctl\\n"
    "\\t-echoprt -altwerase noflsh -tostop -flusho pendin -nokerninfo\\n"
    "\\t-extproc\\n"
    "iflags: -istrip icrnl -inlcr -igncr ixon -ixoff ixany imaxbel iutf8\\n"
    "cchars: discard = ^O; dsusp = ^Y; eof = ^D; eol = <undef>;\\n"
)


# Makes `kill -l TSTP` print 18, SIGTSTP's number on macOS, so that the discard's use of the
# host's signal numbers is checked on Linux too, where the number is 20.
MACOS_TSTP = 'kill() { if [ "$*" = "-l TSTP" ]; then echo 18; else builtin kill "$@"; fi; }'


def check_macos_layout(args):
    rc = ["stty -noflsh", 'PATH="$HOME/bin:$PATH"']
    with session(args, rc + sourced(args.guard), fake_stty(MACOS_STTY)) as shell:
        shell.prompt()
        if args.shell == "zsh":
            shell.send(b"cat > /dev/null")
            shell.wait_foreground("cat")
            require(shell.noflsh(), "NOFLSH off in cat")
            os.write(shell.fd, EOF)
            shell.prompt()
        os.write(shell.fd, EOF)
        shell.wait_exit()
        require(shell.noflsh(), "the saved flag was not read from the tab-indented line")


def check_queued(args, command, keys, kept, rc=()):
    """Check whether queued blank lines survive the command's exit."""
    with session(args, ["stty -noflsh", *rc, *sourced(args.guard)]) as shell:
        shell.prompt()
        shell.send(command)
        shell.wait_foreground("cat")
        # Give cat more than one line after the control, in case it reads one before exiting.
        os.write(shell.fd, keys + b"\r    \r")
        shell.prompt()
        shell.send(PROBE)
        read = PROMPT in shell.read_through(SYNC)
    require(read == kept, "the queued input was " + ("discarded" if kept else "read"))


@contextmanager
def interruptible_sleep(args, rc=()):
    with session(args, ["stty noflsh", *rc, *sourced(args.guard)]) as shell:
        before = shell.prompt()
        # The reader stays alive without consuming stdin until the terminal interrupts it.
        shell.send(b"sleep 30")
        shell.wait_foreground("sleep")
        yield shell, before


def check_drain(args):
    """Check exact byte discard and terminal restoration with one PTY write."""
    snapshot = "snapshot() { printf 'tty-settings %s\\n' \"$(stty -g)\"; }"
    hook = "PROMPT_COMMAND=(snapshot)" if args.shell == "bash" else "precmd_functions=(snapshot)"
    rc = ["stty ixoff erase '^H' min 6 time 3", snapshot, hook]
    with interruptible_sleep(args, rc) as (shell, before):
        started = time.monotonic()
        data = b"\xf0\x9f\x92\xff\xfe\0\r" + SECOND + b"\r"
        os.write(shell.fd, b"\x03" + data)
        output = shell.prompt()
        shell.send(PROBE)
        output += shell.read_through(SYNC)
        state = shell.terminal_state(started)
        require(not ran(output), f"a queued line ran: {state}")
        count = f"paste-guard: discarded {len(data)} bytes of terminal input".encode()
        require(count in output, f"expected {count!r}: {output!r}; {state}")
        settings = rb"tty-settings ([^\r\n]+)"
        saved = [without_state_bits(s) for s in re.findall(settings, before)]
        after = [without_state_bits(s) for s in re.findall(settings, output)]
        require(len(saved) == 1 and after == saved,
                f"terminal settings changed: {before!r} -> {output!r}; {state}")


def drain_observation(args):
    """Return the foreground job name and the local-mode bits that mark the drain."""
    if args.shell == "bash":
        return Path(args.executable).name, termios.ICANON
    # zsh drains in the main shell with canonical input and signals off.
    return None, termios.ICANON | termios.ISIG


def drain_trial(args, sustained=False):
    """Deliver a second write only after observing the active drain."""
    with interruptible_sleep(args) as (shell, _):
        interrupted = time.monotonic()
        os.write(shell.fd, b"\x03\xf0\x9f\x92")
        name, flags_off = drain_observation(args)
        pgrp = shell.wait_foreground(name, flags_off=flags_off, interrupted=interrupted)
        tail = b" " if sustained else b"\xff\xfe\0\r" + SECOND + b"\r"
        os.write(shell.fd, tail)
        # Recheck after the write in case the drain handed the terminal back
        # between the observation and the write.
        if (os.tcgetpgrp(shell.fd) != pgrp
                or termios.tcgetattr(shell.fd)[3] & flags_off):
            raise MissedDrain(f"drain ended around the second write: {shell.terminal_state(interrupted)}")
        observed = shell.terminal_state(interrupted)
        if sustained:
            deadline = interrupted + 4
            while PROMPT not in shell.output and time.monotonic() < deadline:
                os.write(shell.fd, b" ")
                shell._read(0.01)
            state = shell.terminal_state(interrupted)
            require(PROMPT in shell.output, f"the drain did not stop while input continued: {state}")
            require(time.monotonic() - interrupted >= 1.8, f"the drain stopped too early: {state}")
        output = shell.prompt()
        if sustained:
            notice = rb"paste-guard: discarded [1-9][0-9]* bytes of terminal input \(2-second limit reached\)"
            require(len(re.findall(notice, output)) == 1, f"expected one time-limit notice: {output!r}; {state}")
        else:
            shell.send(PROBE)
            output += shell.read_through(SYNC)
            require(not ran(output), f"a line from the second write ran; after the write: {observed}")
        return observed


def check_split_drain(args, sustained=False):
    attempts = 3
    for attempt in range(1, attempts + 1):
        try:
            drain_trial(args, sustained)
            return
        except MissedDrain as error:
            if attempt == attempts:
                raise
            print(f"      invalid drain trial {attempt}/{attempts}: {error}")


def check_missed_drain(args):
    """The observer must not take the main shell at its prompt for the drain.

    Wait until the drain has ended, hide the prompt from the observer and ask
    for the drain again. A late observer then sees only the main shell, which
    has to give an invalid trial. This does not depend on machine speed.
    """
    with interruptible_sleep(args) as (shell, _):
        os.write(shell.fd, b"\x03")
        shell.prompt()
        shell.output = b""
        name, flags_off = drain_observation(args)
        try:
            pgrp = shell.wait_foreground(name, timeout=0.5, flags_off=flags_off,
                                         interrupted=time.monotonic())
        except MissedDrain as error:
            print(f"      expected invalid trial: {error}")
            return
        raise Failure(f"the main shell at its prompt was taken for the drain: foreground group {pgrp}, "
                      f"{shell.terminal_state(time.monotonic())}")


# The kernel sets these local-mode bits to record pending work, not as settings.
# macOS sets PENDIN whenever ICANON is turned back on, so a restore shows it.
STATE_BITS = termios.PENDIN | termios.FLUSHO


def without_state_bits(stty_g):
    """Clear the kernel's state bits from `stty -g` output in either layout."""
    macos = re.fullmatch(rb"(gfmt1:.*lflag=)([0-9a-f]+)(:.*)", stty_g)
    if macos:
        lflag = int(macos[2], 16) & ~STATE_BITS
        return macos[1] + b"%x" % lflag + macos[3]
    fields = stty_g.split(b":")  # GNU: iflag:oflag:cflag:lflag:...
    fields[3] = b"%x" % (int(fields[3], 16) & ~STATE_BITS)
    return b":".join(fields)


def check_plan(args):
    """Return the checks to run, as (description, function) pairs."""
    bash = args.shell == "bash"
    if args.old_bash:
        return [
            ("Bash older than 5.1: guard returned 1 with one line, installed no hook, NOFLSH left off",
             lambda: check_refusal(args, [])),
        ]
    with_bin = ['PATH="$HOME/bin:$PATH"']
    in_cat = "on" if bash else "off"
    plan = [
        (f"user setting -noflsh: NOFLSH on at the prompt, {in_cat} in cat, off after exit"
         + (", and the existing EXIT trap saw status 1" if bash else ""),
         lambda: check_noflsh_cycle(args, "-noflsh", exit_trap=bash)),
        ("user setting noflsh: NOFLSH on at the prompt, in cat and after exit",
         lambda: check_noflsh_cycle(args, "noflsh")),
    ]
    if bash:
        plan += [
            ("scalar PROMPT_COMMAND saw status 1 and PIPESTATUS 0 1, and the ERR trap ran once",
             lambda: check_hook_status(args, ["PROMPT_COMMAND=status_hook"])),
            ("array PROMPT_COMMAND preserved status and ran the last element",
             lambda: check_hook_status(
                 args, ['''PROMPT_COMMAND=(status_hook 'printf "%s\n" "array tail"')'''], b"array tail")),
            ("promptvars off: guard returned 1 with one line and installed no hook",
             lambda: check_refusal(args, ["shopt -u promptvars"])),
            ("set -u: guard installed, options stayed set and queued input was drained",
             lambda: check_strict(args, ["set -u"], interrupt=True)),
            ("set -e: guard installed, options stayed set and NOFLSH was restored on exit",
             lambda: check_strict(args, ["set -e"], interrupt=False)),
        ]
    else:
        plan += [
            ("precmd_functions saw status 1 and pipestatus 0 1, and the ZERR trap ran once",
             lambda: check_hook_status(args, ["precmd_functions=(status_hook)"])),
            ("ttyctl -f: guard returned 1 with one line and installed no hook",
             lambda: check_refusal(args, ["ttyctl -f"])),
            ("zsh/system unavailable: guard returned 1 with one line and installed no hook",
             lambda: check_refusal(args, ["zmodload() { return 1 }"])),
            ("no_unset and warn_create_global: guard installed, options stayed set and queued input was drained",
             lambda: check_strict(args, ["setopt no_unset warn_create_global"], interrupt=True)),
            ("err_exit and err_return: guard installed, options stayed set and NOFLSH was restored on exit",
             lambda: check_strict(args, ["setopt err_exit err_return"], interrupt=False)),
        ]
    plan += [
        ("guard sourced repeatedly: hooks installed once and the original NOFLSH was restored",
         lambda: check_idempotent(args)),
        ("stty output lacks noflsh: guard returned 1 with one line and installed no hook",
         lambda: check_refusal(args, with_bin, fake_stty("speed 38400 baud; line = 0;\n"))),
        ("stty -a fails: guard returned 1 with one line and installed no hook",
         lambda: check_refusal(args, with_bin, fake_stty("", status=1))),
        ("stty -a in the macOS layout: saved flag read from a tab-indented line",
         lambda: check_macos_layout(args)),
    ]
    for name, control in CONTROLS:
        plan.append((f"lines queued after {name} in cat were discarded",
                     lambda control=control: check_queued(args, b"cat > /dev/null", control, kept=False)))
    plan += [
        ("the drain discarded malformed UTF-8 and NUL and restored the terminal settings",
         lambda: check_drain(args)),
        ("a second write during the drain did not run a line",
         lambda: check_split_drain(args)),
        ("an observer that missed the drain saw the main shell and called the trial invalid",
         lambda: check_missed_drain(args)),
        ("with sustained input, the drain stopped and reported its time limit",
         lambda: check_split_drain(args, sustained=True)),
        ("lines queued after cat ends at ^D with status 0 were read",
         lambda: check_queued(args, b"cat > /dev/null", EOF, kept=True)),
        ("lines queued after status 1 were read",
         lambda: check_queued(args, b"cat > /dev/null; false", EOF, kept=True)),
        ("lines queued after status 146 were discarded with macOS SIGTSTP number 18",
         lambda: check_queued(args, b"cat > /dev/null; (exit 146)", EOF, kept=False, rc=[MACOS_TSTP])),
    ]
    return plan


def run_checks(args):
    print(f"{args.version}, guard {args.guard_arg}")
    failed = 0
    for description, run in check_plan(args):
        try:
            run()
            print(f"ok    {description}")
        except MissedDrain as error:
            failed += 1
            print(f"INVALID  {description}: {error}")
        except (Failure, Invalid, OSError) as error:
            failed += 1
            print(f"FAIL  {description}: {error}")
    return 1 if failed else 0


def positive(text):
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError("must be 1 or more")
    return value


def self_test():
    def require_failure(fn, needle, case):
        try:
            fn()
        except Failure as err:
            if needle in str(err):
                return
            raise SystemExit(f"self-test: {case}: expected Failure containing {needle!r}, got {err!r}") from None
        raise SystemExit(f"self-test: {case}: expected Failure containing {needle!r}")

    require_failure(lambda: require(False, "broken"), "broken", "require(False)")
    assert ran(b"ok\nPWNED\n") is True
    assert ran(b"ok\n") is False
    base = 0x8031
    assert without_state_bits(b"400:5:bf:%x:3:1c" % (base | STATE_BITS)) == b"400:5:bf:%x:3:1c" % base
    assert (
        without_state_bits(b"gfmt1:cflag=4b00:lflag=%x:oflag=3" % (base | STATE_BITS))
        == b"gfmt1:cflag=4b00:lflag=%x:oflag=3" % base
    )

    # check_plan shape
    assert len(check_plan(argparse.Namespace(shell="bash", old_bash=True, guard=None))) == 1
    assert len(check_plan(argparse.Namespace(shell="bash", old_bash=False, guard=None))) > 1
    assert len(check_plan(argparse.Namespace(shell="zsh", old_bash=False, guard=None))) > 1

    # Live negative witness: a no-op guard must fail check_noflsh_cycle (or check_refusal on old Bash).
    bash_path = shutil.which("bash")
    if bash_path is None:
        raise SystemExit("self-test: bash is required for the live no-op guard witness")
    bash_path = os.path.abspath(bash_path)
    version = subprocess.run([bash_path, "--version"], capture_output=True, text=True, check=True).stdout.splitlines()[0]
    match = re.match(r"GNU bash, version (\d+)\.(\d+)", version)
    old_bash = bool(match) and (int(match[1]), int(match[2])) < (5, 1)
    with tempfile.TemporaryDirectory(prefix="paste-guard-selftest-") as scratch:
        noop = Path(scratch) / "noop.bash"
        noop.write_text(": # no-op guard\n", encoding="utf-8")
        args = argparse.Namespace(
            shell="bash",
            executable=bash_path,
            guard=noop,
            guard_arg=str(noop),
            zsh_modules=None,
            old_bash=old_bash,
            version=version,
        )
        if old_bash:
            require_failure(lambda: check_refusal(args, []), "expected status 1", "no-op guard on old bash")
        else:
            require_failure(lambda: check_noflsh_cycle(args, "-noflsh"), "NOFLSH off at the prompt", "no-op guard")

    print("test-paste-guard.py self-test passed.")


def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("mode", choices=["trials", "checks"])
    parser.add_argument("shell", choices=["bash", "zsh"])
    parser.add_argument("--shell-path", help="path to the shell executable (default: find it on PATH)")
    parser.add_argument("--guard", help="paste-guard file to source")
    parser.add_argument("--rc", action="append", default=[],
                        help="startup line to run before sourcing the guard (trials; repeatable)")
    parser.add_argument("--runs", type=positive, default=5, help="runs per case for trials (default 5)")
    parser.add_argument("--zsh-modules", help="module directory for an unpacked zsh package")
    args = parser.parse_args()
    if args.mode == "checks" and not args.guard:
        parser.error("checks needs --guard")
    shell_command = os.path.abspath(args.shell_path) if args.shell_path is not None else args.shell
    args.executable = shutil.which(shell_command)
    if args.executable is None:
        parser.error(f"shell executable not found or not executable: {shell_command}")
    args.executable = os.path.abspath(args.executable)
    args.guard_arg = args.guard
    if args.guard:
        args.guard = Path(args.guard).resolve(strict=True)
    if args.zsh_modules:
        args.zsh_modules = os.path.abspath(args.zsh_modules)
    version = subprocess.run([args.executable, "--version"], capture_output=True, text=True, check=True)
    args.version = version.stdout.splitlines()[0]
    bash = re.match(r"GNU bash, version (\d+)\.(\d+)", args.version)
    args.old_bash = bool(bash) and (int(bash[1]), int(bash[2])) < (5, 1)  # the files refuse it
    sys.exit(run_trials(args) if args.mode == "trials" else run_checks(args))


if __name__ == "__main__":
    main()
