import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

import { WasmDemoBridge } from "../debugger/wasm-bridge.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";
import { WorkbenchApp } from "../debugger/app.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const WASM_PATH = path.join(
  REPO_ROOT,
  "target/wasm32-unknown-unknown/release/integrity_debugger_wasm.wasm",
);

const MIME_TYPES = {
  ".css": "text/css; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".svg": "image/svg+xml",
  ".wasm": "application/wasm",
};

function createFakeDomFromHtml(html) {
  const ids = [...new Set([...html.matchAll(/id="([^"]+)"/g)].map((m) => m[1]))];

  function createFakeNode(tagName, id = "") {
    const attrs = new Map();
    const listeners = new Map();
    const classSet = new Set();
    let textVal = "";
    const node = {
      tagName: tagName.toUpperCase(),
      id,
      hidden: false,
      disabled: false,
      checked: false,
      value: "",
      open: false,
      style: {},
      dataset: {},
      children: [],
      files: [],
      classList: {
        add(...names) { for (const n of names) classSet.add(n); },
        remove(...names) { for (const n of names) classSet.delete(n); },
        toggle(name, force) {
          const next = force === undefined ? !classSet.has(name) : Boolean(force);
          if (next) classSet.add(name);
          else classSet.delete(name);
          return next;
        },
        contains(name) { return classSet.has(name); },
      },
      set className(v) {
        classSet.clear();
        for (const n of String(v).split(/\s+/).filter(Boolean)) classSet.add(n);
      },
      get className() { return [...classSet].join(" "); },
      set textContent(v) {
        textVal = String(v ?? "");
        node.children = [];
      },
      get textContent() {
        return node.children.length > 0
          ? node.children.map((c) => c.textContent ?? "").join("")
          : textVal;
      },
      setAttribute(k, v) { attrs.set(k, String(v)); },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      appendChild(child) {
        node.children.push(child);
        if (tagName === "select" && child.tagName === "OPTION" && !node.value) {
          node.value = child.value;
        }
        return child;
      },
      replaceChildren(...items) {
        node.children = [];
        for (const item of items) node.appendChild(item);
      },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      async dispatch(type, evt = {}) {
        for (const fn of listeners.get(type) ?? []) {
          await fn({ target: node, preventDefault() {}, ...evt });
        }
      },
      querySelectorAll() { return []; },
      showModal() { node.open = true; },
      close() { node.open = false; },
    };
    return node;
  }

  const byId = new Map();
  for (const id of ids) {
    const tag = id.startsWith("sel-")
      ? "select"
      : id.startsWith("inp-") || id.startsWith("txt-") || id.startsWith("chk-")
        ? "input"
        : "div";
    const node = createFakeNode(tag, id);
    const openTagMatch = html.match(new RegExp(`<[^>]+id="${id}"[^>]*>`));
    if (openTagMatch && /\bhidden\b/.test(openTagMatch[0])) {
      node.hidden = true;
    }
    byId.set(id, node);
  }

  return {
    byId,
    document: {
      getElementById(id) { return byId.get(id) ?? null; },
      createElement(tag) { return createFakeNode(tag); },
      createTextNode(text) { return { nodeType: 3, textContent: String(text), length: String(text).length }; },
      querySelectorAll() { return []; },
    },
  };
}

function createRealWasmPortFactory(bridge) {
  const handler = createWasmWorkerHandler({ bridge });
  return () => {
    const port = {
      terminated: false,
      onmessage: null,
      onerror: null,
      postMessage(msg, transfer = []) {
        if (this.terminated) throw new Error("Worker terminated");
        const cloned = structuredClone(msg);
        for (const buf of transfer) {
          if (buf instanceof ArrayBuffer) {
            structuredClone(buf, { transfer: [buf] });
          }
        }
        const { response, buffers } = handler.handleWithBuffers(cloned);
        const reply =
          buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
        queueMicrotask(() => {
          if (!this.terminated && this.onmessage) {
            this.onmessage({ data: reply });
          }
        });
      },
      terminate() {
        this.terminated = true;
      },
    };
    return port;
  };
}

function findChromiumBinary() {
  if (process.env.CHROMIUM_BIN && fs.existsSync(process.env.CHROMIUM_BIN)) {
    return process.env.CHROMIUM_BIN;
  }

  const cacheDir = path.join(os.homedir(), ".cache", "ms-playwright");
  if (fs.existsSync(cacheDir)) {
    const entries = fs.readdirSync(cacheDir).sort().reverse();
    for (const entry of entries) {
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
  return null;
}

function startStaticServer(rootDir) {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const rawUrl = new URL(req.url ?? "/", "http://127.0.0.1");
      let relPath = decodeURIComponent(rawUrl.pathname);
      if (relPath.endsWith("/")) relPath += "index.html";
      const safeRel = path.normalize(relPath).replace(/^(\.\.(\/|\\|$))+/, "");
      const filePath = path.join(rootDir, safeRel);
      if (!filePath.startsWith(rootDir)) {
        res.writeHead(403);
        res.end("Forbidden");
        return;
      }
      fs.readFile(filePath, (err, buf) => {
        if (err) {
          res.writeHead(err.code === "ENOENT" ? 404 : 500);
          res.end(err.code === "ENOENT" ? "Not found" : String(err.message));
          return;
        }
        const ext = path.extname(filePath).toLowerCase();
        res.writeHead(200, { "Content-Type": MIME_TYPES[ext] ?? "application/octet-stream" });
        res.end(buf);
      });
    });
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      resolve({ server, port: addr.port });
    });
  });
}

async function launchChromiumCdp(binPath, userDataDir) {
  const proc = spawn(
    binPath,
    [
      "--headless=new",
      "--disable-gpu",
      "--no-sandbox",
      "--disable-dev-shm-usage",
      "--remote-debugging-port=0",
      `--user-data-dir=${userDataDir}`,
      "about:blank",
    ],
    { stdio: ["ignore", "pipe", "pipe"] },
  );

  let stderrBuf = "";
  const wsEndpoint = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(new Error(`Timed out waiting for DevTools WebSocket URL; stderr: ${stderrBuf}`));
    }, 10000);

    proc.once("error", (err) => {
      clearTimeout(timer);
      reject(err);
    });
    proc.once("exit", (code, signal) => {
      clearTimeout(timer);
      const err = new Error(`Chromium exited prematurely (code=${code}, signal=${signal}); stderr: ${stderrBuf}`);
      if (/EPERM|EACCES|Operation not permitted|sandbox/i.test(stderrBuf)) {
        err.code = "EPERM";
      }
      reject(err);
    });
    proc.stderr.on("data", (chunk) => {
      stderrBuf += chunk.toString("utf8");
      const m = stderrBuf.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (m) {
        clearTimeout(timer);
        resolve(m[1]);
      }
    });
  });

  const devUrl = new URL(wsEndpoint);
  const targetsRes = await fetch(`http://127.0.0.1:${devUrl.port}/json/list`);
  const targets = await targetsRes.json();
  let pageTarget = targets.find((x) => x.type === "page" && x.webSocketDebuggerUrl);
  if (!pageTarget) {
    const newRes = await fetch(`http://127.0.0.1:${devUrl.port}/json/new?about:blank`, { method: "PUT" });
    pageTarget = await newRes.json();
  }
  assert.ok(pageTarget?.webSocketDebuggerUrl, "Expected a CDP page target WebSocket URL");

  const ws = new WebSocket(pageTarget.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    const t = setTimeout(() => reject(new Error("Timed out connecting CDP WebSocket")), 5000);
    ws.addEventListener("open", () => { clearTimeout(t); resolve(); }, { once: true });
    ws.addEventListener("error", (ev) => { clearTimeout(t); reject(new Error(String(ev.message ?? "WebSocket error"))); }, { once: true });
  });

  let nextId = 1;
  const pending = new Map();
  ws.addEventListener("message", (ev) => {
    const msg = JSON.parse(String(ev.data));
    if (msg.id && pending.has(msg.id)) {
      const { resolve, reject, timer } = pending.get(msg.id);
      pending.delete(msg.id);
      clearTimeout(timer);
      if (msg.error) reject(new Error(`CDP error ${msg.error.code}: ${msg.error.message}`));
      else resolve(msg.result);
    }
  });

  function send(method, params = {}) {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`CDP timeout calling ${method}`));
      }, 10000);
      pending.set(id, { resolve, reject, timer });
      ws.send(JSON.stringify({ id, method, params }));
    });
  }

  async function evaluate(expression) {
    const res = await send("Runtime.evaluate", {
      expression,
      returnByValue: true,
      awaitPromise: true,
    });
    if (res.exceptionDetails) {
      throw new Error(`Page evaluation exception: ${res.exceptionDetails.text} ${JSON.stringify(res.exceptionDetails.exception ?? {})}`);
    }
    return res.result?.value;
  }

  async function waitFor(fnExpr, description, timeoutMs = 10000) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      const val = await evaluate(`(${fnExpr})()`);
      if (val) return val;
      await new Promise((r) => setTimeout(r, 40));
    }
    throw new Error(`Timed out waiting for ${description}`);
  }

  async function close() {
    for (const { timer } of pending.values()) clearTimeout(timer);
    pending.clear();
    try { ws.close(); } catch {}
    if (proc.exitCode === null && proc.signalCode === null) {
      proc.kill("SIGTERM");
      await new Promise((resolve) => {
        const killTimer = setTimeout(() => {
          try { proc.kill("SIGKILL"); } catch {}
          resolve();
        }, 2000);
        proc.once("exit", () => {
          clearTimeout(killTimer);
          resolve();
        });
      });
    }
  }

  return { send, evaluate, waitFor, close };
}

test("all web stylesheets enforce [hidden] { display: none !important; }", () => {
  for (const relPath of [
    "web/debugger/styles.css",
    "web/paste/styles.css",
    "web/index.html",
  ]) {
    const css = fs.readFileSync(path.join(REPO_ROOT, relPath), "utf8");
    assert.match(
      css,
      /\[hidden\]\s*\{\s*display:\s*none\s*!important;\s*\}/,
      `${relPath} must explicitly declare [hidden] { display: none !important; }`,
    );
    const otherDisplayImportants = [...css.matchAll(/([^\n{}]*)\{[^}]*display:[^;]*!important/g)]
      .map((m) => m[1].trim())
      .filter((sel) => sel !== "[hidden]");
    assert.deepEqual(
      otherDisplayImportants,
      [],
      `${relPath} should not use display !important outside [hidden]`,
    );
  }
});

test("WorkbenchApp hides and clears stale refusal card and paged window when switching presets", async () => {
  const html = fs.readFileSync(path.join(REPO_ROOT, "web/debugger/index.html"), "utf8");
  const { byId, document: fakeDoc } = createFakeDomFromHtml(html);
  const wasmBytes = fs.readFileSync(WASM_PATH);
  const wasmSha = crypto.createHash("sha256").update(wasmBytes).digest("hex");
  const bridge = await WasmDemoBridge.instantiate(wasmBytes, {
    buildId: "b".repeat(64),
    artifactSha256: wasmSha,
  });

  const prevDoc = globalThis.document;
  globalThis.__INTEGRITY_DISABLE_AUTOBOOT__ = true;
  globalThis.document = fakeDoc;
  let app = null;
  try {
    app = new WorkbenchApp({
      workerFactory: createRealWasmPortFactory(bridge),
      buildMeta: { build_id: "b".repeat(64), wasm_sha256: wasmSha },
    });
    await app.init();

    const presetById = (id) => {
      const p = app.presets.find((item) => item.id === id);
      assert.ok(p, `Missing preset ${id}`);
      return p;
    };

    // 1. Refused malformed UTF-16LE preset sets deciding card & candidate banner visible
    await app.setActiveSpecimen(presetById("F08").create(), { autoTrigger: true });
    assert.equal(app.latestEvaluationVm.verdictKind, "refuse");
    assert.equal(byId.get("result-deciding-card").hidden, false);
    assert.ok(byId.get("result-deciding-card").textContent.length > 0);

    // 2. Large preset switches source to paged window & preflight fallback
    await app.setActiveSpecimen(presetById("F31").create(), { autoTrigger: true });
    assert.equal(byId.get("source-paged").hidden, false);
    assert.equal(byId.get("source-preview").hidden, true);
    assert.ok(byId.get("paged-items-grid").children.length > 0);

    // 3. Switch to passing continuous preset: refusal card, paged window, and banners must hide & clear
    await app.setActiveSpecimen(presetById("F42").create(), { autoTrigger: true });
    assert.equal(app.latestEvaluationVm.verdictKind, "pass");
    assert.equal(byId.get("result-deciding-card").hidden, true);
    assert.equal(byId.get("result-deciding-card").textContent, "");
    assert.equal(byId.get("result-candidate-banner").hidden, true);
    assert.equal(byId.get("result-candidate-banner").textContent, "");
    assert.equal(byId.get("result-paged-info").hidden, true);
    assert.equal(byId.get("source-paged").hidden, true);
    assert.equal(byId.get("paged-items-grid").children.length, 0);
    assert.equal(byId.get("paged-window-info").textContent, "");
    assert.equal(byId.get("source-preflight-banner").hidden, true);
    assert.equal(byId.get("source-preview").hidden, false);
    assert.equal(byId.get("source-editor-panel").hidden, true);

    // 4. Toggle editor open then closed on continuous preset
    await byId.get("btn-toggle-edit").dispatch("click");
    assert.equal(byId.get("source-editor-panel").hidden, false);
    assert.equal(byId.get("native-editor-box").hidden, true);
    await byId.get("btn-toggle-edit").dispatch("click");
    assert.equal(byId.get("source-editor-panel").hidden, true);
  } finally {
    if (app?.client) app.client.dispose();
    bridge.dispose();
    if (prevDoc === undefined) delete globalThis.document;
    else globalThis.document = prevDoc;
    delete globalThis.__INTEGRITY_DISABLE_AUTOBOOT__;
  }
});

test("real Chromium asserts every [hidden] element has computed display: none across preset and tab switches", async (t) => {
  const binPath = findChromiumBinary();
  if (!binPath) {
    t.skip("No Chromium binary available in Playwright cache or PATH");
    return;
  }

  const tmpSite = fs.mkdtempSync(path.join(REPO_ROOT, "target", "hidden-vis-site-"));
  const tmpProfile = fs.mkdtempSync(path.join(REPO_ROOT, "target", "hidden-vis-chrome-"));
  let serverInfo = null;
  let cdp = null;

  try {
    execFileSync(
      "uv",
      ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", tmpSite],
      { cwd: REPO_ROOT, stdio: "pipe" },
    );
    try {
      serverInfo = await startStaticServer(tmpSite);
      cdp = await launchChromiumCdp(binPath, tmpProfile);
    } catch (err) {
      if (["EPERM", "EACCES", "ENOENT"].includes(err.code)) {
        t.skip(`Headless Chromium unavailable in current environment (${err.code}: ${err.message})`);
        return;
      }
      throw err;
    }

    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${serverInfo.port}/text-policy/` });

    await cdp.waitFor(
      `() => {
        const opt = document.querySelector('#sel-preset option');
        const worker = document.getElementById('worker-status-badge')?.textContent || '';
        const verdict = document.getElementById('verdict-badge')?.textContent || '';
        return Boolean(opt && worker.includes('epoch') && !/initializing|pending|running/i.test(worker) && !/pending/i.test(verdict));
      }`,
      "initial /text-policy/ evaluation",
    );

    const assertAllHiddenComputedNone = async (label) => {
      const bad = await cdp.evaluate(
        `Array.from(document.querySelectorAll('[hidden]'))
          .map((el) => ({ id: el.id || null, tag: el.tagName.toLowerCase(), className: el.className || '', display: getComputedStyle(el).display }))
          .filter((item) => item.display !== 'none')`,
      );
      assert.deepEqual(bad, [], `Found visible [hidden] elements during ${label}: ${JSON.stringify(bad)}`);
    };

    const selectPreset = async (presetId, readyExpr) => {
      await cdp.evaluate(`(() => {
        const sel = document.getElementById('sel-preset');
        sel.value = ${JSON.stringify(presetId)};
        sel.dispatchEvent(new Event('change', { bubbles: true }));
      })()`);
      await cdp.waitFor(
        `() => {
          const meta = document.getElementById('source-meta-line')?.textContent || '';
          const worker = document.getElementById('worker-status-badge')?.textContent || '';
          return meta.startsWith(${JSON.stringify(`spec-${presetId}@`)}) && worker.includes('(ready)') && (${readyExpr});
        }`,
        `preset ${presetId}`,
      );
      await assertAllHiddenComputedNone(`preset ${presetId}`);
    };

    await assertAllHiddenComputedNone("initial load");

    // Refused malformed UTF-16LE preset shows deciding card
    await selectPreset(
      "F08",
      "getComputedStyle(document.getElementById('result-deciding-card')).display !== 'none'",
    );

    // Malformed UTF-8 preset also refuses cleanly with no leaked hidden nodes
    await selectPreset(
      "EX-BAD-UTF8",
      "document.getElementById('verdict-badge').textContent.includes('Refuse')",
    );

    // Large preset shows bounded paged source
    await selectPreset(
      "F31",
      "getComputedStyle(document.getElementById('source-paged')).display !== 'none' && getComputedStyle(document.getElementById('source-preview')).display === 'none'",
    );

    // Passing continuous preset hides deciding card & paged source in real layout
    await selectPreset(
      "F42",
      "document.getElementById('verdict-badge').textContent.includes('Pass') && document.getElementById('result-deciding-card').hidden === true",
    );

    // Toggle editor open and back closed on F42 (non-native-utf16 checks native-editor-box stays hidden)
    await cdp.evaluate("document.getElementById('btn-toggle-edit').click()");
    await cdp.waitFor(
      "() => getComputedStyle(document.getElementById('source-editor-panel')).display !== 'none'",
      "editor panel open",
    );
    await assertAllHiddenComputedNone("editor open");

    await cdp.evaluate("document.getElementById('btn-toggle-edit').click()");
    await cdp.waitFor(
      "() => document.getElementById('source-editor-panel').hidden === true && getComputedStyle(document.getElementById('source-editor-panel')).display === 'none'",
      "editor panel closed",
    );
    await assertAllHiddenComputedNone("editor closed");

    const f42States = await cdp.evaluate(`({
      decidingHidden: document.getElementById('result-deciding-card').hidden,
      decidingDisplay: getComputedStyle(document.getElementById('result-deciding-card')).display,
      pagedHidden: document.getElementById('source-paged').hidden,
      pagedDisplay: getComputedStyle(document.getElementById('source-paged')).display,
      editorHidden: document.getElementById('source-editor-panel').hidden,
      editorDisplay: getComputedStyle(document.getElementById('source-editor-panel')).display,
      previewDisplay: getComputedStyle(document.getElementById('source-preview')).display,
    })`);
    assert.deepEqual(f42States, {
      decidingHidden: true,
      decidingDisplay: "none",
      pagedHidden: true,
      pagedDisplay: "none",
      editorHidden: true,
      editorDisplay: "none",
      previewDisplay: "block",
    });

    // Also verify /paste/ tabs hide inactive panels cleanly
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${serverInfo.port}/paste/` });
    await cdp.waitFor(
      "() => Boolean(document.getElementById('sel-matrix')?.options?.length > 0 && document.getElementById('summary-status-badge')?.textContent && !document.getElementById('summary-status-badge').textContent.includes('Loading'))",
      "/paste/ summary load",
    );
    await assertAllHiddenComputedNone("/paste/ initial");
    for (const tabId of ["tab-editline", "tab-terminals", "tab-reports", "tab-conformance"]) {
      await cdp.evaluate(`document.getElementById(${JSON.stringify(tabId)}).click()`);
      await assertAllHiddenComputedNone(`/paste/ ${tabId}`);
    }
  } finally {
    if (cdp) await cdp.close();
    if (serverInfo?.server) await new Promise((r) => serverInfo.server.close(r));
    fs.rmSync(tmpProfile, { recursive: true, force: true });
    fs.rmSync(tmpSite, { recursive: true, force: true });
  }
});
