import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

import {
  buildCompactContextLine,
  buildLogicalLineSegments,
  formatPolicyDifference,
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

const EXAMPLE_IDS = [
  "zwsp-inside-word",
  "hidden-control-copied",
  "bidi-override-filename",
  "decomposed-accent",
  "dense-pasted-excerpt",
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
    proc.once("error", (err) => { clearTimeout(timer); reject(err); });
    proc.once("exit", (code, signal) => {
      clearTimeout(timer);
      const err = new Error(`Chromium exited prematurely (code=${code}, signal=${signal}); stderr: ${stderrBuf}`);
      if (/EPERM|EACCES|Operation not permitted|sandbox/i.test(stderrBuf)) err.code = "EPERM";
      reject(err);
    });
    proc.stderr.on("data", (chunk) => {
      stderrBuf += chunk.toString("utf8");
      const m = stderrBuf.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (m) { clearTimeout(timer); resolve(m[1]); }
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
  assert.ok(pageTarget?.webSocketDebuggerUrl);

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

test("Increment B pure state reducer, policy diff, logical line segments, and compact context", () => {
  const bytes = new TextEncoder().encode("note\u{200B}book");
  const spec = createSpecimen({ kind: "bytes", data: bytes, origin: "preset" });
  const sourceMap = buildSourceMap(spec);
  assert.equal(sourceMap.lines.length, 1);
  const ctx = buildCompactContextLine(
    sourceMap,
    4,
    7,
    { span: { start: 3, end: 4 }, token: { code_point: 101 } },
    { span: { start: 7, end: 8 }, token: { code_point: 98 } },
  );
  assert.equal(ctx, 'Between e and b of "note|book".');

  const f01Bytes = new TextEncoder().encode("\u{202E}txt.exe");
  const f01Map = buildSourceMap(createSpecimen({ kind: "bytes", data: f01Bytes, origin: "preset" }));
  const logicalSegs = buildLogicalLineSegments(f01Map, f01Map.lines[0], [
    {
      id: "m0",
      kind: "refuse",
      nativeStart: 0,
      nativeEnd: 3,
      token: "RLO",
      label: "Right-to-left override",
      codePointHex: "U+202E",
    },
  ]);
  assert.deepEqual(
    logicalSegs.map((s) => (s.kind === "token" ? `[${s.token}]` : s.text)),
    ["[RLO]", "txt.exe"],
  );

  const bidiCatalogue = {
    rules: { "bidi-controls@1": { title: "Direction controls", supportsRepair: false } },
  };
  assert.equal(
    formatPolicyDifference("prose@1", { "bidi-controls@1": "off" }, null, bidiCatalogue),
    "Multiline prose, plus Direction controls set to Permit",
  );

  let st = createInitialState();
  st = reduce(st, {
    type: "BOOTSTRAP_READY",
    editionId: "u18.0.0-e18.0-cldr49-r1",
    baseFieldId: "prose@1",
    baseRules: { "bidi-controls@1": "reject", "invisibles@1": "reject" },
    catalogueRules: { "bidi-controls@1": { supportsRepair: false } },
  });
  st = reduce(st, {
    type: "EVAL_STARTED",
    evalSeq: 2,
    example: { id: "bidi-override-filename", title: "F01" },
    specimen: createSpecimen({ kind: "bytes", data: f01Bytes, origin: "preset" }),
  });
  st = reduce(st, { type: "POLICY_RULE_CHANGED", evalSeq: 3, ruleId: "bidi-controls@1", nextAction: "off" });
  assert.equal(st.phase, "checking");
  assert.equal(st.ruleOverrides["bidi-controls@1"], "off");

  // Delayed old evalSeq and altProbe must be dropped
  st = reduce(st, { type: "EVAL_SETTLED", evalSeq: 2, evaluationVm: { verdictKind: "pass" } });
  assert.equal(st.phase, "checking");
  st = reduce(st, { type: "ALT_PROBE_SETTLED", evalSeq: 2, probe: { decidingRuleId: "bidi-controls@1", verdictKind: "pass" } });
  assert.equal(st.alternativeProbe, null);

  st = reduce(st, { type: "SET_ACTIVE_LINE", lineIndex: 2 });
  assert.equal(st.activeLineIndex, 2);

  st = reduce(st, { type: "POLICY_RESET", evalSeq: 4 });
  assert.deepEqual(st.ruleOverrides, {});
  assert.equal(st.phase, "checking");
});

test("Increment B full Chromium suite: F01 overlapping rules & live toggle, control refusal, dense 4-line 8-marker non-overlap + active-line move, and 25-pair history independence", async (t) => {
  const binPath = findChromiumBinary();
  if (!binPath) {
    t.skip("No Chromium binary available in Playwright cache or PATH");
    return;
  }

  const tmpSite = fs.mkdtempSync(path.join(REPO_ROOT, "target", "inc-b-site-"));
  const tmpProfile = fs.mkdtempSync(path.join(REPO_ROOT, "target", "inc-b-chrome-"));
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

    const originPrefix = `http://127.0.0.1:${serverInfo.port}/`;
    const shotsDir = process.env.INCREMENT_B_SHOTS_DIR
      ? path.resolve(REPO_ROOT, process.env.INCREMENT_B_SHOTS_DIR)
      : null;
    if (shotsDir) fs.mkdirSync(shotsDir, { recursive: true });

    const capture = async (name) => {
      if (!shotsDir) return;
      const shot = await cdp.send("Page.captureScreenshot", { format: "png" });
      fs.writeFileSync(path.join(shotsDir, `${name}.png`), Buffer.from(shot.data, "base64"));
    };

    const setViewport = async (width, height) => {
      await cdp.send("Emulation.setDeviceMetricsOverride", {
        width,
        height,
        deviceScaleFactor: 1,
        mobile: width < 600,
      });
      await cdp.evaluate("new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
    };

    const checkInvariantsAtViewport = async (label) => {
      const info = await cdp.evaluate(`(() => {
        const hiddenNonNone = Array.from(document.querySelectorAll('[hidden]'))
          .map((el) => ({ id: el.getAttribute('data-role') || el.className, display: getComputedStyle(el).display }))
          .filter((x) => x.display !== 'none');
        const clipped = Array.from(document.querySelectorAll('a, button, select, textarea, .itd-part'))
          .filter((el) => getComputedStyle(el).display !== 'none' && !el.closest('[hidden]'))
          .map((el) => ({ id: el.getAttribute('data-role') || el.className, left: el.getBoundingClientRect().left, right: el.getBoundingClientRect().right }))
          .filter((r) => r.left < -1 || r.right > document.documentElement.clientWidth + 1);
        // The policy string is text for text-inspect, so it names versioned IDs by design.
        const policyString = document.querySelector('[data-role="policy-string"]')?.textContent ?? '';
        const attrStrings = Array.from(document.querySelectorAll('[aria-label], [title]'))
          .flatMap((el) => [el.getAttribute('aria-label'), el.getAttribute('title')])
          .filter(Boolean);
        return {
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
          hiddenNonNone,
          clipped,
          corpus: [document.body.innerText.replaceAll(policyString, ''), ...attrStrings].join('\\n'),
        };
      })()`);
      assert.equal(info.scrollWidth <= info.innerWidth, true, `Horizontal overflow at ${label}`);
      assert.deepEqual(info.clipped, [], `Clipped elements at ${label}: ${JSON.stringify(info.clipped)}`);
      assert.deepEqual(info.hiddenNonNone, [], `Visible [hidden] nodes at ${label}`);
      for (const pat of BANNED_UI_PATTERNS) {
        assert.doesNotMatch(info.corpus, pat.re, `Banned token "${pat.label}" at ${label}`);
      }
    };

    const selectExampleAndWait = async (exampleId, readyCheck) => {
      await cdp.evaluate(`(() => {
        const sel = document.querySelector('[data-role="example-select"]');
        sel.value = ${JSON.stringify(exampleId)};
        sel.dispatchEvent(new Event('change', { bubbles: true }));
      })()`);
      await cdp.waitFor(readyCheck, `example ${exampleId}`);
      await cdp.evaluate("new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
    };

    // Baseline fresh-load DOM snapshots for all 5 examples (used for exhaustive 25-pair check)
    const freshSnapshots = new Map();
    const captureNormalizedDom = () => cdp.evaluate(`({
      example: document.querySelector('[data-role="example-select"]').value,
      marked: document.querySelector('[data-role="marked-list"]').textContent,
      reveal: document.querySelector('[data-role="active-line-reveal"]').textContent,
      detailHidden: document.querySelector('[data-part="character-detail"]').hidden,
      result: document.querySelector('[data-part="decision"]').textContent,
      policyHead: document.querySelector('[data-part="policy-head"]').textContent,
      policyRules: Array.from(document.querySelectorAll('[data-role="policy-rules-body"] .itd-rule-row')).map((r) => ({
        title: r.querySelector('.itd-rule-title')?.textContent,
        action: r.querySelector('.itd-rule-action-select')?.value,
        effect: r.querySelector('.itd-rule-effect')?.textContent,
      })),
    })`);

    const readyCheckFor = (id) =>
      id === "zwsp-inside-word" || id === "decomposed-accent"
        ? "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair')"
        : "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused') && document.querySelector('.itd-result-alternative') !== null";

    for (const id of EXAMPLE_IDS) {
      await cdp.send("Page.navigate", { url: `${originPrefix}text-policy/` });
      await setViewport(1280, 800);
      await cdp.waitFor(
        "() => document.querySelectorAll('[data-role=\"example-select\"] option:not([disabled])').length >= 5 && document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair')",
        `fresh boot before ${id}`,
      );
      if (id !== EXAMPLE_IDS[0]) {
        await selectExampleAndWait(id, readyCheckFor(id));
      }
      freshSnapshots.set(id, await captureNormalizedDom());
    }

    // --- Walk all 25 ordered pairs (5x5) in a single browser session ---
    for (const fromId of EXAMPLE_IDS) {
      for (const toId of EXAMPLE_IDS) {
        await selectExampleAndWait(fromId, readyCheckFor(fromId));
        await selectExampleAndWait(toId, readyCheckFor(toId));
        assert.deepEqual(
          await captureNormalizedDom(),
          freshSnapshots.get(toId),
          `History leak transitioning ${fromId} -> ${toId}`,
        );
      }
    }

    // --- 1. F01 overlapping rules & live toggle ---
    await setViewport(1280, 800);
    await selectExampleAndWait(
      "bidi-override-filename",
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused') && document.querySelector('.itd-result-alternative') !== null",
    );
    await checkInvariantsAtViewport("F01 1280x800");
    const f01State = await cdp.evaluate(`({
      result: document.querySelector('[data-part="decision"]').textContent,
      reveal: document.querySelector('[data-role="active-line-reveal"]').textContent,
      hasStored: Boolean(document.querySelector('[data-role="stored-text"]')),
      hasCopy: Boolean(document.querySelector('[data-role="copy-accepted"]')),
      markerClass: document.querySelector('.itd-text-marker')?.className ?? '',
    })`);
    assert.match(f01State.result, /Two rules refuse this character: Direction controls and Invisible characters\./);
    assert.match(f01State.result, /Stored as "txt\.exe", but most viewers display it as "exe\.txt"\./);
    assert.doesNotMatch(f01State.result, /override enabled/i);
    assert.match(f01State.result, /Permitting Direction controls alone still leaves this text refused by Invisible characters\./);
    assert.equal(f01State.hasStored, false);
    assert.equal(f01State.hasCopy, false);
    assert.match(f01State.markerClass, /is-refuse/);
    assert.match(f01State.reveal, /RLOtxt\.exe/);
    await capture("increment-b-f01-1280x800");

    await setViewport(1900, 1850);
    await checkInvariantsAtViewport("F01 1900x1850");
    await capture("increment-b-f01-1900x1850");

    await setViewport(390, 844);
    await checkInvariantsAtViewport("F01 390x844");
    await capture("increment-b-f01-390x844");

    // Live toggle Direction controls -> off on F01 at 1280x800
    await setViewport(1280, 800);
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="bidi-controls@1"]');
      sel.value = 'off';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Permitting Invisible characters would accept this text unchanged.')",
      "F01 live refusal shift to Invisible characters",
    );
    // Permit does not override other rules: the card names what still refuses the override.
    await cdp.waitFor(
      "() => document.querySelector('[data-rule-row=\"bidi-controls@1\"] .itd-rule-effect')?.textContent === 'Permitted by this rule; refused by Invisible characters.'",
      "F01 permitted Direction controls names Invisible characters",
    );
    const f01BidiOff = await captureNormalizedDom();
    assert.match(f01BidiOff.policyHead, /Multiline prose, plus Direction controls set to Permit/);
    assert.deepEqual(
      f01BidiOff.policyRules.map((r) => `${r.title}:${r.action}`),
      ["Invisible characters:reject", "Direction controls:off"],
    );
    await checkInvariantsAtViewport("F01 bidi-off 1280x800");
    await capture("increment-b-f01-bidi-off-1280x800");

    // Switch back to ZWSP with Direction controls still off: zero F01 refusal trace!
    await selectExampleAndWait(
      "zwsp-inside-word",
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair')",
    );
    const zwspAfterF01 = await captureNormalizedDom();
    assert.doesNotMatch(zwspAfterF01.result, /Refused|Direction controls|Invisible characters/);
    assert.match(zwspAfterF01.policyHead, /Multiline prose, plus Direction controls set to Permit/);

    // Reset policy cleanly
    await cdp.evaluate("document.querySelector('[data-role=\"reset-policy\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-role=\"reset-policy\"]') && document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair')",
      "policy reset",
    );

    // --- 2. Hidden control (U+0003) & live toggle ---
    await selectExampleAndWait(
      "hidden-control-copied",
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Permitting Control characters would accept this text unchanged.')",
    );
    await checkInvariantsAtViewport("Ctrl 1280x800");
    await capture("increment-b-ctrl-1280x800");

    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="controls-except-lf@1"]');
      sel.value = 'off';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "Control characters off -> Accepted unchanged",
    );
    await cdp.evaluate("document.querySelector('[data-role=\"reset-policy\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused')",
      "reset after control toggle",
    );

    // --- 3. Dense 4-line example (8 marked items, non-overlap, grouped list, active-line switch, result stays in viewport) ---
    await selectExampleAndWait(
      "dense-pasted-excerpt",
      "() => document.querySelectorAll('.itd-text-marker').length === 7 && document.querySelector('.itd-result-alternative') !== null",
    );

    for (const [w, h] of [[1900, 1850], [1280, 800], [390, 844]]) {
      await setViewport(w, h);
      await checkInvariantsAtViewport(`Dense ${w}x${h}`);
      const denseGeom = await cdp.evaluate(`(() => {
        const pins = Array.from(document.querySelectorAll('.itd-text-marker')).map((el) => {
          const r = el.getBoundingClientRect();
          return { id: el.getAttribute('data-marker-id'), label: el.getAttribute('aria-label'), left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height };
        });
        const overlaps = [];
        for (let i = 0; i < pins.length; i += 1) {
          for (let j = i + 1; j < pins.length; j += 1) {
            const a = pins[i], b = pins[j];
            const horiz = a.left < b.right && b.left < a.right;
            const vert = a.top < b.bottom && b.top < a.bottom;
            if (horiz && vert) overlaps.push([a.id, b.id]);
          }
        }
        const boundaryCounts = Array.from(document.querySelectorAll('.itd-text-marker')).map(
          (el) => Number(el.getAttribute('data-boundary-count') || '1'),
        );
        const countPipTexts = Array.from(document.querySelectorAll('.itd-text-marker-pip.is-count')).map(
          (el) => el.textContent,
        );
        return {
          pinCount: pins.length,
          totalBoundaryCount: boundaryCounts.reduce((a, b) => a + b, 0),
          countPipTexts,
          minW: Math.min(...pins.map((p) => p.width)),
          minH: Math.min(...pins.map((p) => p.height)),
          overlaps,
          markedText: document.querySelector('[data-role="marked-list"]').textContent,
          markedTop: document.querySelector('[data-role="marked-list"]').getBoundingClientRect().top,
          stageTop: document.querySelector('[data-role="text-stage"]').getBoundingClientRect().top,
          revealText: document.querySelector('[data-role="active-line-reveal"]').textContent,
          resultText: document.querySelector('[data-part="decision"]').textContent,
          jumpText: document.querySelector('[data-role="jump-refusal"]')?.textContent ?? '',
          rulesText: document.querySelector('[data-part="policy-rules"]').textContent,
        };
      })()`);

      assert.equal(denseGeom.pinCount, 7, `Expected 7 distinct boundary/glyph markers at ${w}x${h}`);
      assert.equal(denseGeom.totalBoundaryCount, 8, `Expected 8 underlying marks summed across boundary pins at ${w}x${h}`);
      assert.deepEqual(denseGeom.countPipTexts, ["2"], `Expected one grouped count-2 pip at ${w}x${h}`);
      assert.ok(denseGeom.minW >= 14 && denseGeom.minH >= 20, `Hitboxes too small at ${w}x${h}`);
      assert.deepEqual(denseGeom.overlaps, [], `Marker overlaps at ${w}x${h}: ${JSON.stringify(denseGeom.overlaps)}`);
      assert.ok(denseGeom.markedTop <= denseGeom.stageTop, "Grouped summary must sit above text");
      assert.match(denseGeom.markedText, /8 marked:/);
      assert.match(denseGeom.markedText, /Zero-width space ×3/);
      assert.match(denseGeom.markedText, /No-break space ×2/);
      assert.match(denseGeom.markedText, /Soft hyphen/);
      assert.match(denseGeom.markedText, /Word joiner/);
      assert.match(denseGeom.markedText, /Right-to-left override/);
      assert.match(denseGeom.revealText, /Line 4 \(logical order\)/);
      assert.match(denseGeom.resultText, /On line 4, "Page 4 file: \[RLO\]txt\.exe" displays as "…exe\.txt"\./);
      assert.equal(denseGeom.jumpText.trim(), "Jump to line 4");
      assert.match(denseGeom.rulesText, /Direction controls/);
      assert.match(denseGeom.rulesText, /Invisible characters/);
      assert.match(denseGeom.rulesText, /Hidden paste characters/);
      assert.match(denseGeom.rulesText, /Look-alike spaces/);
      await capture(`increment-b-dense-${w}x${h}`);
    }

    // Select Soft hyphen on Line 2 -> active line moves to Line 2 & detail opens while [data-part="decision"] stays inside 1280x800 viewport!
    await setViewport(1280, 800);
    await cdp.evaluate(`(() => {
      const btn = Array.from(document.querySelectorAll('.itd-marked-item-btn')).find((b) => b.textContent.includes('Soft hyphen'));
      btn.click();
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === false && document.querySelector('[data-role=\"active-line-reveal\"]').textContent.includes('Line 2 (logical order)')",
      "dense line 2 active reveal + detail open",
    );
    await checkInvariantsAtViewport("Dense Line 2 detail 1280x800");
    const viewportCheck1280 = await cdp.evaluate(`({
      detailText: document.querySelector('[data-part="character-detail"]').textContent,
      revealText: document.querySelector('[data-role="active-line-reveal"]').textContent,
      resultBottom: document.querySelector('[data-part="decision"]').getBoundingClientRect().bottom,
      winHeight: window.innerHeight,
    })`);
    assert.match(viewportCheck1280.revealText, /ZWSP.*SHY|SHY/);
    assert.match(viewportCheck1280.detailText, /U\+00AD/);
    assert.match(viewportCheck1280.detailText, /On a refused text, repairs to other characters aren't reported here\./);
    assert.doesNotMatch(viewportCheck1280.detailText, /not reached or unchanged/i);
    assert.ok(
      viewportCheck1280.resultBottom <= viewportCheck1280.winHeight,
      `Result pushed below 1280x800 viewport: resultBottom=${viewportCheck1280.resultBottom}, winHeight=${viewportCheck1280.winHeight}`,
    );
    await capture("increment-b-dense-detail-1280x800");

    // Cycle Zero-width space x3 -> confirms 1 of 3 -> 2 of 3 on Line 3!
    await cdp.evaluate(`(() => {
      const btn = Array.from(document.querySelectorAll('.itd-marked-item-btn')).find((b) => b.textContent.includes('Zero-width space'));
      btn.click();
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').textContent.includes('1 of 3')",
      "ZWSP group 1 of 3",
    );
    await cdp.evaluate(`(() => {
      const btn = Array.from(document.querySelectorAll('.itd-marked-item-btn')).find((b) => b.textContent.includes('Zero-width space'));
      btn.click();
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').textContent.includes('2 of 3') && document.querySelector('[data-role=\"active-line-reveal\"]').textContent.includes('Line 3 (logical order)')",
      "ZWSP group 2 of 3 moves active reveal to Line 3",
    );

    // Jump back to line 4 refusal via [data-role="jump-refusal"] -> active reveal returns to Line 4 & detail opens U+202E
    await cdp.evaluate("document.querySelector('[data-role=\"jump-refusal\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"active-line-reveal\"]').textContent.includes('Line 4 (logical order)') && document.querySelector('[data-part=\"character-detail\"]').textContent.includes('U+202E') && document.querySelector('[data-part=\"character-detail\"]').textContent.includes('E2 80 AE')",
      "jump to line 4 selects RLO on line 4",
    );

    // Capture dense detail on 1900x1850 & 390x844
    await setViewport(1900, 1850);
    await checkInvariantsAtViewport("Dense detail 1900x1850");
    await capture("increment-b-dense-detail-1900x1850");

    await setViewport(390, 844);
    await checkInvariantsAtViewport("Dense detail 390x844");
    await capture("increment-b-dense-detail-390x844");

    // Live toggle off Direction controls & Invisible characters on dense-pasted-excerpt -> Accepted with repairs
    await setViewport(1280, 800);
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="bidi-controls@1"]');
      sel.value = 'off';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Invisible characters') && document.querySelector('select[data-rule-id=\"invisibles@1\"]') !== null",
      "dense excerpt bidi off before toggling invisibles",
    );
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="invisibles@1"]');
      sel.value = 'off';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with')",
      "dense excerpt accepted with repairs when bidi + invisibles off",
    );
    await checkInvariantsAtViewport("Dense accepted repairs 1280x800");
    await cdp.evaluate("document.querySelector('[data-role=\"reset-policy\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused')",
      "dense policy reset",
    );

    // Verify zero console/page/network errors
    for (const ev of cdp.events) {
      if (ev.method === "Runtime.exceptionThrown") {
        assert.fail(`Uncaught exception: ${JSON.stringify(ev.params)}`);
      }
      if (ev.method === "Runtime.consoleAPICalled" && ev.params?.type === "error") {
        assert.fail(`console.error: ${JSON.stringify(ev.params.args)}`);
      }
      if (ev.method === "Network.requestWillBeSent") {
        const reqUrl = ev.params?.request?.url ?? "";
        if (reqUrl && !reqUrl.startsWith(originPrefix) && !reqUrl.startsWith("data:") && !reqUrl.startsWith("blob:")) {
          assert.fail(`Forbidden external request: ${reqUrl}`);
        }
      }
      if (ev.method === "Network.loadingFailed") {
        assert.fail(`Network load failed: ${JSON.stringify(ev.params)}`);
      }
      if (ev.method === "Network.responseReceived" && ev.params?.response?.status >= 400) {
        assert.fail(`HTTP error ${ev.params.response.status} for ${ev.params.response.url}`);
      }
    }
  } finally {
    if (cdp) await cdp.close();
    if (serverInfo?.server) await new Promise((r) => serverInfo.server.close(r));
    fs.rmSync(tmpProfile, { recursive: true, force: true });
    fs.rmSync(tmpSite, { recursive: true, force: true });
  }
});
