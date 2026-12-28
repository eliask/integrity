// Negative witness: when a browser-test child is killed with SIGKILL mid-run, Chromium launched
// via `--remote-debugging-pipe` exits automatically and leaves zero orphaned processes behind.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

import { requireChromiumBinary } from "./chromium.mjs";

const CHROMIUM_MODULE = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "chromium.mjs");

function pidAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

function findMatchingPids(marker) {
  const pids = [];
  if (fs.existsSync("/proc")) {
    for (const entry of fs.readdirSync("/proc")) {
      if (!/^\d+$/.test(entry)) continue;
      const pid = Number(entry);
      if (pid === process.pid) continue;
      try {
        const cmdline = fs.readFileSync(`/proc/${entry}/cmdline`, "utf8");
        if (cmdline.includes(marker)) pids.push(pid);
      } catch {
        // exited concurrently
      }
    }
    return pids;
  }
  const out = execFileSync("ps", ["-eo", "pid=,args="], { encoding: "utf8" });
  for (const line of out.splitlines ? out.splitlines() : out.split("\n")) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const sp = trimmed.indexOf(" ");
    const pid = Number(trimmed.slice(0, sp));
    const args = trimmed.slice(sp + 1);
    if (pid !== process.pid && args.includes(marker)) pids.push(pid);
  }
  return pids;
}

test("SIGKILL on a browser-test child leaves no surviving Chromium process", async () => {
  const binPath = requireChromiumBinary();
  const marker = `integrity-orphan-check-${process.pid}-${Date.now()}`;
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), `${marker}-`));
  const childCode = `
    import { launchChromiumCdp } from ${JSON.stringify(new URL(`file://${CHROMIUM_MODULE}`).href)};
    const cdp = await launchChromiumCdp(${JSON.stringify(binPath)}, { userDataDir: ${JSON.stringify(userDataDir)} });
    await cdp.send("Page.navigate", { url: "about:blank" });
    await cdp.evaluate("1 + 1");
    process.stdout.write(JSON.stringify({ chromePid: cdp.pid, userDataDir: cdp.userDataDir }) + "\\n");
    setInterval(() => {}, 60000);
  `;

  const child = spawn(process.execPath, ["--input-type=module", "-e", childCode], {
    stdio: ["ignore", "pipe", "pipe"],
  });

  let chromePid;
  try {
    const info = await new Promise((resolve, reject) => {
      let stdout = "";
      let stderr = "";
      const timer = setTimeout(() => {
        reject(new Error(`Child did not start Chromium in time. Stderr:\n${stderr}`));
      }, 120000); // A hang guard, not a measure: a cold Chromium start took 18 s on a GitHub runner.
      child.stdout.on("data", (chunk) => {
        stdout += chunk.toString("utf8");
        const nl = stdout.indexOf("\n");
        if (nl !== -1) {
          clearTimeout(timer);
          resolve(JSON.parse(stdout.slice(0, nl)));
        }
      });
      child.stderr.on("data", (chunk) => {
        stderr += chunk.toString("utf8");
      });
      child.once("exit", (code) => {
        clearTimeout(timer);
        reject(new Error(`Child exited (${code}) before reporting Chromium PID. Stderr:\n${stderr}`));
      });
    });

    chromePid = info.chromePid;
    assert.ok(pidAlive(chromePid), `Chromium PID ${chromePid} should be alive before SIGKILL`);

    // Kill the parent test process abruptly with SIGKILL (no close() runs).
    child.kill("SIGKILL");
    await new Promise((resolve) => child.once("exit", resolve));

    // The loop ends as soon as Chromium is gone; the deadline only bounds a real survivor.
    const deadline = Date.now() + 30000;
    while (Date.now() < deadline) {
      if (!pidAlive(chromePid) && findMatchingPids(marker).length === 0) break;
      await new Promise((r) => setTimeout(r, 50));
    }

    const survivors = findMatchingPids(marker);
    assert.equal(pidAlive(chromePid), false, `Chromium PID ${chromePid} survived SIGKILL of its test parent`);
    assert.deepEqual(survivors, [], `Chromium helper(s) survived SIGKILL: ${survivors.join(", ")}`);
  } finally {
    if (child.exitCode === null) {
      child.kill("SIGKILL");
    }
    for (const pid of findMatchingPids(marker)) {
      try {
        process.kill(pid, "SIGKILL");
      } catch {
        // already gone
      }
    }
    fs.rmSync(userDataDir, { recursive: true, force: true });
  }
});
