#!/usr/bin/env python3
"""Run Bash or zsh with the paste guards on pseudo-terminals, each in a throwaway HOME.

`trials` writes pastes that contain ^C, ^\\ or ^Z, at the prompt and into `cat`, and counts the
runs in which the line after the control character ran within 1.5 s. A run counts only if the
shell showed a prompt with bracketed paste on, `cat` reached the foreground, the last 0.5 s of
the window passed without output, and the shell was back in the foreground afterwards; other
runs are reported as invalid and left out of the counts.

`checks` asserts what the guards promise: NOFLSH at the prompt, during a command and after
exit; the status that later prompt hooks see; refusal when a precondition fails, with status 1
from `source` and no hook installed; full installation under the options that make unset
variables or failed commands errors (Bash `set -u`, `set -e`; zsh `no_unset`, `err_exit`,
`err_return`); idempotent sourcing; and the opt-in discard, including its use of the host's
signal numbers. With a Bash older than 5.1, such as macOS's /bin/bash 3.2, it asserts only
that both files refuse. It exits nonzero if a check fails.

Each shell reads a generated startup file that sets a prompt, runs the --rc lines and sources
the files under test, which run stty and perl. Bash also reads its system file (for example
/etc/bash.bashrc) where it was built to; zsh reads /etc/zshenv but not /etc/zshrc. The test
then types only `cat > /dev/null`, `true | false`, `false`, `(exit 146)`, `printf`,
`declare -p`, `trap -p`, `print` and `source` command lines.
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
        if self.pid == 0:
            try:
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

    def wait_foreground(self, name, timeout=5.0):
        deadline = time.monotonic() + timeout
        while self.foreground()[1] != name:
            if time.monotonic() > deadline:
                raise Invalid(f"{name} did not reach the foreground")
            self._read(0.01)

    def shell_in_foreground(self):
        return self.foreground()[0] == self.pid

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


def sourced(*paths):
    return [f"source {shlex.quote(str(path))}" for path in paths if path]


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
    rc_lines = [*args.rc, *sourced(args.guard, args.discard)]
    print(f"{args.version}; {args.runs} runs per case")
    print(f"startup lines: {'; '.join(args.rc) or 'none'}")
    print(f"sourced: {', '.join(p for p in (args.guard_arg, args.discard_arg) if p) or 'nothing'}")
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
    require(in_command == user_on, f"NOFLSH {'off' if user_on else 'on'} in cat")
    require(after_exit == user_on, f"NOFLSH {'off' if user_on else 'on'} after exit by EOF")
    if exit_trap:
        require(b"existing exit trap saw 1" in output, f"exit output: {output[-200:]!r}")


def check_hook_status(args, hooks, tail=None):
    # The error trap is set only for the second command: in zsh the trap's own command
    # would replace $pipestatus before any precmd hook runs.
    error_trap = (b"trap 'printf \"%s\\n\" \"error trap\"' ERR" if args.shell == "bash"
                  else b"trap 'print -r -- \"error trap\"' ZERR")
    rc = [status_hook(args.shell), *hooks]
    with session(args, rc + sourced(args.guard, args.discard)) as shell:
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
    """How often each hook name appears in the listing when both files are installed once."""
    if args.shell == "bash":
        return {b"__paste_guard_noflsh": 1, b"$__paste_guard_saved": 1,
                b"__paste_guard_restore": 1, b"__discard_after_signal": 1}
    return {b"__paste_guard_noflsh": 1, b"__paste_guard_restore": 2, b"__discard_after_signal": 1}


def hooks(args, shell, extra=()):
    """At a prompt, list the shell's hooks; return how often each name appears."""
    if args.shell == "bash":
        shell.send(b"declare -p PROMPT_COMMAND PS0; trap -p EXIT; " + PROBE)
    else:
        shell.send(b'print -r -- "${precmd_functions-} / ${preexec_functions-} / ${zshexit_functions-}"; '
                   + PROBE)
    listing = shell.read_through(SYNC)  # the typed command line names none of these
    return {name: listing.count(name) for name in [*installed(args), *extra]}, listing


def sourced_with_status(*paths):
    """Startup lines that source each file and print the status `source` returned."""
    return [f"source {shlex.quote(str(path))}; printf '%s\\n' \"sourced {path.name}: $?\"" for path in paths]


def check_idempotent(args):
    twice = sourced(args.guard, args.guard, args.discard, args.discard)
    rc = ["trap 'printf \"%s\\n\" bye' EXIT"] if args.shell == "bash" else []
    with session(args, rc + twice) as shell:
        shell.prompt()
        shell.send(" ; ".join(sourced(args.guard, args.discard)).encode())
        shell.prompt()
        require(shell.noflsh(), "NOFLSH off at the prompt")
        extra = [b"bye"] if args.shell == "bash" else []
        counts, listing = hooks(args, shell, extra)
    expected = {**installed(args), **{name: 1 for name in extra}}
    require(counts == expected, f"hook counts {counts}, expected {expected}: {listing!r}")


def check_refusal(args, rc, path, files=None):
    """Source one file where a precondition fails: `source` must return 1, the file must print
    one line, install no hook and leave NOFLSH off."""
    with session(args, rc + sourced_with_status(path), files) as shell:
        startup = shell.prompt(bracketed=not args.old_bash)  # off by default before Bash 5.1
        at_prompt = shell.noflsh()
        counts, listing = hooks(args, shell)
    require(f"sourced {path.name}: 1\r\n".encode() in startup, f"startup output: {startup!r}")
    require(startup.count(b"not installed") == 1, f"startup output: {startup!r}")
    require(not any(counts.values()), f"hooks installed after the refusal: {listing!r}")
    require(not at_prompt, "NOFLSH on at the prompt")


def check_strict(args, options, interrupt):
    """Source both files after shell options that turn unset variables or failed commands into
    errors. Each `source` must return 0 and every hook must be installed; NOFLSH must follow the
    user's -noflsh. With `interrupt`, cat ends by ^C and the discard must drop the lines queued
    after it; otherwise cat ends at EOF, because errexit makes the shell exit after a command
    that fails."""
    rc = ["stty -noflsh", *options, *sourced_with_status(args.guard, args.discard)]
    with session(args, rc) as shell:
        startup = shell.prompt()
        for path in (args.guard, args.discard):
            require(f"sourced {path.name}: 0\r\n".encode() in startup, f"startup output: {startup!r}")
        require(shell.noflsh(), "NOFLSH off at the prompt")
        counts, listing = hooks(args, shell)
        require(counts == installed(args), f"hook counts {counts}: {listing!r}")
        shell.prompt()
        shell.send(b"cat > /dev/null")
        shell.wait_foreground("cat")
        require(not shell.noflsh(), "NOFLSH on in cat")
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
        shell.send(b"cat > /dev/null")
        shell.wait_foreground("cat")
        require(shell.noflsh(), "NOFLSH off in cat, so the setting was not read from the tab-indented line")


def check_queued(args, paths, command, keys, kept, rc=()):
    """End command with keys followed by queued lines; check whether the shell read any of them.

    The default queues an empty line and then a blank one: on Linux, cat can still read the
    line after the control character before the signal ends it, so only the second line is
    sure to be left for the shell."""
    with session(args, ["stty -noflsh", *rc, *sourced(*paths)]) as shell:
        shell.prompt()
        shell.send(command)
        shell.wait_foreground("cat")
        os.write(shell.fd, keys + b"\r    \r")
        shell.prompt()
        shell.send(PROBE)
        read = PROMPT in shell.read_through(SYNC)  # another prompt means a queued line was read
    require(read == kept, "the queued input was " + ("discarded" if kept else "read"))


def check_plan(args):
    """Return the checks to run, as (description, function) pairs."""
    g, d, bash = args.guard, args.discard, args.shell == "bash"
    if args.old_bash:
        return [
            ("Bash older than 5.1: guard returned 1 with one line, installed no hook, NOFLSH left off",
             lambda: check_refusal(args, [], g)),
            ("Bash older than 5.1: discard returned 1 with one line, installed no hook",
             lambda: check_refusal(args, [], d)),
        ]
    with_bin = ['PATH="$HOME/bin:$PATH"']
    plan = [
        ("user setting -noflsh: NOFLSH on at the prompt, off in cat and after exit by EOF"
         + ("; an existing EXIT trap ran and saw status 1" if bash else ""),
         lambda: check_noflsh_cycle(args, "-noflsh", exit_trap=bash)),
        ("user setting noflsh: NOFLSH on at the prompt, in cat and after exit by EOF",
         lambda: check_noflsh_cycle(args, "noflsh")),
    ]
    if bash:
        plan += [
            ("guard and discard with scalar PROMPT_COMMAND: after `true | false` the hook saw "
             "status 1 and PIPESTATUS 0 1; after `false` the ERR trap ran once",
             lambda: check_hook_status(args, ["PROMPT_COMMAND=status_hook"])),
            ("guard and discard with array PROMPT_COMMAND: the same, and the last element ran",
             lambda: check_hook_status(
                 args, ["""PROMPT_COMMAND=(status_hook 'printf "%s\\n" "array tail"')"""], b"array tail")),
            ("promptvars off: guard returned 1 with one line, installed no hook, NOFLSH left off",
             lambda: check_refusal(args, ["shopt -u promptvars"], g)),
            ("set -u: both files returned 0 and installed every hook; NOFLSH on at the prompt, off "
             "in cat and after exit; lines queued after ^C in cat discarded",
             lambda: check_strict(args, ["set -u"], interrupt=True)),
            ("set -e: both files returned 0 and installed every hook; NOFLSH on at the prompt, off "
             "in cat and after exit",
             lambda: check_strict(args, ["set -e"], interrupt=False)),
        ]
    else:
        plan += [
            ("guard and discard with precmd_functions: after `true | false` the hook saw status 1 "
             "and pipestatus 0 1; after `false` the ZERR trap ran once",
             lambda: check_hook_status(args, ["precmd_functions=(status_hook)"])),
            ("tty frozen with ttyctl -f: guard returned 1 with one line, installed no hook, NOFLSH left off",
             lambda: check_refusal(args, ["ttyctl -f"], g)),
            ("setopt no_unset warn_create_global: both files returned 0 and installed every hook; "
             "NOFLSH on at the prompt, off in cat and after exit; lines queued after ^C in cat discarded",
             lambda: check_strict(args, ["setopt no_unset warn_create_global"], interrupt=True)),
            ("setopt err_exit err_return: both files returned 0 and installed every hook; NOFLSH on "
             "at the prompt, off in cat and after exit",
             lambda: check_strict(args, ["setopt err_exit err_return"], interrupt=False)),
        ]
    plan += [
        ("both files sourced twice at startup and again at the prompt: one hook each",
         lambda: check_idempotent(args)),
        ("stty -a output without a noflsh word: guard returned 1 with one line, installed no "
         "hook, NOFLSH left off",
         lambda: check_refusal(args, with_bin, g, fake_stty("speed 38400 baud; line = 0;\\n"))),
        ("stty -a fails: guard returned 1 with one line, installed no hook, NOFLSH left off",
         lambda: check_refusal(args, with_bin, g, fake_stty("", status=1))),
        ("stty -a in the macOS layout: setting read from a tab-indented line",
         lambda: check_macos_layout(args)),
        ("perl missing: discard returned 1 with one line, installed no hook",
         lambda: check_refusal(args, with_bin, d, {"bin/perl": "#!/bin/sh\nexit 2\n"})),
        ("guard only: lines queued after ^C in cat are read (the discard is opt-in)",
         lambda: check_queued(args, [g], b"cat > /dev/null", b"\x03", kept=True)),
    ]
    for name, control in CONTROLS:
        plan.append((f"discard only: lines queued after {name} in cat are discarded",
                     lambda control=control: check_queued(args, [d], b"cat > /dev/null", control, kept=False)))
    plan += [
        ("discard only: lines queued after cat ends at ^D with status 0 are read",
         lambda: check_queued(args, [d], b"cat > /dev/null", EOF, kept=True)),
        ("discard only: lines queued after a command ends with status 1 are read",
         lambda: check_queued(args, [d], b"cat > /dev/null; false", EOF, kept=True)),
        ("discard only, with `kill -l TSTP` printing 18 as on macOS: lines queued after a command "
         "ends with status 146 are discarded",
         lambda: check_queued(args, [d], b"cat > /dev/null; (exit 146)", EOF, kept=False, rc=[MACOS_TSTP])),
    ]
    return plan


def run_checks(args):
    print(f"{args.version}; guard: {args.guard_arg}; discard: {args.discard_arg}")
    failed = 0
    for description, run in check_plan(args):
        try:
            run()
            print(f"ok    {description}")
        except (Failure, Invalid, OSError) as error:
            failed += 1
            print(f"FAIL  {description}: {error}")
    return 1 if failed else 0


def positive(text):
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError("must be 1 or more")
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("mode", choices=["trials", "checks"])
    parser.add_argument("shell", choices=["bash", "zsh"])
    parser.add_argument("--guard", help="paste-guard file to source")
    parser.add_argument("--discard", help="discard-after-signal file to source")
    parser.add_argument("--rc", action="append", default=[],
                        help="startup line to run before the sourced files (trials; repeatable)")
    parser.add_argument("--runs", type=positive, default=5, help="runs per case for trials (default 5)")
    parser.add_argument("--zsh-modules", help="module directory for an unpacked zsh package")
    args = parser.parse_args()
    if args.mode == "checks" and not (args.guard and args.discard):
        parser.error("checks needs --guard and --discard")
    args.executable = shutil.which(args.shell)
    if args.executable is None:
        parser.error(f"{args.shell} not found on PATH")
    args.executable = os.path.abspath(args.executable)
    args.guard_arg, args.discard_arg = args.guard, args.discard
    for name in ("guard", "discard"):
        if getattr(args, name):
            setattr(args, name, Path(getattr(args, name)).resolve(strict=True))
    if args.zsh_modules:
        args.zsh_modules = os.path.abspath(args.zsh_modules)
    version = subprocess.run([args.executable, "--version"], capture_output=True, text=True, check=True)
    args.version = version.stdout.splitlines()[0]
    bash = re.match(r"GNU bash, version (\d+)\.(\d+)", args.version)
    args.old_bash = bool(bash) and (int(bash[1]), int(bash[2])) < (5, 1)  # the files refuse it
    sys.exit(run_trials(args) if args.mode == "trials" else run_checks(args))


if __name__ == "__main__":
    main()
