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

// Resolves with a DevTools WebSocket to Chromium's page once it is open.
async function connectToPage(proc) {
  const devUrl = await new Promise((resolve, reject) => {
    let stderrBuf = "";
    const timer = setTimeout(() => {
      reject(new Error(`Timed out waiting for Chromium DevTools URL. Stderr:\n${stderrBuf}`));
    }, 15000);
    proc.stderr.on("data", (chunk) => {
      stderrBuf += chunk.toString("utf8");
      const m = stderrBuf.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (m) {
        clearTimeout(timer);
        resolve(new URL(m[1]));
      }
    });
    proc.once("error", (err) => {
      clearTimeout(timer);
      reject(err);
    });
    proc.once("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`Chromium exited (${code}) before DevTools URL:\n${stderrBuf}`));
    });
  });

  const targets = await (await fetch(`http://127.0.0.1:${devUrl.port}/json/list`)).json();
  let pageTarget = targets.find((t) => t.type === "page");
  if (!pageTarget) {
    const newRes = await fetch(`http://127.0.0.1:${devUrl.port}/json/new?about:blank`, { method: "PUT" });
    pageTarget = await newRes.json();
  }

  const ws = new WebSocket(pageTarget.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    ws.addEventListener("open", resolve, { once: true });
    ws.addEventListener("error", reject, { once: true });
  });
  return ws;
}

function groupAlive(pid) {
  try {
    process.kill(-pid, 0);
    return true;
  } catch {
    return false;
  }
}

// Stops every process in Chromium's group, then deletes its profile. A full Chrome's helper
// processes keep writing to the profile after the browser process exits, so deleting it
// earlier fails with ENOTEMPTY.
async function stopChromium(proc, userDataDir) {
  if (proc.pid !== undefined) {
    try {
      process.kill(-proc.pid, "SIGTERM");
    } catch {
      // already gone
    }
    const start = Date.now();
    while (groupAlive(proc.pid)) {
      const waited = Date.now() - start;
      if (waited > 10000) throw new Error(`Chromium processes in group ${proc.pid} outlived SIGKILL`);
      if (waited > 2000) {
        try {
          process.kill(-proc.pid, "SIGKILL");
        } catch {
          // exited since the check
        }
      }
      await new Promise((r) => setTimeout(r, 50));
    }
  }
  fs.rmSync(userDataDir, { recursive: true, force: true });
}

/** Starts headless Chromium on a fresh profile; close() stops it and deletes the profile. */
export async function launchChromiumCdp(binPath) {
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), "integrity-chrome-"));
  const proc = spawn(
    binPath,
    [
      "--headless=new",
      "--no-sandbox",
      "--disable-gpu",
      "--disable-dev-shm-usage",
      "--remote-debugging-port=0",
      `--user-data-dir=${userDataDir}`,
      "about:blank",
    ],
    // Its own process group, so close() can stop every Chromium process together.
    { stdio: ["ignore", "pipe", "pipe"], detached: true },
  );

  let ws;
  try {
    ws = await connectToPage(proc);
  } catch (error) {
    await stopChromium(proc, userDataDir);
    throw error;
  }

  let nextId = 1;
  const pending = new Map();
  const events = [];
  ws.addEventListener("message", (ev) => {
    const msg = JSON.parse(String(ev.data));
    if (msg.id !== undefined && pending.has(msg.id)) {
      const { resolve, reject, timer } = pending.get(msg.id);
      pending.delete(msg.id);
      clearTimeout(timer);
      if (msg.error) reject(new Error(`${msg.error.code}: ${msg.error.message}`));
      else resolve(msg.result);
    } else if (msg.method) {
      events.push(msg);
    }
  });

  // A call that never answers fails the test instead of hanging the run.
  const send = (method, params = {}) => {
    const id = nextId++;
    ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`No DevTools answer to ${method} within 60 seconds`));
      }, 60000);
      pending.set(id, { resolve, reject, timer });
    });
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
    for (const { timer } of pending.values()) clearTimeout(timer);
    pending.clear();
    try {
      ws.close();
    } catch {
      // already closed
    }
    await stopChromium(proc, userDataDir);
  };

  return { send, evaluate, waitFor, events, close };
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
