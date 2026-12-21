"""Host-side driver for the held-variant campaign: drive.py with the deferred preregistration's trial list and campaign_held.py.

Boots the guest, runs campaign_held.py in chunks, collects the rows.

    uv run --offline --no-project python -I drive_held.py KERNEL OUTDIR BLOCK [BLOCK ...] [--jobs N] [--chunk N] [--limit N]

KERNEL is stock (out/7.4-rc7) or held (out/7.4-rc7-literal-held). BLOCK is ARM or ARM:QUEUE as `campaign_held.py list` prints
them. Rows go to OUTDIR/rows-ARM.jsonl, one chunk at a time, and a chunk whose trials are all present is skipped, so a
stopped run resumes where it left off. Every guest command runs under the rig's run.lock. After each chunk the driver
checks the stop conditions of decision 44 that it can see from the host: a campaign anomaly, a crashed shard, a new
kernel warning in the guest log, more than 20% of a chunk invalid or infrastructure failures, and trace loss. It stops
at the first one and keeps everything.
"""

import json
import subprocess
import sys
import tarfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
RIG = REPO / "target" / "vm-linux-mainline"
LOCK = RIG / "run.lock"
DEFERRED = REPO / "paste" / "evidence" / "kernel-tty" / "prereg-deferred"
TRIALS = DEFERRED / "trials.tsv"
CALIBRATION = HERE / "calibration-held.tsv"
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import campaign_held  # noqa: E402
campaign = campaign_held.campaign

KERNELS = {"stock": ("7.4-rc7", "7.4.0-rc7"), "held": ("7.4-rc7-literal-held", "7.4.0-rc7-literal-held")}
DMESG = "sudo dmesg | grep -ciE 'warning|bug:|oops|call trace|rcu:|hung task|lockdep|general protection|stall'"


def log(message):
    print(time.strftime("%H:%M:%S"), message, flush=True)


def guest(command, **kw):
    return subprocess.run(["flock", str(LOCK), str(RIG / "vm.sh"), "ssh", command], capture_output=True, text=True, **kw)


def running_release():
    r = subprocess.run(["flock", str(LOCK), str(RIG / "vm.sh"), "ssh", "uname -r"], capture_output=True, text=True, timeout=30)
    return r.stdout.strip() if r.returncode == 0 else None


def boot(kernel):
    build, release = KERNELS[kernel]
    if running_release() == release:
        return
    if running_release():
        subprocess.run(["flock", str(LOCK), str(RIG / "vm.sh"), "stop"], check=False)
        time.sleep(5)
    subprocess.run(["ln", "-sfn", f"{build}/bzImage", str(RIG / "out" / "bzImage")], check=True)
    subprocess.run(["flock", "-o", str(LOCK), str(RIG / "vm.sh"), "start"], check=True)
    subprocess.run(["flock", str(LOCK), str(RIG / "vm.sh"), "wait"], check=True)
    assert running_release() == release, running_release()


def push():
    tar = HERE.parent / "campaign-held-files.tar"
    with tarfile.open(tar, "w") as t:
        for p in (HERE / "campaign.py", HERE / "campaign_held.py", HERE.parent / "literal.py", HERE.parent / "held.py", HERE.parent / "observe.py"):
            t.add(p, arcname=p.name)
        t.add(TRIALS, arcname="trials.tsv")
        t.add(CALIBRATION, arcname="calibration-held.tsv")
    r = subprocess.run(["flock", str(LOCK), str(RIG / "vm.sh"), "ssh", "rm -rf -- ~/campaign && mkdir -p ~/campaign/out && tar -C ~/campaign -xf -"],
                       stdin=tar.open("rb"), capture_output=True)
    assert r.returncode == 0, r.stderr
    tar.unlink()


def done_ids(path):
    ids = set()
    if path.exists():
        for line in path.read_text().splitlines():
            if line.strip():
                r = json.loads(line)
                if r["validity"] == "valid" or r["attempt"] == 2:
                    ids.add(r["id"])
    return ids


def main(argv):
    kernel, outdir = argv[0], Path(argv[1])
    opts = {}
    blocks = []
    i = 2
    while i < len(argv):
        if argv[i].startswith("--"):
            opts[argv[i]] = argv[i + 1]
            i += 2
        else:
            blocks.append(argv[i])
            i += 1
    jobs, chunk, limit = int(opts.get("--jobs", 3)), int(opts.get("--chunk", 300)), int(opts.get("--limit", 10**9))
    outdir.mkdir(parents=True, exist_ok=True)
    only_rep, label = int(opts.get("--only-rep", 0)) or None, opts.get("--label")
    schedule = campaign.schedule(str(TRIALS), only_rep, label)
    boot(kernel)
    push()
    env = guest("uname -srv; python3 --version; zsh --version; bash --version | head -1; echo vCPUs $(nproc); cat /proc/loadavg; "
                "cd ~/campaign && sha256sum campaign.py campaign_held.py literal.py held.py observe.py trials.tsv calibration-held.tsv", timeout=60)
    (outdir / f"env-{kernel}.txt").write_text(env.stdout)
    assert "zsh" in env.stdout, env
    frozen = {Path(line.split()[1]).name: line.split()[0] for line in (DEFERRED / "SHA256SUMS").read_text().splitlines()}
    for line in env.stdout.splitlines():
        parts = line.split()
        if len(parts) == 2 and parts[1] in ("literal.py", "held.py", "trials.tsv", "calibration-held.tsv"):
            assert frozen[parts[1]] == parts[0], f"{parts[1]} in the guest is not the frozen file"
    baseline = int(guest(DMESG, timeout=60).stdout.strip() or 0)
    log(f"kernel {kernel}; guest warning-like lines in dmesg at start: {baseline}")
    ran = 0
    for block in blocks:
        arm, _, queue = block.partition(":")
        keys = [k for k in schedule if k[0] == arm and (not queue or k[1] == queue)]
        for key in keys:
            specs = schedule[key]
            rows_path = outdir / f"rows-{key[0]}.jsonl"
            for start in range(0, len(specs), chunk):
                part = specs[start:start + chunk]
                if all(s["id"] in done_ids(rows_path) for s in part) or ran >= limit:
                    continue
                t0 = time.time()
                cmd = (f"cd ~/campaign && rm -f out/rows.*.jsonl out/rc.* out/log.*; "
                       + " ".join(f"(timeout 3000 python3 -I campaign_held.py run --trials trials.tsv --arm {key[0]} --queue '{key[1]}' "
                                  f"--start {start} --count {len(part)} --shard {j}/{jobs} --out out/rows.{j}.jsonl "
                                  + (f"--only-rep {only_rep} --label {label} " if label else "") +
                                  f"> out/log.{j} 2>&1; echo $? > out/rc.{j}) &" for j in range(jobs))
                       + " wait; cat out/rc.* | tr '\\n' ' ' >&2; echo >&2; cat out/rows.*.jsonl")
                r = guest(cmd)
                rcs = (r.stderr.strip().splitlines() or [""])[-1].split()
                new = [json.loads(line) for line in r.stdout.splitlines() if line.strip()]
                with rows_path.open("a") as f:
                    for row in new:
                        f.write(json.dumps(row) + "\n")
                ran += len(part)
                bad = sum(x["validity"] != "valid" for x in new)
                lost = sum(x.get("trace_lost", 0) > 0 for x in new)
                warn = int(guest(DMESG, timeout=60).stdout.strip() or 0)
                log(f"{key[0]} {key[1]} [{start}:{start + len(part)}] rows {len(new)} not-valid {bad} trace-loss {lost} "
                    f"rcs {rcs} dmesg {warn - baseline:+d} {time.time() - t0:.0f}s")
                problems = []
                if r.returncode != 0 or any(c != "0" for c in rcs) or len(rcs) != jobs:
                    problems.append(f"shard exit codes {rcs}, ssh {r.returncode}")
                if any("anomaly" in x for x in new):
                    problems.append("anomaly: " + "; ".join(sorted({x["anomaly"] for x in new if "anomaly" in x})))
                if warn > baseline:
                    problems.append(f"kernel log gained {warn - baseline} warning-like lines")
                if len(new) < len(part):
                    problems.append(f"{len(part) - len(new)} trials missing from the chunk")
                if bad > 0.2 * len(part):
                    problems.append(f"{bad} of {len(part)} trials invalid or infrastructure failures")
                if lost > 0.05 * len(part) and lost > 2:
                    problems.append(f"trace loss in {lost} trials")
                if problems:
                    log("STOP: " + " | ".join(problems))
                    return 1
    log("done")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
