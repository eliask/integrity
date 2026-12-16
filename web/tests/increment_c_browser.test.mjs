import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

import {
  buildSourceMap,
  detectEncodingFromBytes,
  spliceBackingUnits,
  stringToUtf16Units,
  utf16UnitsToString,
} from "../debugger/source-map.mjs";
import { buildCompactContextLine } from "../debugger/present.mjs";
import { createInitialState, deriveFirstScreenViewModel } from "../debugger/state.mjs";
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

test("Increment C source-map contracts: exact UTF-16 units, CRLF mapping, BOM detection, malformed byte badges, and splice", () => {
  // 1. Exact UTF-16 units keep CRLF and lone surrogates untouched
  const raw = "a\r\n\uD800\uD83D\uDE00b";
  const units = stringToUtf16Units(raw);
  assert.deepEqual([...units], [0x0061, 0x000d, 0x000a, 0xd800, 0xd83d, 0xde00, 0x0062]);
  assert.equal(utf16UnitsToString(units), raw);

  // 2. BOM detection never strips BOM
  assert.equal(detectEncodingFromBytes(new Uint8Array([0xff, 0xfe, 0x61, 0x00])), "utf-16le");
  assert.equal(detectEncodingFromBytes(new Uint8Array([0xfe, 0xff, 0x00, 0x61])), "utf-16be");
  assert.equal(detectEncodingFromBytes(new Uint8Array([0xef, 0xbb, 0xbf, 0x61])), "utf-8");

  // 3. Malformed UTF-8 bytes 61 FF 62 C3 28 -> a[FF]b[C3](
  const badSpec = createSpecimen({
    kind: "bytes",
    declaredEncoding: "utf-8",
    origin: "file",
    data: new Uint8Array([0x61, 0xff, 0x62, 0xc3, 0x28]),
  });
  const badMap = buildSourceMap(badSpec);
  assert.equal(badMap.isTextareaLossless, false);
  assert.equal(badMap.hasMalformation, true);
  assert.equal(badMap.displayText, "a[FF]b[C3](");
  assert.equal(badMap.displaySegments.length, 5);

  // 4. CRLF utf16-units specimen preserves CRLF in backing store while splicing around it
  const initialCrlfUnits = stringToUtf16Units("one\r\ntwo\r\n");
  const crlfSpec = createSpecimen({
    kind: "utf16-units",
    origin: "editor-observation",
    data: initialCrlfUnits,
  });
  const crlfMap = buildSourceMap(crlfSpec);
  assert.equal(crlfMap.hasCrLineEndings, true);
  assert.equal(crlfMap.isTextareaLossless, true);
  assert.equal(crlfMap.displayText, "one\ntwo\n");
  assert.equal(crlfMap.lines[1].nativeStart, 5); // "two" starts at UTF-16 index 5 after "one\r\n"
  const spliced = spliceBackingUnits(initialCrlfUnits, crlfMap, 4, 7, "X\r\nY");
  assert.equal(utf16UnitsToString(spliced), "one\r\nX\r\nY\r\n");
});

test("Req 15 absence-claim guard across all refusal classes, incomplete, error, and omitted reports + wording clarity", () => {
  const ABSENCE_RE = /No rule matched|No marked characters|No characters were removed|nothing marked/i;
  const spec = createSpecimen({
    kind: "utf16-units",
    origin: "editor-observation",
    data: stringToUtf16Units("alpha"),
  });
  const utf8BadSpec = createSpecimen({
    kind: "bytes",
    declaredEncoding: "utf-8",
    origin: "file",
    data: new Uint8Array([0x61, 0xff]),
  });

  const collectVisibleStrings = (vm) =>
    [
      vm.emptyMarkedLabel,
      vm.markedCountLabel,
      vm.decision?.heading,
      vm.decision?.summary,
      vm.decision?.incompleteNotice,
      vm.decision?.overlapSentence,
      vm.policyPanel?.emptyReason,
      vm.policyPanel?.incompleteNotice,
      ...vm.markers.map((m) => `${m.label} ${m.contextSentence} ${m.policyEffectSentence}`),
    ]
      .filter(Boolean)
      .join("\n");

  const makeReport = ({ observations_state = "complete", findings_state = "complete", omitted_observations = 0, omitted_findings = 0 } = {}) => ({
    observations_state: { kind: observations_state },
    findings_state: { kind: findings_state },
    omitted_observations,
    omitted_findings,
    observations: [],
    findings: [],
    actions: [],
  });

  // 1. All 5 refusal classes + repertoire target
  const refusalCases = [
    { name: "invalid-encoding-utf8", cls: "invalid-encoding", target: { kind: "absent" }, spec: utf8BadSpec, expectPolicy: /No rule ran: the text was refused as invalid UTF-8 before the rules\./ },
    { name: "invalid-encoding-utf16", cls: "invalid-encoding", target: { kind: "absent" }, spec, expectPolicy: /No rule ran: the text was refused as unpaired UTF-16 surrogates before the rules\./ },
    { name: "rule", cls: "rule", target: { kind: "rule", id: "controls@1" } },
    { name: "repertoire", cls: "rule", target: { kind: "repertoire" } },
    { name: "repair-conflict", cls: "repair-conflict", target: { kind: "absent" } },
    { name: "max-limit-exceeded", cls: "max-limit-exceeded", target: { kind: "max-limit", unit: "bytes", bound: "10" } },
    { name: "min-limit-not-met", cls: "min-limit-not-met", target: { kind: "min-limit", unit: "bytes", bound: "10" } },
  ];

  // Rule text comes only from the engine catalogue; supply the entry this case names.
  const catalogue = {
    catalogueRules: {
      "controls@1": {
        title: "All control characters",
        summary: "All control characters.",
        description: "General_Category=Cc",
        supportsRepair: false,
      },
    },
    catalogueRuleOrder: ["controls@1"],
  };
  for (const rc of refusalCases) {
    const activeSpec = rc.spec ?? spec;
    for (const omitted of [false, true]) {
      const state = {
        ...createInitialState(),
        ...catalogue,
        phase: "ready",
        specimen: activeSpec,
        sourceMap: buildSourceMap(activeSpec),
        evaluationVm: {
          status: "evaluated",
          verdictKind: "refuse",
          refusalSummary: {
            class: rc.cls,
            target: rc.target,
            attribution: null,
          },
          frame: {
            metadata: {
              report: makeReport({
                findings_state: omitted ? "omitted" : "complete",
                omitted_findings: omitted ? 2 : 0,
              }),
            },
          },
        },
      };
      const vm = deriveFirstScreenViewModel(state);
      const visible = collectVisibleStrings(vm);
      assert.doesNotMatch(visible, ABSENCE_RE, `Refusal ${rc.name} (omitted=${omitted}) must not claim absence`);
      if (rc.expectPolicy) {
        assert.match(vm.policyPanel.emptyReason ?? "", rc.expectPolicy);
      }
    }
  }

  // 2. verdictKind === "incomplete"
  {
    const state = {
      ...createInitialState(),
      phase: "ready",
      specimen: spec,
      sourceMap: buildSourceMap(spec),
      evaluationVm: {
        status: "evaluated",
        verdictKind: "incomplete",
        incompleteSummary: { exhaustion: "work-budget" },
        frame: { metadata: { report: makeReport({ observations_state: "omitted", findings_state: "omitted", omitted_observations: 1, omitted_findings: 1 }) } },
      },
    };
    const vm = deriveFirstScreenViewModel(state);
    assert.doesNotMatch(collectVisibleStrings(vm), ABSENCE_RE, "Incomplete verdict must not claim absence");
  }

  // 3. phase === "error"
  {
    const state = {
      ...createInitialState(),
      phase: "error",
      specimen: spec,
      sourceMap: buildSourceMap(spec),
      errorMessage: "Inspection could not finish for this text.",
      evaluationVm: null,
    };
    const vm = deriveFirstScreenViewModel(state);
    assert.doesNotMatch(collectVisibleStrings(vm), ABSENCE_RE, "Error phase must not claim absence");
  }

  // 4. Omitted findings or observations on pass verdict
  for (const kind of ["findings", "observations"]) {
    const state = {
      ...createInitialState(),
      phase: "ready",
      specimen: spec,
      sourceMap: buildSourceMap(spec),
      evaluationVm: {
        status: "evaluated",
        verdictKind: "pass",
        frame: {
          metadata: {
            report: makeReport({
              observations_state: kind === "observations" ? "omitted" : "complete",
              findings_state: kind === "findings" ? "omitted" : "complete",
              omitted_observations: kind === "observations" ? 3 : 0,
              omitted_findings: kind === "findings" ? 2 : 0,
            }),
          },
        },
      },
    };
    const vm = deriveFirstScreenViewModel(state);
    assert.doesNotMatch(
      collectVisibleStrings(vm),
      /No rule matched|No marked characters|nothing marked/i,
      `Partial pass report (${kind}) must not claim no rules/markers exist`,
    );
  }

  // 5. Wording Note 1: "Between two spaces in \"y_i + 1\"."
  const arxivSpec = createSpecimen({
    kind: "utf16-units",
    origin: "editor-observation",
    data: stringToUtf16Units("eq (7): x_i = y_i \u0003 + 1"),
  });
  const arxivMap = buildSourceMap(arxivSpec);
  const ctx = buildCompactContextLine(
    arxivMap,
    18,
    19,
    { span: { start: 17, end: 18 }, token: { code_point: 0x20 } },
    { span: { start: 19, end: 20 }, token: { code_point: 0x20 } },
  );
  assert.equal(ctx, 'Between two spaces in "y_i + 1".');
});

test("Increment C full Chromium suite: decomposed accent, arXiv U+0003 paste, CRLF paste/file, BOM/malformed/oversize files, caret/IME/undo, emoji, keyboard/touch, and Req 16 embed isolation", async (t) => {
  const binPath = findChromiumBinary();
  if (!binPath) {
    t.skip("No Chromium binary available in Playwright cache or PATH");
    return;
  }

  const tmpSite = fs.mkdtempSync(path.join(REPO_ROOT, "target", "inc-c-site-"));
  const tmpProfile = fs.mkdtempSync(path.join(REPO_ROOT, "target", "inc-c-chrome-"));
  let serverInfo = null;
  let cdp = null;

  try {
    execFileSync(
      "uv",
      ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", tmpSite],
      { cwd: REPO_ROOT, stdio: "pipe" },
    );

    // Mount Req 16 test page inside tmpSite to verify multi-instance embed + hostile style isolation
    fs.writeFileSync(
      path.join(tmpSite, "embed-check.html"),
      `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Embed Parts Check</title>
  <link rel="stylesheet" href="./text-policy/styles.css">
  <style>
    body { font-family: Georgia, serif; margin: 16px; background: #fafaf9; color: #1c1917; }
    button { background: rgb(255, 0, 255); color: rgb(255, 255, 0); border: 2px solid rgb(0, 0, 255); padding: 6px 12px; }
    .embed-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(280px, 1fr)); gap: 16px; margin-top: 12px; }
    .embed-col { display: flex; flex-direction: column; gap: 10px; }
  </style>
</head>
<body>
  <h1 id="host-heading">Host page header</h1>
  <button id="host-btn" type="button">Host button</button>
  <div class="embed-grid">
    <div class="embed-col" id="mount-a">
      <div id="mount-a-text"></div>
      <div id="mount-a-decision"></div>
    </div>
    <div class="embed-col" id="mount-b">
      <div id="mount-b-text"></div>
      <div id="mount-b-decision"></div>
    </div>
  </div>
  <script type="module">
    window.__INTEGRITY_DISABLE_AUTOBOOT__ = true;
    import {
      getSharedEngineClient,
      createDebuggerSession,
      createMarkedTextView,
      createDecisionView,
    } from "./text-policy/app.mjs";

    const client = getSharedEngineClient({ workerUrl: "./text-policy/worker.mjs" });

    const sessA = createDebuggerSession({
      client,
      sessionId: "embed-a",
      initialText: "note\\u200Bbook",
    });
    const textA = createMarkedTextView(document.getElementById("mount-a-text"), {
      showControls: false,
      onInputText: (val) => sessA.setTypedText(val),
      onInterceptedPaste: (p) => sessA.applyInterceptedPaste(p),
      onSelectMarker: (id, o) => sessA.selectMarker(id, o),
      onClearSelection: () => sessA.clearSelection(),
    });
    const decA = createDecisionView(document.getElementById("mount-a-decision"), {
      onJumpToRefusal: (loc) => sessA.selectMarker(loc.markerId, { forceSelect: true, lineIndex: loc.lineIndex }),
    });
    sessA.subscribe((vm) => { textA.update(vm); decA.update(vm); });

    const sessB = createDebuggerSession({
      client,
      sessionId: "embed-b",
      initialText: "\\u202Etxt.exe",
      initialRuleOverrides: { "bidi-controls@1": "off" },
    });
    const textB = createMarkedTextView(document.getElementById("mount-b-text"), {
      showControls: false,
      onInputText: (val) => sessB.setTypedText(val),
      onInterceptedPaste: (p) => sessB.applyInterceptedPaste(p),
      onSelectMarker: (id, o) => sessB.selectMarker(id, o),
      onClearSelection: () => sessB.clearSelection(),
    });
    const decB = createDecisionView(document.getElementById("mount-b-decision"), {
      onJumpToRefusal: (loc) => sessB.selectMarker(loc.markerId, { forceSelect: true, lineIndex: loc.lineIndex }),
    });
    sessB.subscribe((vm) => { textB.update(vm); decB.update(vm); });

    await Promise.all([sessA.init(), sessB.init()]);
    window.__EMBED_READY__ = true;
    window.__embedSessions = { sessA, sessB };
  </script>
</body>
</html>
`,
      "utf8",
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
    const shotsDir = process.env.INCREMENT_C_SHOTS_DIR
      ? path.resolve(REPO_ROOT, process.env.INCREMENT_C_SHOTS_DIR)
      : null;
    if (shotsDir) fs.mkdirSync(shotsDir, { recursive: true });

    const setViewport = async (width, height) => {
      await cdp.send("Emulation.setDeviceMetricsOverride", {
        width,
        height,
        deviceScaleFactor: 1,
        mobile: width < 600,
      });
      await cdp.evaluate("new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
    };

    const capture = async (name) => {
      if (!shotsDir) return;
      const shot = await cdp.send("Page.captureScreenshot", { format: "png" });
      fs.writeFileSync(path.join(shotsDir, `${name}.png`), Buffer.from(shot.data, "base64"));
    };

    const checkInvariants = async (label) => {
      const info = await cdp.evaluate(`(() => {
        const hiddenNonNone = Array.from(document.querySelectorAll('[hidden]'))
          .map((el) => ({ role: el.getAttribute('data-role') || el.className, display: getComputedStyle(el).display }))
          .filter((x) => x.display !== 'none');
        const clipped = Array.from(document.querySelectorAll('a, button, select, textarea, .itd-part'))
          .filter((el) => getComputedStyle(el).display !== 'none' && !el.closest('[hidden]'))
          .map((el) => ({ role: el.getAttribute('data-role') || el.className, left: el.getBoundingClientRect().left, right: el.getBoundingClientRect().right }))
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
          partIds: Array.from(document.querySelectorAll('[data-part] [id]')).map((n) => n.id),
          corpus: [document.body.innerText.replaceAll(policyString, ''), ...attrStrings].join('\\n'),
        };
      })()`);
      assert.equal(info.scrollWidth <= info.innerWidth, true, `Horizontal overflow at ${label}`);
      assert.deepEqual(info.clipped, [], `Clipped controls at ${label}: ${JSON.stringify(info.clipped)}`);
      assert.deepEqual(info.hiddenNonNone, [], `Visible [hidden] nodes at ${label}`);
      assert.deepEqual(info.partIds, [], `Parts must never declare document-global ids (${label})`);
      for (const pat of BANNED_UI_PATTERNS) {
        assert.doesNotMatch(info.corpus, pat.re, `Banned token "${pat.label}" leaked at ${label}`);
      }
    };

    const dispatchRealPaste = async (rawText, selectAll = true) => {
      await cdp.evaluate(`(() => {
        const ta = document.querySelector('textarea[data-role="text-input"]');
        ta.focus();
        if (${Boolean(selectAll)}) {
          ta.setSelectionRange(0, ta.value.length);
        }
        const dt = new DataTransfer();
        dt.setData('text/plain', ${JSON.stringify(rawText)});
        const ev = new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true });
        ta.dispatchEvent(ev);
      })()`);
    };

    const uploadFileBytes = async (filename, byteArray) => {
      await cdp.evaluate(`(() => {
        const inp = document.querySelector('input[data-role="file-input"]');
        const file = new File([new Uint8Array(${JSON.stringify(byteArray)})], ${JSON.stringify(filename)});
        const dt = new DataTransfer();
        dt.items.add(file);
        inp.files = dt.files;
        inp.dispatchEvent(new Event('change', { bubbles: true }));
      })()`);
    };

    await cdp.send("Page.navigate", { url: `${originPrefix}text-policy/` });
    await setViewport(1280, 800);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted with 1 repair')",
      "Increment C initial boot",
    );

    // --- 1. Decomposed accent example ---
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('[data-role="example-select"]');
      sel.value = 'decomposed-accent';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('U+00E9') && document.querySelector('.itd-text-marker') !== null",
      "decomposed-accent example ready",
    );
    await cdp.evaluate("document.querySelector('.itd-marked-item-btn').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === false",
      "decomposed-accent detail open",
    );
    const nfdCheck = await cdp.evaluate(`({
      marked: document.querySelector('[data-role="marked-list"]').textContent,
      detail: document.querySelector('[data-part="character-detail"]').textContent,
      decision: document.querySelector('[data-part="decision"]').textContent,
      beforeText: document.querySelector('[data-role="before-text"]').textContent,
      storedText: document.querySelector('[data-role="stored-text"]').textContent,
    })`);
    assert.match(nfdCheck.marked, /Decomposed accent/);
    assert.match(nfdCheck.detail, /One displayed character, two code points; the policy combines these into é \(U\+00E9\)\./);
    assert.match(nfdCheck.detail, /U\+0065/);
    assert.match(nfdCheck.detail, /U\+0301/);
    assert.match(nfdCheck.beforeText, /U\+0301/);
    assert.equal(nfdCheck.storedText, "caf\u00E9 vs caf\u00E9");
    await checkInvariants("Decomposed accent 1280x800");
    await capture("increment-c-nfd-1280x800");
    await setViewport(390, 844);
    await checkInvariants("Decomposed accent 390x844");
    await capture("increment-c-nfd-390x844");
    await setViewport(1280, 800);

    // --- 2. Real paste of arXiv U+0003 line ---
    const arxivPaste = "eq (7): x_i = y_i \u0003 + 1\nrm -rf /tmp/demo";
    await dispatchRealPaste(arxivPaste, true);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Control characters') && document.querySelector('[data-role=\"marked-list\"]').textContent.includes('End of text (Ctrl+C)')",
      "arXiv U+0003 paste refusal",
    );
    const arxivCheck = await cdp.evaluate(`(() => ({
      exampleVal: document.querySelector('[data-role="example-select"]').value,
      badge: document.querySelector('[data-role="source-badge"]').textContent,
      taValue: document.querySelector('textarea[data-role="text-input"]').value,
      pinCount: document.querySelectorAll('.itd-text-marker').length,
      reveal: document.querySelector('[data-role="active-line-reveal"]').textContent,
      decision: document.querySelector('[data-part="decision"]').textContent,
    }))()`);
    assert.equal(arxivCheck.exampleVal, "__custom__");
    assert.equal(arxivCheck.taValue, arxivPaste);
    assert.equal(arxivCheck.pinCount, 1);
    assert.match(arxivCheck.badge, /Pasted text/);
    assert.match(arxivCheck.reveal, /ETX/);
    assert.match(arxivCheck.decision, /Ctrl\+C/);
    await cdp.evaluate("document.querySelector('[data-role=\"jump-refusal\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').textContent.includes('U+0003')",
      "arXiv U+0003 detail opens",
    );
    const arxivDetailText = await cdp.evaluate(
      "document.querySelector('[data-part=\"character-detail\"]').textContent",
    );
    assert.match(arxivDetailText, /Between two spaces in "y_i \+ 1"\./);
    await checkInvariants("arXiv U+0003 paste 1280x800");
    await capture("increment-c-arxiv-paste-1280x800");
    await setViewport(390, 844);
    await checkInvariants("arXiv U+0003 paste 390x844");
    await capture("increment-c-arxiv-paste-390x844");
    await setViewport(1280, 800);

    // --- 3. Real CRLF paste (preserves \r\n in backing store while textarea displays \n) ---
    await dispatchRealPaste("Line one\r\nLine two", true);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair') && document.querySelector('[data-role=\"marked-list\"]').textContent.includes('CRLF')",
      "CRLF paste repair",
    );
    const crlfPasteCheck = await cdp.evaluate(`({
      badge: document.querySelector('[data-role="source-badge"]').textContent,
      taVal: document.querySelector('textarea[data-role="text-input"]').value,
      stored: document.querySelector('[data-role="stored-text"]').textContent,
      rules: document.querySelector('[data-part="policy-rules"]').textContent,
    })`);
    assert.match(crlfPasteCheck.badge, /CRLF preserved/);
    assert.equal(crlfPasteCheck.taVal, "Line one\nLine two");
    assert.equal(crlfPasteCheck.stored, "Line one\nLine two");
    assert.match(crlfPasteCheck.rules, /Windows line endings/);
    await capture("increment-c-crlf-paste-1280x800");

    // --- 4. Typing + Caret + Live Policy Toggle + IME + Undo survival (Req 3 & Req 15) ---
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      window.__taNodeRef = ta;
      ta.focus();
      ta.setSelectionRange(0, ta.value.length);
      ta.setRangeText('ab\u200Bcd', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair') && document.querySelector('[data-role=\"stored-text\"]').textContent === 'abcd'",
      "typed text live eval",
    );
    await cdp.send("Input.insertText", { text: "X" });
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"stored-text\"]')?.textContent === 'abcdX' && document.querySelector('select[data-rule-id=\"paste-debris@1\"]') !== null",
      "live typing X settled",
    );
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.setSelectionRange(2, 4);
      const sel = document.querySelector('select[data-rule-id="paste-debris@1"]');
      sel.value = 'off';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Refused') && document.querySelector('select[data-rule-id=\"invisibles@1\"]') !== null",
      "live rule toggle while textarea has selection",
    );
    const caretCheck = await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      return {
        sameNode: ta === window.__taNodeRef,
        start: ta.selectionStart,
        end: ta.selectionEnd,
        value: ta.value,
      };
    })()`);
    assert.equal(caretCheck.sameNode, true, "Editable textarea DOM node must never be replaced");
    assert.equal(caretCheck.start, 2, "Selection start must survive live rule toggle");
    assert.equal(caretCheck.end, 4, "Selection end must survive live rule toggle");
    assert.equal(caretCheck.value, "ab\u200BcdX");

    // Reset policy back to defaults before IME & Undo
    await cdp.evaluate("document.querySelector('[data-role=\"reset-policy\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-role=\"reset-policy\"]') && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted with 1 repair')",
      "reset policy before IME composition",
    );

    // IME composition survival
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setSelectionRange(0, ta.value.length);
      ta.setRangeText('caf', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted unchanged')",
      "IME baseline caf settled",
    );
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setSelectionRange(ta.value.length, ta.value.length);
      ta.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true, data: '' }));
      ta.dispatchEvent(new CompositionEvent('compositionupdate', { bubbles: true, data: 'e' }));
      ta.setRangeText('e\\u0301', ta.selectionStart, ta.selectionEnd, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
      ta.dispatchEvent(new CompositionEvent('compositionend', { bubbles: true, data: 'e\\u0301' }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted with 1 repair')",
      "IME composition live re-evaluation",
    );
    assert.equal(
      await cdp.evaluate("document.querySelector('textarea[data-role=\"text-input\"]') === window.__taNodeRef && document.querySelector('textarea[data-role=\"text-input\"]').value === 'cafe\\u0301'"),
      true,
    );

    // Undo survival on intercepted paste (use real paste then Ctrl+Z / undo)
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setSelectionRange(0, ta.value.length);
      document.execCommand('insertText', false, 'before');
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('textarea[data-role=\"text-input\"]')?.value === 'before' && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted unchanged')",
      "undo baseline before text settled",
    );
    await dispatchRealPaste(" note\u200B", false);
    await cdp.waitFor(
      "() => document.querySelector('textarea[data-role=\"text-input\"]')?.value === 'before note\\u200B' && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted with 1 repair')",
      "undo baseline paste ready",
    );
    await cdp.evaluate("document.execCommand('undo')");
    await cdp.waitFor(
      "() => document.querySelector('textarea[data-role=\"text-input\"]')?.value === 'before' && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted unchanged')",
      "undo restores prior text and re-evaluates",
    );

    // --- 5. File intake: CRLF bytes, UTF-8 BOM, UTF-16LE BOM, Malformed bytes, Oversize > 1 MiB ---
    const crlfFileBytes = Array.from(new TextEncoder().encode("alpha\r\nbeta\r\ngamma"));
    await uploadFileBytes("notes.crlf.txt", crlfFileBytes);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 2 repairs') && document.querySelector('[data-role=\"source-badge\"]').textContent.includes('notes.crlf.txt')",
      "CRLF file intake",
    );
    const crlfFileCheck = await cdp.evaluate(`({
      badge: document.querySelector('[data-role="source-badge"]').textContent,
      marked: document.querySelector('[data-role="marked-list"]').textContent,
      stored: document.querySelector('[data-role="stored-text"]').textContent,
      rules: document.querySelector('[data-part="policy-rules"]').textContent,
    })`);
    assert.match(crlfFileCheck.badge, /UTF-8.*CRLF preserved/);
    assert.match(crlfFileCheck.marked, /Windows line ending \(CRLF\) ×2/);
    assert.equal(crlfFileCheck.stored, "alpha\nbeta\ngamma");
    assert.match(crlfFileCheck.rules, /Repairs this text in 2 places\./);
    for (const [w, h] of [[1900, 1850], [1280, 800], [390, 844]]) {
      await setViewport(w, h);
      await checkInvariants(`CRLF file ${w}x${h}`);
      await capture(`increment-c-crlf-file-${w}x${h}`);
    }
    await setViewport(1280, 800);

    // UTF-8 BOM file
    await uploadFileBytes("bom8.txt", [0xef, 0xbb, 0xbf, 0x68, 0x69]);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"source-badge\"]').textContent.includes('bom8.txt') && document.querySelector('[data-role=\"stored-text\"]')?.textContent === 'hi'",
      "UTF-8 BOM file",
    );

    // UTF-16LE BOM file
    await uploadFileBytes("bom16.txt", [0xff, 0xfe, 0x68, 0x00, 0x69, 0x00]);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"source-badge\"]').textContent.includes('UTF-16LE') && document.querySelector('[data-role=\"marked-list\"]').textContent.includes('Byte-order mark')",
      "UTF-16LE BOM file",
    );

    // Malformed UTF-8 file: 61 FF 62 C3 28 -> a[FF]b[C3](
    await uploadFileBytes("bad.bin", [0x61, 0xff, 0x62, 0xc3, 0x28]);
    await cdp.waitFor(
      "() => !document.querySelector('[data-role=\"malformed-stage\"]').hidden && document.querySelector('[data-part=\"decision\"]').textContent.includes('Invalid UTF-8 byte sequence at byte offset 1.')",
      "Malformed UTF-8 file display",
    );
    const badFileCheck = await cdp.evaluate(`({
      malformedText: document.querySelector('[data-role="malformed-text"]').textContent,
      badges: Array.from(document.querySelectorAll('[data-role="byte-badge"]')).map((b) => b.textContent),
      refMarker: document.querySelector('.itd-text-marker.is-refuse')?.getAttribute('aria-label'),
      markedList: document.querySelector('[data-role="marked-list"]').textContent,
      policyRules: document.querySelector('[data-part="policy-rules"]').textContent,
      fullBody: document.body.textContent,
    })`);
    assert.equal(badFileCheck.malformedText, "a[FF]b[C3](");
    assert.deepEqual(badFileCheck.badges, ["[FF]", "[C3]"]);
    assert.match(badFileCheck.refMarker, /FF/);
    assert.match(badFileCheck.policyRules, /No rule ran: the text was refused as invalid UTF-8 before the rules\./);
    assert.match(badFileCheck.markedList, /2 marked \(stopped early\):/);
    assert.deepEqual(
      await cdp.evaluate(
        "Array.from(document.querySelectorAll('[data-role=\"marked-list\"] .itd-marked-item-btn')).map((b) => b.textContent)",
      ),
      ["FFInvalid UTF-8 byte sequence", "C3Invalid UTF-8 byte sequence"],
    );
    assert.doesNotMatch(
      badFileCheck.fullBody,
      /No rule matched|No marked characters|No characters were removed/i,
    );
    // Clicking the [C3] pill shows consistent label + layered detail
    await cdp.evaluate("document.querySelectorAll('[data-role=\"marked-list\"] .itd-marked-item-btn')[1].click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').textContent.includes('the page still marks later ones')",
      "Secondary [C3] malformed byte detail opens",
    );
    const c3Detail = await cdp.evaluate(
      "document.querySelector('[data-part=\"character-detail\"]').textContent",
    );
    assert.match(c3Detail, /Invalid UTF-8 byte sequence/);
    assert.match(
      c3Detail,
      /Also invalid\. The check stops at the first invalid sequence \(FF, byte 1\); the page still marks later ones\./,
    );
    // Capture clean malformed view (with detail closed, matching first look)
    await cdp.evaluate("document.querySelector('[data-role=\"detail-close\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === true",
      "Malformed detail closes before screenshot",
    );
    await capture("increment-c-malformed-file-1280x800");

    // Selecting "Custom text" in example selector recovers editable textarea
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('[data-role="example-select"]');
      sel.value = "__custom__";
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"malformed-stage\"]').hidden === true && document.querySelector('textarea[data-role=\"text-input\"]').hidden === false && document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "Custom text recovery",
    );

    // Oversize > 1 MiB file rejected cleanly before read
    await cdp.evaluate(`(() => {
      const inp = document.querySelector('input[data-role="file-input"]');
      const bigFile = new File([new Uint8Array(1048577)], 'too-big.txt');
      const dt = new DataTransfer();
      dt.items.add(bigFile);
      inp.files = dt.files;
      inp.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('1 MiB inspection cap')",
      "Oversize file rejection",
    );
    const oversizeBody = await cdp.evaluate("document.body.textContent");
    assert.doesNotMatch(
      oversizeBody,
      /No rule matched|No marked characters|No characters were removed/i,
    );
    await checkInvariants("Oversize file rejection");

    // --- 6. HTML literal safety, Emoji family 1-marker collapse, Flag, Japanese ---
    await dispatchRealPaste('<img src=x onerror="window.__xss=1">', true);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "HTML inert check",
    );
    assert.equal(await cdp.evaluate("window.__xss === undefined"), true);

    await dispatchRealPaste("\uD83D\uDC69\u200D\uD83D\uDC69\u200D\uD83D\uDC67\u200D\uD83D\uDC66 \uD83C\uDDEB\uD83C\uDDEE \u3053\u3093\u306B\u3061\u306F", true);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"marked-list\"]').textContent.includes('Family emoji (woman, woman, girl, boy)')",
      "Family emoji collapses 3 ZWJs into 1 marker",
    );
    const emojiCheck = await cdp.evaluate(`({
      markedText: document.querySelector('[data-role="marked-list"]').textContent,
      pinCount: document.querySelectorAll('.itd-text-marker').length,
    })`);
    assert.equal(emojiCheck.pinCount, 1);
    assert.match(emojiCheck.markedText, /1 marked:/);
    await cdp.evaluate("document.querySelector('.itd-marked-item-btn').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === false",
      "Family emoji detail opens",
    );
    const emojiDetail = await cdp.evaluate("document.querySelector('[data-part=\"character-detail\"]').textContent");
    assert.match(emojiDetail, /UTF-16/);
    assert.match(emojiDetail, /U\+1F469/);

    // --- 7. Keyboard navigation & Touch selection (390x844) ---
    await cdp.evaluate("document.querySelector('.itd-marked-item-btn').focus()");
    await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape" });
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === true",
      "Escape closes character detail",
    );

    // Touch tap at 390x844 on ZWSP example
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('[data-role="example-select"]');
      sel.value = 'zwsp-inside-word';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('.itd-text-marker') !== null && document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair')",
      "ZWSP ready for touch check",
    );
    await setViewport(390, 844);
    await cdp.send("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 1 });
    const pinPt = await cdp.evaluate(`(() => {
      const r = document.querySelector('.itd-text-marker').getBoundingClientRect();
      const x = Math.round(r.left + r.width / 2);
      const y = Math.round(r.top + r.height / 2);
      return {
        x,
        y,
        hitPin: document.elementFromPoint(x, y)?.closest('.itd-text-marker') !== null,
      };
    })()`);
    assert.equal(pinPt.hitPin, true, "Touch coordinate must hit-test marker pin above textarea");
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: pinPt.x, y: pinPt.y }] });
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === false",
      "Touch tap opens character detail",
    );
    const touchCheck = await cdp.evaluate(`({
      tooltipCount: document.querySelectorAll('.itd-marker-tooltip').length,
      detailBottom: document.querySelector('[data-part="character-detail"]').getBoundingClientRect().bottom,
      winHeight: window.innerHeight,
    })`);
    assert.equal(touchCheck.tooltipCount, 0, "Touch tap must not leave hover tooltip stuck");
    assert.ok(touchCheck.detailBottom <= touchCheck.winHeight, "Touch detail must sit inside mobile viewport");
    await cdp.send("Emulation.setTouchEmulationEnabled", { enabled: false });

    // --- 8. Req 16 Multi-Instance Embed Isolation Test Page ---
    await cdp.send("Page.navigate", { url: `${originPrefix}embed-check.html` });
    await setViewport(1280, 800);
    await cdp.waitFor("() => window.__EMBED_READY__ === true", "Multi-instance embed page ready");
    await cdp.waitFor(
      "() => document.querySelector('#mount-a-decision')?.textContent?.includes('Accepted with 1 repair') && document.querySelector('#mount-b-decision')?.textContent?.includes('Permitting Invisible characters')",
      "Both embedded instances settled independently",
    );

    const embedCheck = await cdp.evaluate(`(() => {
      const hostBtnBg = getComputedStyle(document.getElementById('host-btn')).backgroundColor;
      const partBtnBg = getComputedStyle(document.querySelector('#mount-a .itd-marked-item-btn')).backgroundColor;
      const idsInParts = Array.from(document.querySelectorAll('[data-part] [id], [data-part][id]')).map((n) => n.id);
      return {
        hostBtnBg,
        partBtnBg,
        idsInParts,
        decA: document.querySelector('#mount-a-decision').textContent,
        decB: document.querySelector('#mount-b-decision').textContent,
      };
    })()`);
    assert.equal(embedCheck.hostBtnBg, "rgb(255, 0, 255)", "Debugger CSS must not leak out to host button");
    assert.notEqual(embedCheck.partBtnBg, "rgb(255, 0, 255)", "Host button CSS must not leak into part");
    assert.deepEqual(embedCheck.idsInParts, [], "No document-global IDs inside mounted parts");
    assert.match(embedCheck.decA, /Accepted with 1 repair/);
    assert.match(embedCheck.decB, /Permitting Invisible characters would accept this text unchanged\./);

    // Mutate Instance A independently -> Instance B must stay completely unchanged!
    await cdp.evaluate(`(() => {
      const taA = document.querySelector('#mount-a textarea[data-role="text-input"]');
      taA.value = 'clean text';
      taA.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('#mount-a-decision').textContent.includes('Accepted unchanged')",
      "Instance A updates independently to Accepted unchanged",
    );
    const decBAfter = await cdp.evaluate("document.querySelector('#mount-b-decision').textContent");
    assert.match(decBAfter, /Refused/);
    assert.match(decBAfter, /Invisible characters/);
    await capture("increment-c-embed-1280x800");
    await setViewport(390, 844);
    await capture("increment-c-embed-390x844");

    // Verify zero console/page/network errors across entire session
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
