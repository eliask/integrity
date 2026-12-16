import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

import {
  buildBeforeSegments,
  presentFieldProfile,
} from "../debugger/present.mjs";
import { buildSourceMap } from "../debugger/source-map.mjs";
import {
  createInitialState,
  deriveFirstScreenViewModel,
  reduce,
} from "../debugger/state.mjs";
import { createSpecimen } from "../shared/specimen.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");

const MIME_TYPES = {
  ".css": "text/css; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".mjs": "application/javascript; charset=utf-8",
  ".svg": "image/svg+xml",
  ".wasm": "application/wasm",
};

const BANNED_UI_PATTERNS = [
  { label: "worker", re: /\bworker\b/i },
  { label: "epoch", re: /\bepoch\b/i },
  { label: "snapshot", re: /\bsnapshot\b/i },
  { label: "run-", re: /\brun-\d+/i },
  { label: "LRU", re: /\bLRU\b/ },
  { label: "sha256", re: /\bsha256\b/i },
  { label: "preflight", re: /\bpreflight\b/i },
  { label: "(absent)", re: /\(absent\)/i },
  { label: "@1", re: /@\d+\b/ },
  { label: "p=", re: /\bp=\d+/i },
  { label: "spec-", re: /\bspec-[A-Z0-9-]+/ },
  { label: "raw-only", re: /\braw-only\b/i },
  { label: "(formal)", re: /\(formal\)/i },
  { label: "field: null", re: /\bfield:\s*null\b/i },
  { label: "isGlyphTrack", re: /\bisGlyphTrack\b/ },
];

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
  const events = [];
  ws.addEventListener("message", (ev) => {
    const msg = JSON.parse(String(ev.data));
    if (msg.id && pending.has(msg.id)) {
      const { resolve, reject, timer } = pending.get(msg.id);
      pending.delete(msg.id);
      clearTimeout(timer);
      if (msg.error) reject(new Error(`CDP error ${msg.error.code}: ${msg.error.message}`));
      else resolve(msg.result);
    } else if (msg.method) {
      events.push(msg);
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

  return { send, evaluate, waitFor, events, close };
}

test("Increment A stylesheets enforce [hidden] { display: none !important; }", () => {
  for (const relPath of [
    "web/debugger/styles.css",
    "web/index.html",
  ]) {
    const css = fs.readFileSync(path.join(REPO_ROOT, relPath), "utf8");
    assert.match(
      css,
      /\[hidden\][\s\S]{0,60}\{\s*display:\s*none\s*!important;\s*\}/,
      `${relPath} must explicitly declare [hidden] { display: none !important; }`,
    );
  }
});

test("Increment A state reducer ignores stale evalSeq, toggles selection cleanly, and derives plain presentation", () => {
  const bytes = new TextEncoder().encode("note\u{200B}book");
  const spec = createSpecimen({ kind: "bytes", data: bytes, origin: "preset" });
  const sourceMap = buildSourceMap(spec);
  assert.equal(sourceMap.nativeToDisplayOffset(4), 4);
  assert.equal(sourceMap.nativeToDisplayOffset(7), 5);

  const segments = buildBeforeSegments(sourceMap, [{ nativeStart: 4, nativeEnd: 7 }]);
  assert.deepEqual(
    segments.map((s) => (s.kind === "token" ? `[${s.token}]` : s.text)),
    ["note", "[ZWSP]", "book"],
  );

  assert.equal(presentFieldProfile("prose@1").name, "Multiline prose");

  let st = createInitialState();
  st = reduce(st, { type: "BOOTSTRAP_READY", editionId: "u18.0.0-e18.0-cldr49-r1" });
  assert.equal(st.unicodeVersion, "18.0.0");

  st = reduce(st, {
    type: "EVAL_STARTED",
    evalSeq: 2,
    example: { id: "zwsp-inside-word", title: "Example: Zero-width space inside a word", text: "note\u{200B}book" },
    specimen: spec,
  });
  assert.equal(st.phase, "checking");

  // Delayed old evalSeq must be ignored cleanly
  const ignored = reduce(st, {
    type: "EVAL_SETTLED",
    evalSeq: 1,
    acceptedText: "stale",
    evaluationVm: { verdictKind: "pass" },
  });
  assert.equal(ignored, st);
  assert.equal(ignored.phase, "checking");

  const settled = reduce(st, {
    type: "EVAL_SETTLED",
    evalSeq: 2,
    acceptedText: "notebook",
    evaluationVm: { verdictKind: "pass", frame: { ledgers: [] } },
  });
  assert.equal(settled.phase, "ready");
  const vm = deriveFirstScreenViewModel(settled);
  assert.equal(vm.decision.heading, "Accepted unchanged");

  const selected = reduce(settled, { type: "SELECT_MARKER", markerId: "m0" });
  assert.equal(selected.selectedMarkerId, "m0");
  const deselected = reduce(selected, { type: "SELECT_MARKER", markerId: "m0" });
  assert.equal(deselected.selectedMarkerId, null);
});

test("Increment A renders live WASM ZWSP example, marker overlay, repair diff, and rule row cleanly across 1900x1850, 1280x800, and 390x844 in real Chromium", async (t) => {
  const binPath = findChromiumBinary();
  if (!binPath) {
    t.skip("No Chromium binary available in Playwright cache or PATH");
    return;
  }

  const tmpSite = fs.mkdtempSync(path.join(REPO_ROOT, "target", "inc-a-site-"));
  const tmpProfile = fs.mkdtempSync(path.join(REPO_ROOT, "target", "inc-a-chrome-"));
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
    await cdp.send("Network.enable");

    const networkFailures = [];
    const originPrefix = `http://127.0.0.1:${serverInfo.port}/`;
    const wsRef = cdp;
    await cdp.send("Page.navigate", { url: `${originPrefix}text-policy/` });

    await cdp.waitFor(
      `() => {
        const res = document.querySelector('[data-part="decision"]')?.textContent || '';
        const marker = document.querySelector('.itd-text-marker');
        return res.includes('Accepted with 1 repair') && Boolean(marker);
      }`,
      "Increment A settled evaluation and visible overlay marker",
    );

    const shotsDir = process.env.INCREMENT_A_SHOTS_DIR
      ? path.resolve(REPO_ROOT, process.env.INCREMENT_A_SHOTS_DIR)
      : null;
    if (shotsDir) {
      fs.mkdirSync(shotsDir, { recursive: true });
    }

    for (const vp of [
      { width: 1900, height: 1850, mobile: false },
      { width: 1280, height: 800, mobile: false },
      { width: 390, height: 844, mobile: true },
    ]) {
      await cdp.send("Emulation.setDeviceMetricsOverride", {
        width: vp.width,
        height: vp.height,
        deviceScaleFactor: 1,
        mobile: vp.mobile,
      });
      // Give ResizeObserver + layout one animation frame to reposition overlay marker
      await cdp.evaluate(
        "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))",
      );

      const snapshot = await cdp.evaluate(`(() => {
        const inputEl = document.querySelector('[data-role="text-input"]');
        const mirror = document.querySelector('[data-role="text-mirror"]');
        const stage = document.querySelector('[data-role="text-stage"]');
        const marker = document.querySelector('.itd-text-marker');
        const pin = document.querySelector('.itd-text-marker-line');
        const markedList = document.querySelector('[data-role="marked-list"]');
        const reveal = document.querySelector('[data-role="active-line-reveal"]');
        const ruleSelect = document.querySelector('.itd-rule-action-select');
        const result = document.querySelector('[data-part="decision"]');
        const stored = document.querySelector('[data-role="stored-text"]');
        const policyHead = document.querySelector('[data-part="policy-head"]');
        const mainRegion = document.querySelector('.itd-main-surface');
        const policyRules = document.querySelector('[data-part="policy-rules"]');
        const detail = document.querySelector('[data-part="character-detail"]');
        const hiddenNonNone = Array.from(document.querySelectorAll('[hidden]'))
          .map((el) => ({ id: el.getAttribute('data-role') || el.className, display: getComputedStyle(el).display }))
          .filter((x) => x.display !== 'none');

        const stageRect = stage.getBoundingClientRect();
        const markerRect = marker.getBoundingClientRect();
        const pinRect = pin.getBoundingClientRect();
        const mr = document.createRange();
        mr.selectNodeContents(mirror.firstChild);
        const srcRect = mr.getBoundingClientRect();

        const clippedControls = Array.from(document.querySelectorAll('a, button, select, textarea, .itd-part'))
          .filter((el) => getComputedStyle(el).display !== 'none' && !el.closest('[hidden]'))
          .map((el) => ({ id: el.getAttribute('data-role') || el.className, right: el.getBoundingClientRect().right, left: el.getBoundingClientRect().left }))
          .filter((r) => r.left < 0 || r.right > document.documentElement.clientWidth + 1);

        const attrStrings = Array.from(document.querySelectorAll('[aria-label], [title]'))
          .flatMap((el) => [el.getAttribute('aria-label'), el.getAttribute('title')])
          .filter(Boolean);

        // The policy string is text for text-inspect, so it names versioned IDs by design.
        const policyString = document.querySelector('[data-role="policy-string"]')?.textContent ?? '';
        return {
          textContent: inputEl.value,
          childNodeCount: mirror.childNodes.length,
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
          markerLabel: marker.getAttribute('aria-label'),
          markerText: marker.textContent,
          markerRect: { left: markerRect.left, right: markerRect.right, width: markerRect.width, height: markerRect.height },
          stageRect: { left: stageRect.left, right: stageRect.right, width: stageRect.width },
          pinLeft: pinRect.left,
          srcRange: { left: srcRect.left, right: srcRect.right },
          markedText: markedList.textContent,
          revealText: reveal.textContent,
          markedTop: markedList.getBoundingClientRect().top,
          stageTop: stageRect.top,
          resultText: result.textContent,
          storedText: stored?.textContent ?? null,
          policyHeadText: policyHead.textContent,
          policyRulesText: policyRules.textContent,
          ruleActionVal: ruleSelect?.value ?? null,
          ruleActionLabel: ruleSelect?.selectedOptions?.[0]?.textContent ?? null,
          detailHidden: detail.hidden,
          hiddenNonNone,
          clippedControls,
          visibleText: document.body.innerText.replaceAll(policyString, ''),
          attrStrings,
          rects: {
            policyHeadBottom: policyHead.getBoundingClientRect().bottom,
            mainTop: mainRegion.getBoundingClientRect().top,
            resultBottom: result.getBoundingClientRect().bottom,
            policyRulesTop: policyRules.getBoundingClientRect().top,
          },
        };
      })()`);

      assert.equal(snapshot.textContent, "note\u{200B}book");
      assert.equal(snapshot.childNodeCount, 1, "Source text must remain one unbroken TextNode");
      assert.equal(snapshot.scrollWidth <= snapshot.innerWidth, true, `Horizontal overflow at ${vp.width}x${vp.height}`);
      assert.deepEqual(snapshot.clippedControls, [], `Clipped controls at ${vp.width}x${vp.height}`);
      assert.deepEqual(snapshot.hiddenNonNone, [], `Visible [hidden] node at ${vp.width}x${vp.height}`);
      assert.equal(snapshot.detailHidden, true);

      assert.match(snapshot.markerLabel, /zero-width space/i);
      assert.ok(snapshot.markerRect.width >= 14 && snapshot.markerRect.height >= 20);
      assert.ok(snapshot.markerRect.left >= snapshot.stageRect.left - 1);
      assert.ok(snapshot.markerRect.right <= snapshot.stageRect.right + 1);
      assert.ok(snapshot.pinLeft > snapshot.srcRange.left && snapshot.pinLeft < snapshot.srcRange.right);
      assert.ok(snapshot.markedTop <= snapshot.stageTop, "Marked summary sits above text");
      assert.match(snapshot.markedText, /1 marked:/);
      assert.match(snapshot.revealText, /ZWSP/);

      assert.match(snapshot.resultText, /Accepted with 1 repair/);
      assert.match(snapshot.resultText, /Between|between/i);
      assert.match(snapshot.resultText, /ZWSP/);
      assert.equal(snapshot.storedText, "notebook");
      assert.match(snapshot.resultText, /Copy accepted text/);

      assert.match(snapshot.policyHeadText, /Multiline prose/);
      assert.match(snapshot.policyRulesText, /Hidden paste characters/);
      assert.equal(snapshot.ruleActionVal, "repair");
      assert.equal(snapshot.ruleActionLabel, "Repair");
      assert.match(snapshot.policyRulesText, /Repair removes them\./);
      assert.match(snapshot.policyRulesText, /Repairs this text in 1 place\./);

      if (vp.mobile) {
        assert.ok(
          snapshot.rects.policyHeadBottom <= snapshot.rects.mainTop + 2,
          "On 390px mobile, Field policy should sit above text surface",
        );
        assert.ok(
          snapshot.rects.resultBottom <= snapshot.rects.policyRulesTop + 2,
          "On 390px mobile, Affects this text should sit below result",
        );
      }

      const corpus = [snapshot.visibleText, ...snapshot.attrStrings].join("\n");
      for (const pat of BANNED_UI_PATTERNS) {
        assert.doesNotMatch(corpus, pat.re, `Banned internal token "${pat.label}" leaked into UI`);
      }

      if (shotsDir) {
        const shot = await cdp.send("Page.captureScreenshot", { format: "png" });
        fs.writeFileSync(
          path.join(shotsDir, `increment-a-${vp.width}x${vp.height}.png`),
          Buffer.from(shot.data, "base64"),
        );
      }
    }

    // Verify clicking the marker opens character detail inline below text surface, then closes cleanly
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 1280,
      height: 800,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await cdp.evaluate("document.querySelector('.itd-text-marker').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === false",
      "character detail expansion",
    );
    const detailCheck = await cdp.evaluate(`(() => {
      const detail = document.querySelector('[data-part="character-detail"]');
      const rect = detail.getBoundingClientRect();
      return {
        text: detail.textContent,
        display: getComputedStyle(detail).display,
        inViewport: rect.top >= 0 && rect.bottom <= window.innerHeight + 200,
        hiddenNonNone: Array.from(document.querySelectorAll('[hidden]')).filter((el) => getComputedStyle(el).display !== 'none').length,
      };
    })()`);
    assert.notEqual(detailCheck.display, "none");
    assert.match(detailCheck.text, /U\+200B/);
    assert.match(detailCheck.text, /E2 80 8B/);
    assert.match(detailCheck.text, /U\+0065/);
    assert.match(detailCheck.text, /U\+0062/);
    assert.equal(detailCheck.hiddenNonNone, 0);

    // Click again to close
    await cdp.evaluate("document.querySelector('.itd-marked-item-btn').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === true && getComputedStyle(document.querySelector('[data-part=\"character-detail\"]')).display === 'none'",
      "character detail collapse",
    );

    // Verify zero failed/external network requests and zero uncaught page errors or console.error
    for (const ev of wsRef.events) {
      if (ev.method === "Runtime.exceptionThrown") {
        assert.fail(`Uncaught exception in page: ${JSON.stringify(ev.params)}`);
      }
      if (ev.method === "Runtime.consoleAPICalled" && ev.params?.type === "error") {
        assert.fail(`console.error in page: ${JSON.stringify(ev.params.args)}`);
      }
      if (ev.method === "Network.requestWillBeSent") {
        const reqUrl = ev.params?.request?.url ?? "";
        if (reqUrl && !reqUrl.startsWith(originPrefix) && !reqUrl.startsWith("data:") && !reqUrl.startsWith("blob:")) {
          assert.fail(`External request forbidden: ${reqUrl}`);
        }
      }
      if (ev.method === "Network.loadingFailed") {
        networkFailures.push(ev.params);
      }
      if (ev.method === "Network.responseReceived" && ev.params?.response?.status >= 400) {
        networkFailures.push(ev.params.response);
      }
    }
    assert.deepEqual(networkFailures, []);
  } finally {
    if (cdp) await cdp.close();
    if (serverInfo?.server) await new Promise((r) => serverInfo.server.close(r));
    fs.rmSync(tmpProfile, { recursive: true, force: true });
    fs.rmSync(tmpSite, { recursive: true, force: true });
  }
});
