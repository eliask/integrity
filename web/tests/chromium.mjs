// Drives the built debugger site in headless Chromium over the DevTools protocol. Every browser
// test uses this file, and none skips: a missing browser fails the run, so the gate cannot pass
// without the browser checks.
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

export const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

const MIME_TYPES = {
  ".css": "text/css; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".bin": "application/octet-stream",
  ".mjs": "application/javascript; charset=utf-8",
  ".svg": "image/svg+xml",
  ".wasm": "application/wasm",
};

/** The Chromium executable to test with; throws with what to install when there is none. */
export function requireChromiumBinary() {
  const configured = process.env.CHROMIUM_BIN;
  if (configured) {
    if (fs.existsSync(configured)) return configured;
    throw new Error(`CHROMIUM_BIN is set to ${configured}, which does not exist.`);
  }
  const cacheDir = path.join(os.homedir(), ".cache", "ms-playwright");
  if (fs.existsSync(cacheDir)) {
    for (const entry of fs.readdirSync(cacheDir).sort().reverse()) {
      if (entry.startsWith("chromium_headless_shell-")) {
        const candidate = path.join(cacheDir, entry, "chrome-headless-shell-linux64", "chrome-headless-shell");
        if (fs.existsSync(candidate)) return candidate;
      }
      if (entry.startsWith("chromium-")) {
        const candidate = path.join(cacheDir, entry, "chrome-linux64", "chrome");
        if (fs.existsSync(candidate)) return candidate;
      }
    }
  }
  const pathDirs = (process.env.PATH ?? "").split(path.delimiter).filter(Boolean);
  for (const name of ["chromium", "chromium-browser", "google-chrome", "chrome-headless-shell"]) {
    for (const dir of pathDirs) {
      const candidate = path.join(dir, name);
      if (fs.existsSync(candidate)) return candidate;
    }
  }
  throw new Error(
    "The debugger browser tests need headless Chromium. Install Chromium or Google Chrome " +
      "(or run `npx playwright install chromium`), or set CHROMIUM_BIN to its executable.",
  );
}

/** Assembles the static site from the release WASM build into a fresh temporary directory. */
export function buildSite(prefix) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  execFileSync(
    "uv",
    ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", dir],
    { cwd: REPO_ROOT, stdio: "pipe" },
  );
  return dir;
}

export function startStaticServer(rootDir) {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const rawUrl = new URL(req.url ?? "/", "http://127.0.0.1");
      let rel = decodeURIComponent(rawUrl.pathname);
      if (rel === "/") rel = "/index.html";
      if (rel.endsWith("/")) rel += "index.html";
      const filePath = path.resolve(rootDir, `.${rel}`);
      if (!filePath.startsWith(path.resolve(rootDir) + path.sep) || !fs.existsSync(filePath)) {
        res.writeHead(404);
        res.end("Not found");
        return;
      }
      const ext = path.extname(filePath).toLowerCase();
      res.writeHead(200, { "Content-Type": MIME_TYPES[ext] ?? "application/octet-stream" });
      fs.createReadStream(filePath).pipe(res);
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => resolve({ server, port: server.address().port }));
  });
}

function processAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

// Stops Chromium and deletes its profile. Closing fd 3 (the debugging pipe) makes Chromium exit
// on its own even if the test process dies with SIGKILL; close() also sends Browser.close and
// waits for exit before removing the profile so helper processes do not trigger ENOTEMPTY.
async function stopChromium(proc, pipeWrite, userDataDir) {
  try {
    pipeWrite?.end();
  } catch {
    // already closed
  }
  if (proc.pid !== undefined && proc.exitCode === null) {
    const start = Date.now();
    while (proc.exitCode === null && processAlive(proc.pid)) {
      const waited = Date.now() - start;
      if (waited > 10000) throw new Error(`Chromium process ${proc.pid} outlived SIGKILL`);
      if (waited > 4000) {
        try {
          process.kill(proc.pid, "SIGKILL");
        } catch {
          // exited since the check
        }
      } else if (waited > 2000) {
        try {
          process.kill(proc.pid, "SIGTERM");
        } catch {
          // exited since the check
        }
      }
      await new Promise((r) => setTimeout(r, 40));
    }
  }
  fs.rmSync(userDataDir, { recursive: true, force: true });
}

/**
 * Starts headless Chromium on a fresh profile over `--remote-debugging-pipe` (fds 3 and 4,
 * NUL-delimited JSON messages). Not detached: when the parent dies even with SIGKILL, the pipe
 * closes and Chromium exits immediately instead of surviving as an orphan.
 */
export async function launchChromiumCdp(binPath, options = {}) {
  const userDataDir = options.userDataDir ?? fs.mkdtempSync(path.join(os.tmpdir(), "integrity-chrome-"));
  const proc = spawn(
    binPath,
    [
      "--headless=new",
      "--no-sandbox",
      "--disable-gpu",
      "--disable-dev-shm-usage",
      "--remote-debugging-pipe",
      `--user-data-dir=${userDataDir}`,
      "about:blank",
    ],
    // fds: 0=stdin, 1=stdout, 2=stderr, 3=CDP write (parent->browser), 4=CDP read (browser->parent).
    { stdio: ["ignore", "pipe", "pipe", "pipe", "pipe"], detached: false },
  );

  const pipeWrite = proc.stdio[3];
  const pipeRead = proc.stdio[4];
  let stderrBuf = "";
  proc.stderr.on("data", (chunk) => {
    stderrBuf += chunk.toString("utf8");
  });

  let nextId = 1;
  const pending = new Map();
  const events = [];
  let closed = false;
  let sessionId = null;

  const failAllPending = (err) => {
    for (const { reject, timer } of pending.values()) {
      clearTimeout(timer);
      reject(err);
    }
    pending.clear();
  };

  // Frame raw bytes on fd 4 by 0x00 delimiter so multi-byte UTF-8 sequences are never split.
  let rxChunks = [];
  pipeRead.on("data", (chunk) => {
    let start = 0;
    for (let i = 0; i < chunk.length; i += 1) {
      if (chunk[i] === 0) {
        rxChunks.push(chunk.subarray(start, i));
        const frame = rxChunks.length === 1 ? rxChunks[0] : Buffer.concat(rxChunks);
        rxChunks = [];
        start = i + 1;
        if (frame.length === 0) continue;
        const msg = JSON.parse(frame.toString("utf8"));
        if (msg.id !== undefined && pending.has(msg.id)) {
          const { resolve, reject, timer } = pending.get(msg.id);
          pending.delete(msg.id);
          clearTimeout(timer);
          if (msg.error) reject(new Error(`${msg.error.code}: ${msg.error.message}`));
          else resolve(msg.result);
        } else if (msg.method) {
          events.push(msg);
        }
      }
    }
    if (start < chunk.length) {
      rxChunks.push(chunk.subarray(start));
    }
  });

  pipeWrite.on("error", () => {
    // Ignore EPIPE when closing or after Chromium exits.
  });
  proc.once("exit", (code, signal) => {
    if (!closed) {
      failAllPending(new Error(`Chromium exited (${code ?? signal}) unexpectedly. Stderr:\n${stderrBuf}`));
    }
  });

  const sendRaw = (method, params = {}, sid = undefined) => {
    const id = nextId++;
    const payload = sid ? { id, method, params, sessionId: sid } : { id, method, params };
    const encoded = Buffer.from(`${JSON.stringify(payload)}\0`, "utf8");
    return new Promise((resolve, reject) => {
      if (closed) {
        reject(new Error(`CDP pipe closed before sending ${method}`));
        return;
      }
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`No DevTools answer to ${method} within 60 seconds`));
      }, 60000);
      pending.set(id, { resolve, reject, timer });
      pipeWrite.write(encoded, (err) => {
        if (err && pending.has(id)) {
          pending.delete(id);
          clearTimeout(timer);
          reject(err);
        }
      });
    });
  };

  // Attach to the initial page target (or create one) in flattened session mode.
  try {
    const { targetInfos } = await sendRaw("Target.getTargets");
    let page = targetInfos.find((t) => t.type === "page");
    if (!page) {
      const { targetId } = await sendRaw("Target.createTarget", { url: "about:blank" });
      page = { targetId };
    }
    const attached = await sendRaw("Target.attachToTarget", { targetId: page.targetId, flatten: true });
    sessionId = attached.sessionId;
  } catch (error) {
    closed = true;
    await stopChromium(proc, pipeWrite, userDataDir);
    throw error;
  }

  // Browser/Target commands go on the root session; page-domain commands use the attached sessionId.
  const send = (method, params = {}) => {
    const rootDomain = method.startsWith("Browser.") || method.startsWith("Target.");
    return sendRaw(method, params, rootDomain ? undefined : sessionId);
  };

  const evaluate = async (expression) => {
    const r = await send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (r.exceptionDetails) {
      throw new Error(`Page eval exception: ${JSON.stringify(r.exceptionDetails)}`);
    }
    return r.result?.value;
  };

  const waitFor = async (predicateExpr, desc, timeoutMs = 15000) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (await evaluate(`Boolean((${predicateExpr})())`)) return;
      await new Promise((r) => setTimeout(r, 40));
    }
    throw new Error(`Timed out waiting for: ${desc}`);
  };

  // No browser outlives its test, and no profile outlives its browser.
  const close = async () => {
    if (closed) return;
    try {
      await Promise.race([
        sendRaw("Browser.close"),
        new Promise((r) => setTimeout(r, 2000)),
      ]);
    } catch {
      // already closing
    }
    closed = true;
    failAllPending(new Error("CDP closed"));
    await stopChromium(proc, pipeWrite, userDataDir);
  };

  return { send, evaluate, waitFor, events, close, pid: proc.pid, userDataDir };
}

/**
 * Opens the debugger as the policy workflow tests start: with the `prose@1` field policy from the
 * page link and one example selected. The page itself opens on an empty editor with no field
 * policy; these tests exercise what a chosen policy does.
 */
export async function openWithProsePolicy(cdp, pageUrl, exampleId = "zwsp-inside-word") {
  // A change of the hash alone keeps the old page, so every open starts from an empty document.
  await cdp.send("Page.navigate", { url: "about:blank" });
  await cdp.send("Page.navigate", { url: `${pageUrl}#prose@1:any` });
  await cdp.waitFor(
    `() => document.querySelector('[data-role="field-btn"][data-field-id="prose@1"]')?.getAttribute('aria-pressed') === 'true' && document.querySelector('[data-role="review-headline"]')?.textContent === 'Nothing to inspect yet'`,
    "the debugger with prose@1",
  );
  await cdp.evaluate(`(() => {
    const select = document.querySelector('[data-role="example-select"]');
    select.value = ${JSON.stringify(exampleId)};
    select.dispatchEvent(new Event('change', { bubbles: true }));
  })()`);
}
