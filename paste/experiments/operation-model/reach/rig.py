"""Process plumbing for the reach test: the test directory on Windows, test WezTerm GUI processes, pane hosts,
the session service, the pseudoconsole instrument, Linux ptys and disposable Zellij sessions.
Every process is started here, remembered by PID and stopped by PID; nothing else is touched."""
import json, os, shutil, signal, socket, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [os.path.join(HERE, "..", "reference")]
from route import spawn_pty

ROOT = os.path.abspath(os.path.join(HERE, "../../../.."))
RAW = os.path.join(ROOT, "target", "reach")
SOCKS = os.path.join(RAW, "s")

def _windows_folders():
    """The Windows profile and local application data folders, asked of Windows once (no user data is involved)."""
    ps = "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe"
    out = subprocess.run([ps, "-NoProfile", "-Command", "$env:USERPROFILE; $env:LOCALAPPDATA"], cwd="/mnt/c",
                         capture_output=True, text=True, check=True).stdout.split()
    return out[0], out[1]


PROFILE, LOCALAPPDATA = _windows_folders()
WINPATH = LOCALAPPDATA + r"\Temp\integrity-reach"
WINDIR = subprocess.run(["wslpath", "-u", WINPATH], capture_output=True, text=True, check=True).stdout.strip()
WEZRUN = subprocess.run(["wslpath", "-u", PROFILE + r"\.local\share\wezterm"], capture_output=True, text=True,
                        check=True).stdout.strip()             # WezTerm's own runtime directory on Windows
WEZDIR = "/mnt/c/Program Files/WezTerm"
CONPTY_DLL = r"C:\Program Files\WezTerm\conpty.dll"
DISTRO = os.environ.get("WSL_DISTRO_NAME", "Ubuntu")
PY = [shutil.which("uv"), "run", "--offline", "--no-project", "python", "-I"]
STARTUP, REATTACH = 10.0, 30.0
STARTED = []                                   # (kind, pid) of every process started, for teardown


def winpath(p):
    return WINPATH + "\\" + os.path.relpath(p, WINDIR).replace("/", "\\")


def wait_for(fn, limit, step=0.02):
    end = time.monotonic() + limit
    while time.monotonic() < end:
        v = fn()
        if v:
            return v
        time.sleep(step)
    return fn()


def read(p, mode="rb"):
    try:
        with open(p, mode) as f:
            return f.read()
    except OSError:
        return b"" if "b" in mode else ""


def deploy():
    os.makedirs(WINDIR, exist_ok=True)
    os.makedirs(SOCKS, exist_ok=True)
    for exe, src, libs in (("clip.exe", "clip.c", ["-lws2_32", "-lbcrypt", "-luser32"]), ("conpty.exe", "conpty.c", [])):
        subprocess.run(["x86_64-w64-mingw32-gcc", "-O2", "-Wall", "-o", os.path.join(WINDIR, exe), os.path.join(HERE, src), *libs], check=True)
    shutil.copy(os.path.join(HERE, "reach.lua"), WINDIR)


def win(args, **kw):
    """Run a Windows program by interop with the test directory as its working directory."""
    return subprocess.run(args, cwd=WINDIR, capture_output=True, **kw)


def taskkill(pid):
    win(["/mnt/c/Windows/System32/taskkill.exe", "/PID", str(pid), "/T", "/F"])


def ask(path, cmd, timeout=10):
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(timeout)
    wait_for(lambda: os.path.exists(path), STARTUP)
    s.connect(path)
    s.sendall(json.dumps(cmd).encode() + b"\n")
    line = s.makefile("rb").readline()
    s.close()
    return json.loads(line)


def wsl(*argv):
    """A command line that runs argv in this distribution under wsl.exe, without a shell."""
    return ["wsl.exe", "-d", DISTRO, "--exec", *argv]


class Host:
    """A pane host (host.py) listening on SOCKS/NAME.sock."""
    def __init__(self, name):
        self.ctl = os.path.join(SOCKS, f"{name}.sock")
        if os.path.exists(self.ctl):
            os.remove(self.ctl)

    def argv(self):
        return ["/usr/bin/env", *(f"-u{v}" for v in ("XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME")),
                *PY, os.path.join(HERE, "host.py"), self.ctl]

    def run(self, argv, pre=b""):
        return ask(self.ctl, {"run": argv, "pre": pre.hex()})

    def wait(self, t=5):
        return ask(self.ctl, {"wait": t}, timeout=t + 5)["exit"]

    def kill(self, sig=signal.SIGTERM):
        return ask(self.ctl, {"kill": int(sig)})

    def quit(self):
        try:
            ask(self.ctl, {"quit": True}, timeout=3)
        except OSError:
            pass


class Gui:
    """A test WezTerm GUI process: --config-file reach.lua, its own --class, always a new process."""
    def __init__(self, name, args, env=None, connect=None):
        self.name, self.k, self.args = name, 0, args
        for f in os.listdir(WINDIR):
            if f.startswith((f"cmd-{name}-", f"out-{name}-", f"info-{name}.", f"lua-{name}.")):
                os.remove(os.path.join(WINDIR, f))
        e = {**os.environ, "REACH_NAME": name, "WSLENV": "REACH_NAME", **(env or {})}
        if env:
            e["WSLENV"] = ":".join(["REACH_NAME", *env])
        how = (["connect", "--class", f"integrity-reach-{name}", connect] if connect else
               ["start", "--always-new-process", "--class", f"integrity-reach-{name}", "--", *args])
        self.proc = subprocess.Popen([f"{WEZDIR}/wezterm-gui.exe", "--config-file", winpath(f"{WINDIR}/reach.lua"), *how],
                                     cwd=WINDIR, env=e, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        info = wait_for(lambda: read(f"{WINDIR}/info-{name}.txt", "r").split(), STARTUP)
        if not info:
            raise RuntimeError(f"GUI {name} did not start")
        self.pid, self.ui = int(info[0]), info[1]
        STARTED.append(("gui", self.pid))

    def cmd(self, *words, timeout=10):
        self.k += 1
        p = f"{WINDIR}/cmd-{self.name}-{self.k}.txt"
        with open(p + ".tmp", "w") as f:
            f.write("\t".join(map(str, words)))
        os.replace(p + ".tmp", p)
        out = wait_for(lambda: read(f"{WINDIR}/out-{self.name}-{self.k}.txt", "r"), timeout)
        if out:
            os.remove(f"{WINDIR}/out-{self.name}-{self.k}.txt")
        if not out.startswith("ok\n"):
            raise RuntimeError(f"Lua command {words[0]} failed: {out!r}")
        return out[3:]

    def log(self):
        return [line.split("\t") for line in read(f"{WINDIR}/lua-{self.name}.log", "r").splitlines()]

    def alive(self):
        return self.proc.poll() is None

    def close(self):
        if self.alive():
            try:
                self.cmd("quit", "active", timeout=3)
            except RuntimeError:
                pass
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                taskkill(self.pid)
                self.proc.wait(5)
        for f in (f"gui-sock-{self.pid}", f"wezterm-gui.exe-log-{self.pid}.txt"):
            p = f"{WEZRUN}/{f}"
            if os.path.exists(p):
                os.remove(p)


class Service:
    def __init__(self, work, windir=WINDIR):
        self.work = work
        os.makedirs(work, exist_ok=True)
        for f in ("app.sock", "ctl.sock"):
            if os.path.exists(os.path.join(work, f)):
                os.remove(os.path.join(work, f))
        self.proc = subprocess.Popen([*PY, os.path.join(HERE, "service.py"), work, *([windir] if windir else [])])
        STARTED.append(("service", self.proc.pid))
        wait_for(lambda: os.path.exists(os.path.join(work, "ctl.sock")), STARTUP)

    def do(self, what, **kw):
        return ask(os.path.join(self.work, "ctl.sock"), {"do": what, **kw})

    def state(self):
        return self.do("state")

    def close(self):
        self.proc.terminate()
        self.proc.wait(5)


class Instrument:
    """Arm C: conpty.exe hosting argv in a pseudoconsole from WezTerm's bundled conpty.dll."""
    def __init__(self, work, argv, dll=CONPTY_DLL):
        self.work = work
        os.makedirs(work, exist_ok=True)
        self.out, self.inp, self.pidf = (f"{work}/{n}" for n in ("out.bin", "in.bin", "pid.txt"))
        cmdline = subprocess.list2cmdline(argv)
        self.proc = subprocess.Popen([f"{WINDIR}/conpty.exe", dll, winpath(self.out), winpath(self.inp), winpath(self.pidf),
                                      "100", "30", cmdline], cwd=WINDIR, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL)
        pids = wait_for(lambda: read(self.pidf, "r").split(), STARTUP)
        self.pid = int(pids[0])
        STARTED.append(("instrument", self.pid))

    def write(self, data):
        self.proc.stdin.write(len(data).to_bytes(4, "little") + data)
        self.proc.stdin.flush()

    def close(self):
        try:
            self.proc.stdin.write(b"\0\0\0\0")
            self.proc.stdin.close()
            self.proc.wait(8)
        except (OSError, subprocess.TimeoutExpired):
            taskkill(self.pid)


class Pty:
    """Arm L: argv in a Linux pty whose master the driver holds, as a terminal would. A reader thread drains
    the master all the time, as a terminal does; without it a program writing 64 KiB blocks on a full pty."""
    def __init__(self, argv, env=None):
        import threading
        self.pid, self.fd = spawn_pty(argv, env)
        STARTED.append(("pty", self.pid))
        self.log, self.lock = bytearray(), threading.Lock()
        threading.Thread(target=self.drain, daemon=True).start()

    def drain(self):
        import select
        while True:
            try:
                select.select([self.fd], [], [], 1.0)
                d = os.read(self.fd, 1 << 16)
            except BlockingIOError:
                continue
            except OSError:
                return
            if not d:
                return
            with self.lock:
                self.log += d

    def pump(self, t=0.0):
        time.sleep(t)

    def write(self, data):
        view = memoryview(data)
        while view:
            try:
                view = view[os.write(self.fd, view[:4096]):]
            except BlockingIOError:
                time.sleep(0.005)

    def close(self):
        try:
            os.kill(self.pid, signal.SIGKILL)
            os.waitpid(self.pid, 0)
        except OSError:
            pass
        os.close(self.fd)


def zellij_session(name, work, panes, focus_label=False):
    """A disposable Zellij 0.46.0 session, isolated by its own socket, cache and data directories and config;
    the layout runs pane hosts. New panes get a sandboxed shell: no rc files, env -i, empty PATH."""
    os.makedirs(work, exist_ok=True)
    env = {"ZELLIJ_SOCKET_DIR": f"{work}/zs", "XDG_CACHE_HOME": f"{work}/xc", "XDG_DATA_HOME": f"{work}/xd",
           "XDG_CONFIG_HOME": f"{work}/xg", "XDG_STATE_HOME": f"{work}/xt"}
    for d in env.values():
        os.makedirs(d, exist_ok=True)
    sandbox = f"{work}/sandbox-sh"
    with open(sandbox, "w") as f:
        f.write('#!/bin/sh\nd=$(mktemp -d "${TMPDIR:-/tmp}/reach-sh.XXXXXX"); mkdir "$d/empty"; cd "$d" || exit 1\n'
                'exec /usr/bin/env -i HOME="$d" PATH="$d/empty" HISTFILE=/dev/null TERM="$TERM" /bin/bash --norc --noprofile\n')
    os.chmod(sandbox, 0o755)

    def pane(h):
        args = " ".join(json.dumps(x) for x in h.argv()[1:])
        return f'pane borderless=true close_on_exit=true command={json.dumps(h.argv()[0])} {{\n args {args}\n }}\n'
    body = pane(panes[0]) if len(panes) == 1 else 'pane split_direction="vertical" {\n' + "".join(pane(h) for h in panes) + "}\n"
    with open(f"{work}/layout.kdl", "w") as f:
        f.write("layout {\n" + body + "}\n")
    with open(f"{work}/config.kdl", "w") as f:
        f.write(f'default_layout "{work}/layout.kdl"\ndefault_shell "{sandbox}"\nshow_startup_tips false\n'
                'show_release_notes false\nsession_serialization false\npane_frames false\nmouse_mode false\n'
                'load_plugins {\n}\n')
    zellij = shutil.which("zellij") or os.path.expanduser("~/.cargo/bin/zellij")
    argv = ["/usr/bin/env", *(f"{k}={v}" for k, v in env.items()), zellij, "--config", f"{work}/config.kdl",
            "--config-dir", work]
    return argv + ["-s", name], argv + ["attach", name], env


def zellij_cleanup(name, env):
    zellij = shutil.which("zellij") or os.path.expanduser("~/.cargo/bin/zellij")
    e = {**os.environ, **env}
    subprocess.run([zellij, "kill-session", name], capture_output=True, env=e)
    subprocess.run([zellij, "delete-session", "--force", name], capture_output=True, env=e)


def zellij_action(name, env, *action):
    zellij = shutil.which("zellij") or os.path.expanduser("~/.cargo/bin/zellij")
    return subprocess.run([zellij, "--session", name, "action", *action], capture_output=True, env={**os.environ, **env})


class Mux:
    """Arm M: WezTerm 20240203's Linux mux server, extracted from the release's Debian package into target/, with
    its own configuration and runtime directory; its panes run the pane host on a Linux pty. The test GUI connects
    to it as a TLS domain on 127.0.0.1 with a throwaway CA, server and client certificate made here (the server
    requires the client certificate's CN to be $USER). The unix-domain proxy route was tried first and failed in
    this release on Windows (WezTerm's end of the proxy socket closed after the first exchange)."""
    BIN = os.path.join(RAW, "mux-deb", "usr", "bin")

    def __init__(self, name, host):
        self.work = os.path.join(RAW, "m", name)
        os.makedirs(os.path.join(self.work, "run"), exist_ok=True)
        self.cfg, self.sock = os.path.join(self.work, "mux.lua"), os.path.join(self.work, "sock")
        pki = self.certificates()
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        prog = ", ".join(json.dumps(a) for a in host.argv())
        with open(self.cfg, "w") as f:
            f.write("return {\n  unix_domains = { { name = 'reach-mux', socket_path = %s } },\n"
                    "  tls_servers = { { bind_address = '127.0.0.1:%d', pem_private_key = %s, pem_cert = %s, pem_root_certs = { %s } } },\n"
                    "  default_prog = { %s },\n  check_for_updates = false,\n}\n"
                    % (json.dumps(self.sock), self.port, json.dumps(pki["server.key"]), json.dumps(pki["server.crt"]),
                       json.dumps(pki["ca.crt"]), prog))
        if os.path.exists(self.sock):
            os.remove(self.sock)
        env = {**os.environ, "XDG_RUNTIME_DIR": os.path.join(self.work, "run")}
        self.proc = subprocess.Popen([os.path.join(self.BIN, "wezterm-mux-server"), "--config-file", self.cfg], env=env,
                                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(os.path.join(self.work, "server.log"), "ab"))
        STARTED.append(("mux-server", self.proc.pid))
        wait_for(lambda: os.path.exists(self.sock), STARTUP)
        for n in ("ca.crt", "client.crt", "client.key"):
            shutil.copy(pki[n], os.path.join(WINDIR, f"mux-{n}"))
        with open(os.path.join(WINDIR, "mux.txt"), "w") as f:
            f.write(f"127.0.0.1:{self.port}\n" + "\n".join(winpath(f"{WINDIR}/mux-{n}") for n in ("ca.crt", "client.crt", "client.key")) + "\n")

    def certificates(self):
        d = os.path.join(self.work, "pki")
        os.makedirs(d, exist_ok=True)
        p = {n: os.path.join(d, n) for n in ("ca.key", "ca.crt", "server.key", "server.crt", "client.key", "client.crt")}
        ssl = lambda *a: subprocess.run(["openssl", *a], check=True, capture_output=True)
        ssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", p["ca.key"], "-out", p["ca.crt"], "-days", "2",
            "-subj", "/CN=integrity-reach-test-ca")
        for who, cn in (("server", "integrity-reach-mux"), ("client", os.environ.get("USER", "elias"))):
            csr = os.path.join(d, f"{who}.csr")
            ssl("req", "-newkey", "rsa:2048", "-nodes", "-keyout", p[f"{who}.key"], "-out", csr, "-subj", f"/CN={cn}")
            ext = os.path.join(d, f"{who}.ext")
            with open(ext, "w") as f:
                f.write("subjectAltName=IP:127.0.0.1\n" if who == "server" else "extendedKeyUsage=clientAuth\n")
            ssl("x509", "-req", "-in", csr, "-CA", p["ca.crt"], "-CAkey", p["ca.key"], "-CAcreateserial", "-out", p[f"{who}.crt"],
                "-days", "2", "-extfile", ext)
        return p

    def check(self):
        """Refuse to run if any default mux server appeared, so nothing can reach a pane it started."""
        stray = os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/run/user/%d" % os.getuid()), "wezterm")
        if os.path.exists(stray):
            raise RuntimeError(f"a default mux server exists ({stray}); stopping before any input")

    def topology(self, gui):
        """The pane host runs on a pty under the mux server, and no console host sits under the test GUI."""
        procs = [line.split(None, 3) for line in subprocess.run(["ps", "-eo", "pid,ppid,tty,comm"], capture_output=True,
                                                                 text=True).stdout.splitlines()[1:]]
        ps = "Get-CimInstance Win32_Process -Filter 'ParentProcessId=%d' | ForEach-Object { $_.Name }" % gui.pid
        names = win(["/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe", "-NoProfile", "-Command", ps],
                    timeout=60).stdout.decode(errors="replace").split()
        version = subprocess.run([os.path.join(self.BIN, "wezterm-mux-server"), "--version"], capture_output=True, text=True)
        return {"server_pid": self.proc.pid, "server_version": version.stdout.strip(), "gui_children": names,
                "server_children": [{"pid": w[0], "tty": w[2], "comm": w[3]} for w in procs if w[1] == str(self.proc.pid)],
                "no_console_host_under_gui": not any(n.lower() in ("openconsole.exe", "conhost.exe") for n in names)}

    def close(self):
        self.proc.terminate()
        try:
            self.proc.wait(5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
        # The test GUI's TLS client makes an empty pki/reach-mux under WezTerm's runtime directory; remove it.
        pki = f"{WEZRUN}/pki"
        for d in (f"{pki}/reach-mux", pki):
            try:
                os.rmdir(d)
            except OSError:
                pass
