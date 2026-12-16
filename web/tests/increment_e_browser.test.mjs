import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

import { createSpecimen } from "../shared/specimen.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { CURATED_EXAMPLES } from "../debugger/parts/engine-session.mjs";
import { deriveBudgetPolicyForSpecimen } from "../debugger/budget.mjs";
import { deriveEvaluationViewModel } from "../debugger/evaluation.mjs";
import { PolicyComposerController } from "../debugger/policy.mjs";
import { buildCompactContextLine } from "../debugger/present.mjs";
import { buildSourceMap } from "../debugger/source-map.mjs";
import { createInitialState, deriveFirstScreenViewModel } from "../debugger/state.mjs";
import { WasmDemoBridge } from "../debugger/wasm-bridge.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";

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

function buildTempSite() {
  const tmpSite = fs.mkdtempSync(path.join(os.tmpdir(), "integrity-inc-e-site-"));
  execFileSync(
    "uv",
    ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", tmpSite],
    { cwd: REPO_ROOT, stdio: "pipe" },
  );
  return tmpSite;
}

function startStaticServer(rootDir) {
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

async function launchChromiumCdp(binPath, userDataDir) {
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
    { stdio: ["ignore", "pipe", "pipe"] },
  );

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
    proc.on("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`Chromium exited (${code}) before DevTools URL:\n${stderrBuf}`));
    });
  });

  const targetsRes = await fetch(`http://127.0.0.1:${devUrl.port}/json/list`);
  const targets = await targetsRes.json();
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

  let nextId = 1;
  const pending = new Map();
  const events = [];
  ws.addEventListener("message", (ev) => {
    const msg = JSON.parse(String(ev.data));
    if (msg.id !== undefined && pending.has(msg.id)) {
      const { resolve, reject } = pending.get(msg.id);
      pending.delete(msg.id);
      if (msg.error) reject(new Error(`${msg.error.code}: ${msg.error.message}`));
      else resolve(msg.result);
    } else if (msg.method) {
      events.push(msg);
    }
  });

  const send = (method, params = {}) => {
    const id = nextId++;
    ws.send(JSON.stringify({ id, method, params }));
    return new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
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
      const ok = await evaluate(`Boolean((${predicateExpr})())`);
      if (ok) return;
      await new Promise((r) => setTimeout(r, 40));
    }
    throw new Error(`Timed out waiting for: ${desc}`);
  };

  const close = async () => {
    try {
      ws.close();
    } catch {
      // ignore
    }
    proc.kill("SIGTERM");
    await new Promise((r) => setTimeout(r, 150));
  };

  return { send, evaluate, waitFor, events, close };
}

test("Increment E full Chromium suite: resumable malformed scans, folded floods, 120KB windowing, repair conflict, emoji/family, incomplete budget, XSS containment, wording & 3-size shots", async (t) => {
  const chromeBin = findChromiumBinary();
  if (!chromeBin) {
    t.skip("No Chromium binary available");
    return;
  }

  const tmpSite = buildTempSite();
  const tmpProfile = fs.mkdtempSync(path.join(os.tmpdir(), "integrity-inc-e-chrome-"));
  const { server, port } = await startStaticServer(tmpSite);
  const originPrefix = `http://127.0.0.1:${port}/`;
  const shotsDir = process.env.INCREMENT_E_SHOTS_DIR
    ? path.resolve(REPO_ROOT, process.env.INCREMENT_E_SHOTS_DIR)
    : null;
  if (shotsDir) fs.mkdirSync(shotsDir, { recursive: true });

  let cdp;
  const pageErrors = [];
  const failedUrls = [];

  try {
    cdp = await launchChromiumCdp(chromeBin, tmpProfile);
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Network.enable");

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
      const { data } = await cdp.send("Page.captureScreenshot", { format: "png" });
      fs.writeFileSync(path.join(shotsDir, `${name}.png`), Buffer.from(data, "base64"));
    };

    const checkInvariants = async (label) => {
      const m = await cdp.evaluate(`(() => {
        const docEl = document.documentElement;
        const text = document.body.innerText || '';
        const clipped = [];
        for (const el of document.querySelectorAll('.itd-part button, .itd-part select, .itd-part a')) {
          let cur = el;
          let isHidden = false;
          while (cur) {
            if (cur.hidden) { isHidden = true; break; }
            cur = cur.parentElement;
          }
          if (isHidden) continue;
          const r = el.getBoundingClientRect();
          if (r.width === 0 || r.height === 0) continue;
          if (r.right > window.innerWidth + 1 || r.left < -1) {
            clipped.push({ text: el.textContent.trim().slice(0, 30), left: r.left, right: r.right });
          }
        }
        const widest = [];
        if (docEl.scrollWidth > window.innerWidth + 1) {
          for (const el of document.querySelectorAll('*')) {
            const r = el.getBoundingClientRect();
            if (r.width > window.innerWidth + 1 || el.scrollWidth > window.innerWidth + 1) {
              widest.push({
                tag: el.tagName,
                cls: el.className,
                role: el.getAttribute('data-role') || el.getAttribute('data-part') || '',
                w: Math.round(r.width),
                sw: el.scrollWidth,
                txt: (el.textContent || '').slice(0, 60),
              });
            }
          }
        }
        return {
          scrollWidth: docEl.scrollWidth,
          innerWidth: window.innerWidth,
          clipped,
          widest: widest.slice(0, 8),
          uiCopyText: text,
        };
      })()`);
      assert.equal(
        m.scrollWidth <= m.innerWidth + 1,
        true,
        `${label}: horizontal overflow ${m.scrollWidth} > ${m.innerWidth} widest=${JSON.stringify(m.widest)}`,
      );
      assert.deepEqual(m.clipped, [], `${label}: clipped controls ${JSON.stringify(m.clipped)}`);
      for (const pat of BANNED_UI_PATTERNS) {
        assert.doesNotMatch(
          m.uiCopyText,
          pat.re,
          `${label}: found banned token ${pat.label}`,
        );
      }
    };

    const selectExample = async (exampleId, readyExpr) => {
      await cdp.evaluate(`(() => {
        const sel = document.querySelector('[data-role="example-select"]');
        sel.value = ${JSON.stringify(exampleId)};
        sel.dispatchEvent(new Event('change', { bubbles: true }));
      })()`);
      await cdp.waitFor(readyExpr, `example ${exampleId}`);
      await cdp.evaluate("new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
    };

    const uploadBytes = async (byteArr, filename) => {
      await cdp.evaluate(`(() => {
        const input = document.querySelector('input[data-role="file-input"]');
        const dt = new DataTransfer();
        dt.items.add(new File([new Uint8Array(${JSON.stringify(byteArr)})], ${JSON.stringify(filename)}, { type: 'application/octet-stream' }));
        input.files = dt.files;
        input.dispatchEvent(new Event('change', { bubbles: true }));
      })()`);
    };

    await setViewport(1280, 800);
    await cdp.send("Page.navigate", { url: `${originPrefix}text-policy/` });
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted with 1 repair')",
      "Initial ZWSP load",
    );
    await checkInvariants("Initial 1280x800");
    await capture("increment-e-default-1280x800");

    // --- 1. Example #6: Malformed UTF-8 `61 FF 62 C3 28` => `a[FF]b[C3](` ---
    await selectExample(
      "malformed-utf8-bytes",
      "() => document.querySelector('[data-role=\"malformed-text\"]') !== null && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Refused')",
    );
    const malInfo = await cdp.evaluate(`(() => {
      const stage = document.querySelector('[data-role="malformed-text"]');
      const ta = document.querySelector('textarea[data-role="text-input"]');
      const badges = Array.from(stage.querySelectorAll('[data-role="byte-badge"]')).map((b) => b.textContent);
      const tokens = Array.from(stage.childNodes).map((n) => n.textContent);
      return {
        text: stage.textContent,
        tokens,
        badges,
        taHidden: ta.hidden,
        taLen: ta.value.length,
        decText: document.querySelector('[data-part="decision"]').textContent,
        scopeText: document.querySelector('[data-role="scope-bar"]')?.textContent ?? '',
        markedBtns: Array.from(document.querySelectorAll('.itd-marked-item-btn')).map((b) => b.textContent),
        stemCount: document.querySelectorAll('.itd-text-marker-line').length,
        boxCount: document.querySelectorAll('.itd-span-highlight-box').length,
        pipCount: document.querySelectorAll('.itd-text-marker-pip').length,
        hasWindowButtons: Boolean(
          document.querySelector('[data-role="window-prev"], [data-role="window-next"]'),
        ),
        hasClearBtn: Boolean(document.querySelector('[data-role="clear-malformed"]')),
      };
    })()`);
    assert.deepEqual(malInfo.tokens, ["a", "[FF]", "b", "[C3]", "("]);
    assert.deepEqual(malInfo.badges, ["[FF]", "[C3]"]);
    assert.equal(malInfo.text, "a[FF]b[C3](");
    assert.equal(malInfo.taHidden, true);
    assert.equal(malInfo.taLen, 0);
    assert.equal(malInfo.hasWindowButtons, false);
    assert.equal(malInfo.hasClearBtn, false);
    assert.equal(malInfo.stemCount, 0, "Malformed badges must not render vertical stem strikethroughs");
    assert.equal(malInfo.boxCount, 2);
    assert.equal(malInfo.pipCount, 2);
    assert.match(malInfo.decText, /Invalid UTF-8 byte sequence at byte offset 1\./);
    assert.equal(
      malInfo.scopeText.trim(),
      "Checked up to the first invalid sequence (byte 1); the later bytes are shown but not checked.",
    );

    // Click second bad byte badge [C3] directly -> clean label (no duplicate "Byte C3"), clean context, clear layered sentence
    await cdp.evaluate("document.querySelectorAll('[data-role=\"byte-badge\"]')[1].click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-part=\"character-detail\"]')?.hidden && document.querySelector('[data-part=\"character-detail\"]')?.textContent?.includes('the page still marks later ones')",
      "Click second [C3] badge opens character detail with layered sentence",
    );
    const c3Check = await cdp.evaluate("document.querySelector('[data-part=\"character-detail\"]').textContent");
    assert.equal((c3Check.match(/Byte C3/g) ?? []).length, 1, `Duplicate Byte C3 in: ${c3Check}`);
    assert.match(c3Check, /Between b and \(./);
    assert.doesNotMatch(c3Check, /of "/);
    assert.match(
      c3Check,
      /The check stops at the first invalid sequence \(FF, byte 1\); the page still marks later ones\./,
    );
    await checkInvariants("Malformed 1280x800");
    await capture("increment-e-malformed-1280x800");
    await setViewport(1900, 1850);
    await checkInvariants("Malformed 1900x1850");
    await capture("increment-e-malformed-1900x1850");
    await setViewport(390, 844);
    await checkInvariants("Malformed 390x844");
    await capture("increment-e-malformed-390x844");
    await setViewport(1280, 800);

    // --- 2. UTF-16LE file with multiple unpaired surrogates + lossless backing ---
    const u16Bytes = [0xff, 0xfe, 0x41, 0x00, 0x00, 0xd8, 0x42, 0x00, 0x00, 0xdc, 0x43, 0x00];
    await uploadBytes(u16Bytes, "multi-surrogates.bin");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"malformed-text\"]')?.textContent?.includes('A[00D8]B[00DC]C') && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('byte offset 4')",
      "UTF-16LE multi-surrogate file",
    );

    // --- 3. Combining flood F30 (`a` + 10,000 × U+0301) -> folded badge + strictly bounded DOM ---
    const floodUtf8 = [0x61];
    for (let i = 0; i < 10000; i += 1) {
      floodUtf8.push(0xcc, 0x81);
    }
    await uploadBytes(floodUtf8, "flood-10k.txt");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"folded-cluster\"]')?.textContent?.includes('a + 10,000 × U+0301') && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Refused') && Boolean(document.querySelector('.itd-result-alternative')?.textContent?.trim())",
      "10,000 combining marks folded cluster and alternative probe",
    );
    const floodCheck = await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      const stageNodes = document.querySelector('.itd-part.itd-marked-text').querySelectorAll('*').length;
      const badge = document.querySelector('[data-role="folded-cluster"]').textContent;
      const scope = document.querySelector('[data-role="scope-bar"]').textContent;
      const decText = document.querySelector('[data-part="decision"]').textContent;
      const altText = document.querySelector('.itd-result-alternative')?.textContent ?? '';
      return {
        taHidden: ta.hidden,
        taLen: ta.value.length,
        stageNodes,
        badge,
        scope,
        decText,
        altText,
        stemCount: document.querySelectorAll('.itd-text-marker-line').length,
        boxCount: document.querySelectorAll('.itd-span-highlight-box').length,
        pipCount: document.querySelectorAll('.itd-text-marker-pip').length,
      };
    })()`);
    assert.equal(floodCheck.stemCount, 0, "Folded badge must not render a vertical stem strikethrough");
    assert.equal(floodCheck.boxCount, 1);
    assert.equal(floodCheck.pipCount, 1);
    assert.equal(floodCheck.taHidden, true);
    assert.equal(floodCheck.taLen, 0, "Pathological text must never enter textarea");
    assert.ok(floodCheck.stageNodes <= 120, `Expected <= 120 DOM nodes, got ${floodCheck.stageNodes}`);
    assert.equal(floodCheck.badge, "a + 10,000 × U+0301");
    assert.equal(
      floodCheck.scope.trim(),
      "Repeated mark or jamo sequences are folded for display; all of it is checked.",
    );
    assert.match(
      floodCheck.decText,
      /a carries 10,000 combining acute accents \(U\+0301\) in a row; Excessive combining marks refuses the seventh and later\./,
    );
    assert.doesNotMatch(floodCheck.decText, /Rejected by Excessive combining marks\./);
    assert.match(floodCheck.altText, /Combining accent normalization/);
    await cdp.evaluate("document.querySelector('[data-role=\"folded-cluster\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-part=\"character-detail\"]')?.hidden && document.querySelector('[data-role=\"active-line-reveal\"]')?.textContent?.includes('10,000 × U+0301')",
      "Folded cluster selection shows compact Character Detail & folded Logical order",
    );
    await checkInvariants("Folded 10k marks 1280x800");
    await capture("increment-e-folded-10k-1280x800");
    await setViewport(1900, 1850);
    await checkInvariants("Folded 10k marks 1900x1850");
    await capture("increment-e-folded-10k-1900x1850");
    await setViewport(390, 844);
    await checkInvariants("Folded 10k marks 390x844");
    await capture("increment-e-folded-10k-390x844");
    await setViewport(1280, 800);

    // --- 4. Hangul jamo flood F31 (4,096 × U+1100) ---
    const jamoBytes = [];
    for (let i = 0; i < 4096; i += 1) {
      jamoBytes.push(0xe1, 0x84, 0x80);
    }
    await uploadBytes(jamoBytes, "jamo-4096.txt");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"folded-cluster\"]')?.textContent?.includes('4,096 Hangul jamo') && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted unchanged')",
      "4096 Hangul jamo folded cluster settled",
    );
    await checkInvariants("Folded 4096 Hangul jamo 1280x800");

    // --- 5a. Editable large valid inputs (50 KB prose, 3,000-char URL, 50 KB long line, 220 marked items) + Chromium layout/marker benchmarks ---
    // Recover editable mode via "Custom text" selector option (no "Clear to type" button)
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('[data-role="example-select"]');
      sel.value = "__custom__";
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"malformed-stage\"]')?.hidden === true && !document.querySelector('textarea[data-role=\"text-input\"]')?.hidden",
      "Custom text option restores editable textarea from read-only stage",
    );

    const measureEditablePaste = async (payload, label, expectMarkedMin = 0) => {
      const t = await cdp.evaluate(`(async () => {
        const ta = document.querySelector('textarea[data-role="text-input"]');
        ta.focus();
        const t0 = performance.now();
        ta.setRangeText(${JSON.stringify(payload)}, 0, ta.value.length, 'start');
        ta.scrollTop = 0;
        ta.dispatchEvent(new Event('input', { bubbles: true }));
        while (!document.querySelector('[data-part="decision"]')?.textContent || document.querySelector('[data-part="decision"]').textContent.includes('Checking')) {
          await new Promise((r) => setTimeout(r, 15));
        }
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
        const tDone = performance.now();
        return {
          totalMs: Math.round((tDone - t0) * 10) / 10,
          taHidden: ta.hidden,
          taLen: ta.value.length,
          malHidden: document.querySelector('[data-role="malformed-stage"]')?.hidden ?? true,
          scopeHidden: document.querySelector('[data-role="scope-bar"]')?.hidden ?? true,
          scopeText: document.querySelector('[data-role="scope-bar"]')?.textContent ?? '',
          markerPins: document.querySelectorAll('button.itd-text-marker').length,
          decisionText: document.querySelector('[data-part="decision"]')?.textContent ?? '',
          markedListText: document.querySelector('[data-role="marked-list"]')?.textContent ?? '',
        };
      })()`);
      assert.equal(t.taHidden, false, `${label}: valid text must remain editable in textarea`);
      assert.equal(t.malHidden, true, `${label}: read-only stage must stay hidden`);
      assert.equal(t.taLen, payload.length, `${label}: textarea length mismatch`);
      if (expectMarkedMin > 0) {
        assert.ok(t.markerPins >= expectMarkedMin, `${label}: expected >= ${expectMarkedMin} visible pins, got ${t.markerPins}`);
      }
      console.log(`BENCH ${label}: ${t.totalMs} ms (${payload.length} chars, ${t.markerPins} visible overlay markers, scope=${JSON.stringify(t.scopeText)})`);
      return t;
    };

    const chunk50 = "Documentation paragraph with plain English prose and café.\n";
    let prose50kb = "Opening line with a zero-width\u200Bspace for inspection.\n" + chunk50.repeat(860);
    prose50kb += "Tail line of normal prose.\n";
    const proseBench = await measureEditablePaste(prose50kb, "50kb-valid-prose", 1);
    assert.equal(proseBench.scopeHidden, true, `Fully checked & displayed valid 50 KB prose hides scope bar (got: ${proseBench.scopeText})`);
    // Verify live editing works inside the 50 KB valid document
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setRangeText(' Edited.', ta.value.length, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('textarea[data-role=\"text-input\"]').value.endsWith('Edited.') && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted with 1 repair')",
      "Live typing and re-evaluation settle inside 50 KB editable textarea",
    );
    const prose50Check = await cdp.evaluate(`({
      decText: document.querySelector('[data-part="decision"]').textContent,
      storedText: document.querySelector('[data-role="stored-text"]')?.textContent ?? '',
      stemCount: document.querySelectorAll('.itd-text-marker-line').length,
      boxCount: document.querySelectorAll('.itd-span-highlight-box').length,
    })`);
    assert.ok(prose50Check.stemCount >= 1, "Zero-width ZWSP marker must keep its vertical stem");
    assert.equal(prose50Check.boxCount, 0);
    assert.doesNotMatch(prose50Check.decText, /Documentat/, "Repair summary must not bleed onto next line");
    assert.match(prose50Check.storedText, /^Line 1: Opening line with a zero-widthspace for inspection\./);
    assert.match(prose50Check.storedText, /862 unchanged lines/);
    await checkInvariants("Editable 50 KB prose 1280x800");
    await capture("increment-e-50kb-editable-1280x800");
    await setViewport(1900, 1850);
    await checkInvariants("Editable 50 KB prose 1900x1850");
    await capture("increment-e-50kb-editable-1900x1850");
    await setViewport(390, 844);
    await checkInvariants("Editable 50 KB prose 390x844");
    await capture("increment-e-50kb-editable-390x844");
    await setViewport(1280, 800);

    const url3k = `See https://example.com/${"a".repeat(2980)}?x=1 and note\u200Bbook.`;
    const urlBench = await measureEditablePaste(url3k, "3k-unbroken-url", 0);
    assert.equal(urlBench.scopeHidden, true);
    assert.match(urlBench.decisionText, /Accepted with 1 repair/);
    const urlReveal = await cdp.evaluate("document.querySelector('[data-role=\"active-line-reveal\"]').textContent");
    assert.ok(urlReveal.length < 120, `Expected compact Logical order around active marker, got len=${urlReveal.length}: ${urlReveal}`);
    assert.match(urlReveal, /\?x=1 and note/);
    await checkInvariants("Editable 3,000-char URL 1280x800");
    await capture("increment-e-3k-url-editable-1280x800");
    await setViewport(1900, 1850);
    await checkInvariants("Editable 3,000-char URL 1900x1850");
    await capture("increment-e-3k-url-editable-1900x1850");
    await setViewport(390, 844);
    await checkInvariants("Editable 3,000-char URL 390x844");
    await capture("increment-e-3k-url-editable-390x844");
    await setViewport(1280, 800);

    const longLine50kb = `lead\u200B${"x".repeat(50000)}tail`;
    await measureEditablePaste(longLine50kb, "50kb-single-unbroken-line", 1);

    const manyMarked = Array.from({ length: 220 }, (_, i) => `item${i}\u200Bword`).join(" ");
    const manyBench = await measureEditablePaste(manyMarked, "220-marked-zwsp", 1);
    assert.match(manyBench.decisionText, /Accepted with 220 repairs/);
    assert.match(manyBench.markedListText, /64 marked:.*×64/);

    // --- 5b. Large ~120 KB malformed file -> line-aligned windowing, Jump to refusal, scroll windowing, zero Prev/Next buttons ---
    const largeBytes = [];
    const enc = new TextEncoder();
    for (let ln = 1; largeBytes.length < 79990; ln += 1) {
      largeBytes.push(...Array.from(enc.encode(`Clean line ${String(ln).padStart(4, "0")} of normal documentation text.\n`)));
    }
    largeBytes.push(...Array.from(enc.encode("Invalid byte ")), 0xff, ...Array.from(enc.encode(" inside large file.\n")));
    for (let ln = 2000; largeBytes.length < 120000; ln += 1) {
      largeBytes.push(...Array.from(enc.encode(`Trailing line ${ln} of normal documentation text.\n`)));
    }
    await uploadBytes(largeBytes, "large-120kb-malformed.bin");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"jump-refusal\"]') !== null && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Refused')",
      "120 KB malformed file displays bounded window with Jump to refusal",
    );
    const largeInit = await cdp.evaluate(`({
      scope: document.querySelector('[data-role="scope-bar"]').textContent,
      badge: document.querySelector('[data-role="source-badge"]').textContent,
      decText: document.querySelector('[data-part="decision"]').textContent,
      jumpLabel: document.querySelector('[data-role="jump-refusal"]')?.textContent ?? '',
      hasWindowButtons: Boolean(
        document.querySelector('[data-role="window-prev"], [data-role="window-next"]'),
      ),
      firstLineText: document.querySelector('[data-role="malformed-text"]')?.textContent?.slice(0, 40) ?? '',
    })`);
    assert.equal(largeInit.hasWindowButtons, false);
    assert.match(largeInit.badge, /isn't valid UTF-8, so it can't be edited here/);
    assert.doesNotMatch(largeInit.badge, /read-only malformed view/);
    assert.match(largeInit.decText, /byte offset 80,007\./);
    assert.match(largeInit.scope, /^Showing lines 1–/);
    assert.match(largeInit.scope, /Checked up to the first invalid sequence/);
    assert.equal(largeInit.jumpLabel, "Jump to refusal");
    assert.ok(largeInit.firstLineText.startsWith("Clean line 0001 "), `Unexpected window start: ${largeInit.firstLineText}`);

    // Click Jump to refusal -> shifts line-aligned display window to ~byte 80,000 and selects [FF]
    await cdp.evaluate("document.querySelector('[data-role=\"jump-refusal\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-part=\"character-detail\"]')?.hidden && !document.querySelector('[data-role=\"scope-bar\"]')?.textContent?.startsWith('Showing lines 1–') && document.querySelectorAll('.itd-neighbor-cell').length === 3",
      "Jump to refusal shifts line-aligned window to late [FF] and opens detail with neighbors",
    );
    const largeJumped = await cdp.evaluate(`({
      scope: document.querySelector('[data-role="scope-bar"]').textContent,
      detailText: document.querySelector('[data-part="character-detail"]').textContent,
      firstLineText: document.querySelector('[data-role="malformed-text"]')?.textContent?.slice(0, 32) ?? '',
    })`);
    assert.doesNotMatch(largeJumped.scope, /^Showing lines 1–/);
    assert.match(largeJumped.detailText, /Invalid UTF-8 byte sequence/);
    assert.match(largeJumped.detailText, /byte offset 80,007/);
    assert.match(largeJumped.firstLineText, /^Clean line \d{4} /, `Jumped window must align to line start, got: ${largeJumped.firstLineText}`);
    await checkInvariants("Large windowed malformed file jumped 1280x800");
    await capture("increment-e-windowed-1280x800");
    await setViewport(1900, 1850);
    await checkInvariants("Large windowed malformed file jumped 1900x1850");
    await capture("increment-e-windowed-1900x1850");
    await setViewport(390, 844);
    await checkInvariants("Large windowed malformed file jumped 390x844");
    await capture("increment-e-windowed-390x844");
    await setViewport(1280, 800);

    // Scrolling to bottom of read-only viewport automatically shifts the display window forward
    await cdp.evaluate(`(() => {
      const scroller = document.querySelector('[data-role="malformed-text"]');
      scroller.scrollTop = scroller.scrollHeight - scroller.clientHeight;
      scroller.dispatchEvent(new Event('scroll'));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"scope-bar\"]')?.textContent !== " + JSON.stringify(largeJumped.scope),
      "Scroll follow updates display window cleanly",
    );

    // --- 6. Recover editable mode via "Custom text", Repair Conflict (`e\u200B\u0301`), & NO "Custom text" badge ---
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('[data-role="example-select"]');
      sel.value = "__custom__";
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"malformed-stage\"]')?.hidden === true && !document.querySelector('textarea[data-role=\"text-input\"]').hidden && document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "Custom text dropdown transition from large malformed file -> empty",
    );

    // Check explicit transition: empty -> repair conflict `e\u200B\u0301`
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setRangeText('e\\u200B\\u0301', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('The policy refuses instead of guessing.')",
      "Data-driven repair conflict explanation",
    );
    const rcCheck = await cdp.evaluate(`({
      text: document.querySelector('[data-part="decision"]').textContent,
      badgeHidden: document.querySelector('[data-role="source-badge"]')?.hidden ?? true,
      badgeText: document.querySelector('[data-role="source-badge"]')?.textContent ?? '',
    })`);
    assert.equal(rcCheck.badgeHidden, true, `Unexpected typed source badge: ${rcCheck.badgeText}`);
    assert.match(
      rcCheck.text,
      /Removing the zero-width space \(U\+200B\) would attach the combining acute accent \(U\+0301\) to e, giving é \(U\+00E9\), a different character from what was written\. The policy refuses instead of guessing\./,
    );
    await checkInvariants("Repair conflict 1280x800");
    await capture("increment-e-repair-conflict-1280x800");

    // --- 7. Containment (Req 15): literal HTML + script payload stays inert ---
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setRangeText('<script>window.__xss=1</script><img src=x onerror="window.__xss=2"><b>bold</b> \\u202Eabc', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused')",
      "Literal XSS/script containment evaluated",
    );
    const xssCheck = await cdp.evaluate(`({
      xssVal: window.__xss ?? null,
      injectedImgs: document.querySelectorAll('.itd-part img').length,
      injectedB: document.querySelectorAll('.itd-part b').length,
    })`);
    assert.equal(xssCheck.xssVal, null);
    assert.equal(xssCheck.injectedImgs, 0);
    assert.equal(xssCheck.injectedB, 0);
    await checkInvariants("Containment XSS + Bidi 1280x800");

    // --- 8. Example #7 (`emoji-in-text`): family single marker, flag, wording fixes ---
    await selectExample(
      "emoji-in-text",
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged') && document.querySelector('.itd-marked-list').textContent.includes('Family emoji')",
    );
    const famCheck = await cdp.evaluate(`({
      btnCount: document.querySelectorAll('.itd-marked-item-btn').length,
      text: Array.from(document.querySelectorAll('.itd-marked-item-btn')).map((b) => b.textContent).join('|'),
      pinCount: document.querySelectorAll('button.itd-text-marker').length,
    })`);
    assert.equal(famCheck.btnCount, 1);
    assert.equal(famCheck.pinCount, 1);
    assert.match(famCheck.text, /Family emoji \(woman, woman, girl, boy\)/);

    // Switch Emoji -> Refuse: verify 3 per-cluster marks, wording + diff colon + GitHub link at 3 viewports!
    await cdp.evaluate(`(() => {
      const det = document.querySelector('[data-role="other-rules"]');
      det.open = true;
      const sel = document.querySelector('select[data-rule-id="emoji@1"]');
      sel.value = 'reject';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes(\"Emoji rule refuses emoji.\")",
      "Emoji refusal with updated non-redundant wording",
    );
    const emojiCheck = await cdp.evaluate(`({
      decText: document.querySelector('[data-part="decision"]').textContent,
      diffText: document.querySelector('[data-role="policy-diff-text"]').textContent,
      btnTexts: Array.from(document.querySelectorAll('.itd-marked-item-btn')).map((b) => b.textContent),
      pinCount: document.querySelectorAll('button.itd-text-marker').length,
      stemCount: document.querySelectorAll('.itd-text-marker-line').length,
      boxCount: document.querySelectorAll('.itd-span-highlight-box').length,
      pipCount: document.querySelectorAll('.itd-text-marker-pip').length,
      docHref: document.querySelector('[data-rule-row="emoji@1"] a.itd-doc-link')?.getAttribute('href') ?? '',
      docText: document.querySelector('[data-rule-row="emoji@1"] a.itd-doc-link')?.textContent ?? '',
    })`);
    assert.equal(emojiCheck.btnTexts.length, 3);
    assert.equal(emojiCheck.pinCount, 3);
    assert.equal(emojiCheck.stemCount, 0, "Emoji boxes must not render vertical stem strikethroughs");
    assert.equal(emojiCheck.boxCount, 3);
    assert.equal(emojiCheck.pipCount, 3);
    assert.match(emojiCheck.decText, /😀 Grinning face is an emoji, and this field's Emoji rule refuses emoji\./);
    assert.doesNotMatch(emojiCheck.decText, /Rejected by Emoji\./);
    assert.equal(emojiCheck.diffText, "Multiline prose, plus Emoji: refuse");
    assert.equal(
      emojiCheck.docHref,
      "https://github.com/eliask/integrity/blob/master/text-policy/docs/policies.md#emoji-matching",
    );
    assert.equal(emojiCheck.docText, "Emoji matching rules");
    await checkInvariants("Emoji refused + doc link 1280x800");
    await capture("increment-e-emoji-refused-1280x800");
    await setViewport(1900, 1850);
    await checkInvariants("Emoji refused + doc link 1900x1850");
    await capture("increment-e-emoji-refused-1900x1850");
    await setViewport(390, 844);
    await checkInvariants("Emoji refused + doc link 390x844");
    await capture("increment-e-emoji-refused-390x844");
    await setViewport(1280, 800);

    // --- 8b. Repertoire / pack refusals must also group marks per visible grapheme cluster ---
    await cdp.evaluate("document.querySelector('[data-role=\"reset-policy\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-role=\"reset-policy\"]') && document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "Policy reset before Latin pack emoji check",
    );
    await cdp.evaluate("document.querySelector('[data-role=\"repertoire-mode-btn\"][data-mode=\"pack-union\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('selected packs (Latin)') && document.querySelectorAll('.itd-marked-item-btn').length === 3",
      "Emoji example under Selected packs (Latin) groups into 3 cluster marks",
    );
    const latinEmojiCheck = await cdp.evaluate(`({
      markedText: document.querySelector('[data-role="marked-list"]').textContent,
      btnTexts: Array.from(document.querySelectorAll('.itd-marked-item-btn')).map((b) => b.textContent),
      pinCount: document.querySelectorAll('button.itd-text-marker').length,
      stemCount: document.querySelectorAll('.itd-text-marker-line').length,
      boxCount: document.querySelectorAll('.itd-span-highlight-box').length,
      pipCount: document.querySelectorAll('.itd-text-marker-pip').length,
      revealText: document.querySelector('[data-role="active-line-reveal"]').textContent,
    })`);
    assert.equal(latinEmojiCheck.btnTexts.length, 3);
    assert.equal(latinEmojiCheck.pinCount, 3);
    assert.equal(latinEmojiCheck.stemCount, 0, "Latin-pack emoji boxes must not render vertical stem strikethroughs");
    assert.equal(latinEmojiCheck.boxCount, 3);
    assert.equal(latinEmojiCheck.pipCount, 3);
    assert.match(latinEmojiCheck.markedText, /3 marked:/);
    assert.doesNotMatch(latinEmojiCheck.markedText, /Zero-width joiner|Regional indicator|\bWoman\b/);
    assert.ok(latinEmojiCheck.btnTexts.some((t) => /Grinning face/.test(t)));
    assert.ok(latinEmojiCheck.btnTexts.some((t) => /Family emoji \(woman, woman, girl, boy\)/.test(t)));
    assert.ok(latinEmojiCheck.btnTexts.some((t) => /Flag emoji \(FI\)/.test(t)));
    assert.match(latinEmojiCheck.revealText, /ZWJ/);
    // Click Family emoji mark -> opens detail with constituent scalars and pack explanation
    await cdp.evaluate(`(() => {
      const btn = Array.from(document.querySelectorAll('.itd-marked-item-btn')).find((b) => b.textContent.includes('Family emoji'));
      btn.click();
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').textContent.includes('Excluded by the selected Allowed characters packs.')",
      "Family emoji detail under Latin pack opens",
    );
    const checkDetailHeaderAndLocation = async (vpLabel) => {
      const info = await cdp.evaluate(`(() => {
        const meta = document.querySelector('[data-role="detail-meta"]')?.textContent ?? '';
        const box = (sel) => {
          const r = document.querySelector(sel)?.getBoundingClientRect();
          return r ? { top: r.top, left: r.left, right: r.right, bottom: r.bottom } : null;
        };
        return {
          meta,
          title: box('[data-role="detail-title"]'),
          headingGroup: box('.itd-detail-heading-group'),
          closeBtn: box('[data-role="detail-close"]'),
        };
      })()`);
      assert.match(info.meta, /After "family", before "\(🇫🇮\)"\./, `${vpLabel}: visible cluster location line`);
      assert.doesNotMatch(info.meta, /Between two spaces in "family/, `${vpLabel}: omits misleading family snippet`);
      assert.ok(
        Math.abs(info.closeBtn.top - info.title.top) <= 12,
        `${vpLabel}: close button top (${info.closeBtn.top}) aligns beside title (${info.title.top})`,
      );
      assert.ok(
        info.closeBtn.left >= info.headingGroup.right - 2,
        `${vpLabel}: close button (${info.closeBtn.left}) sits to the right of heading group (${info.headingGroup.right})`,
      );
    };
    await checkInvariants("Emoji under Latin pack 1280x800");
    await checkDetailHeaderAndLocation("1280x800");
    await capture("increment-e-emoji-latin-pack-1280x800");
    await setViewport(1900, 1850);
    await checkInvariants("Emoji under Latin pack 1900x1850");
    await checkDetailHeaderAndLocation("1900x1850");
    await capture("increment-e-emoji-latin-pack-1900x1850");
    await setViewport(390, 844);
    await checkInvariants("Emoji under Latin pack 390x844");
    await checkDetailHeaderAndLocation("390x844");
    await capture("increment-e-emoji-latin-pack-390x844");
    await setViewport(1280, 800);

    // Leading Family emoji under Latin pack -> decision names cluster nicely too
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setRangeText('family \\uD83D\\uDC69\\u200D\\uD83D\\uDC69\\u200D\\uD83D\\uDC67\\u200D\\uD83D\\uDC66', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes(\"Family emoji isn't in the selected packs (Latin).\")",
      "Family emoji cluster headline under Latin pack",
    );
    const famHeadline = await cdp.evaluate(`({
      decText: document.querySelector('[data-part="decision"]').textContent,
      btnCount: document.querySelectorAll('.itd-marked-item-btn').length,
      pinCount: document.querySelectorAll('button.itd-text-marker').length,
    })`);
    assert.equal(famHeadline.btnCount, 1);
    assert.equal(famHeadline.pinCount, 1);

    // Multi-mark combining cluster refused by Latin pack -> 1 mark and 1 diamond
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setRangeText('e\\u0323\\u0301', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes(\"isn't in the selected packs (Latin).\")",
      "Combining-mark cluster under Latin pack settles",
    );
    const combCheck = await cdp.evaluate(`({
      btnCount: document.querySelectorAll('.itd-marked-item-btn').length,
      pinCount: document.querySelectorAll('button.itd-text-marker').length,
      markedText: document.querySelector('[data-role="marked-list"]').textContent,
    })`);
    assert.equal(combCheck.btnCount, 1);
    assert.equal(combCheck.pinCount, 1);
    assert.match(combCheck.markedText, /1 marked:/);

    // Reset policy, then test Japanese + Flag character detail & bytes correspondence
    await cdp.evaluate("document.querySelector('[data-role=\"reset-policy\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-role=\"reset-policy\"]')",
      "Policy reset after emoji check",
    );
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setRangeText('note\\u200Bbook \\uD83C\\uDDEB\\uD83C\\uDDEE \\u3067\\u304D\\u307E\\u3059\\u3002', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair')",
      "Mixed ZWSP + Flag + Japanese prose evaluated",
    );

    // --- 9. Explicit state transitions: refusal -> pass -> empty ---
    await selectExample(
      "hidden-control-copied",
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused')",
    );
    await selectExample(
      "zwsp-inside-word",
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair')",
    );
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setRangeText('', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged') && document.querySelector('.itd-marked-list').textContent.includes('No marked characters')",
      "Refusal -> Pass -> Empty leaves zero stale refusal/marker state",
    );

    // --- 9b. True-position stems (caret-x invariant), boundary grouping & caret/selection/hover exploded line ---
    await selectExample(
      "dense-pasted-excerpt",
      "() => document.querySelectorAll('button.itd-text-marker').length === 7 && document.querySelector('[data-boundary-count=\"2\"]') !== null",
    );
    const stemAlignmentCheck = await cdp.evaluate(`(() => {
      const mirrorNode = document.querySelector('[data-role="text-mirror"]').firstChild;
      const text = mirrorNode.textContent;
      // Independent boundary display-offset ground truth (exact boundary after/at char)
      const boundarySpecs = [
        { label: "line2-zwsp", anchorBefore: text.indexOf("note\\u200Bbook") + 4 },
        { label: "line2-shy", anchorBefore: text.indexOf("hand\\u00ADbook") + 4 },
        { label: "line3-zwsp-wj", anchorBefore: text.indexOf("pass\\u200B\\u2060word") + 4, expectedCount: 2 },
        { label: "line3-zwsp2", anchorBefore: text.indexOf("key\\u200Bword") + 3 },
        { label: "line4-rlo", anchorRunStart: text.indexOf("\\u202Etxt.exe") + 1, runEnd: text.indexOf("\\u202Etxt.exe") + 8 },
      ];
      const expectedXs = boundarySpecs.map((spec) => {
        const r = document.createRange();
        if (typeof spec.anchorRunStart === "number") {
          r.setStart(mirrorNode, spec.anchorRunStart);
          r.setEnd(mirrorNode, spec.runEnd);
          const rect = r.getBoundingClientRect();
          return { label: spec.label, x: rect.left, y: rect.top };
        }
        r.setStart(mirrorNode, spec.anchorBefore - 1);
        r.setEnd(mirrorNode, spec.anchorBefore);
        const rect = r.getBoundingClientRect();
        return { label: spec.label, x: rect.right, y: rect.top };
      });
      const stems = Array.from(document.querySelectorAll('button.itd-text-marker:not(.is-boxed)')).map((btn) => {
        const lineRect = btn.querySelector('.itd-text-marker-line').getBoundingClientRect();
        return {
          id: btn.getAttribute('data-marker-id'),
          count: Number(btn.getAttribute('data-boundary-count') || '1'),
          pipText: btn.querySelector('.itd-text-marker-pip')?.textContent ?? '',
          x: (lineRect.left + lineRect.right) / 2,
          y: lineRect.top,
        };
      });
      return { expectedXs, stems };
    })()`);
    assert.equal(stemAlignmentCheck.stems.length, 5, "5 distinct zero-width boundary stems on dense-pasted-excerpt");
    for (let i = 0; i < stemAlignmentCheck.expectedXs.length; i += 1) {
      const exp = stemAlignmentCheck.expectedXs[i];
      const match = stemAlignmentCheck.stems.find(
        (s) => Math.abs(s.y - exp.y) <= 16 && Math.abs(s.x - exp.x) <= 1.0,
      );
      assert.ok(
        match,
        `Stem ${exp.label} expected near x=${exp.x.toFixed(2)}, stems=${JSON.stringify(stemAlignmentCheck.stems)}`,
      );
    }
    const groupedStem = stemAlignmentCheck.stems.find((s) => s.count === 2);
    assert.ok(groupedStem && groupedStem.pipText === "2", "Shared boundary renders single stem with '2' pip");

    // Click grouped count-2 boundary stem -> selects first mark at boundary (ZWSP)
    await cdp.evaluate("document.querySelector('[data-boundary-count=\"2\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-part=\"character-detail\"]')?.hidden && document.querySelector('[data-role=\"detail-title\"]')?.textContent?.includes('Zero-width space')",
      "Clicking grouped boundary stem selects first mark (ZWSP)",
    );

    // Caret click on line 4 -> exploded line moves to Line 4; ArrowUp -> Line 3; selection inside Line 3 highlights pass + ZWSP + WJ + word; hover plain line 1 -> no change
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      const line4Pos = ta.value.indexOf("Page\\u00A04");
      ta.focus();
      ta.setSelectionRange(line4Pos, line4Pos);
      ta.dispatchEvent(new Event("click", { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"active-line-reveal\"]').textContent.includes('Line 4 (logical order)')",
      "Caret click moves exploded line to Line 4",
    );
    await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "ArrowUp", code: "ArrowUp", windowsVirtualKeyCode: 38 });
    await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "ArrowUp", code: "ArrowUp", windowsVirtualKeyCode: 38 });
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"active-line-reveal\"]').textContent.includes('Line 3 (logical order)')",
      "ArrowUp moves exploded line to Line 3",
    );
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      const s = ta.value.indexOf("pass\\u200B\\u2060word");
      const e = s + "pass\\u200B\\u2060word".length;
      ta.setSelectionRange(s, e);
      ta.dispatchEvent(new Event("select", { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"reveal-selection\"]')?.textContent?.includes('passZWSPWJword')",
      "Single-line selection highlights pass + ZWSP + WJ + word in exploded line",
    );
    const selCheck = await cdp.evaluate(`({
      revealLabel: document.querySelector('.itd-active-line-label').textContent,
      highlightText: document.querySelector('[data-role="reveal-selection"]').textContent,
      tokensInSel: Array.from(document.querySelectorAll('[data-role="reveal-selection"] .itd-reveal-token')).map((t) => t.textContent),
    })`);
    assert.deepEqual(selCheck.tokensInSel, ["ZWSP", "WJ"]);
    await checkInvariants("Dense Line 3 selection highlight 1280x800");
    await capture("increment-e-dense-selection-1280x800");

    // Plain text hover on Line 1 must NOT move active line off Line 3
    await cdp.evaluate(`(() => {
      const stage = document.querySelector('[data-role="text-stage"]');
      const r = stage.getBoundingClientRect();
      stage.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: r.left + 20, clientY: r.top + 12 }));
      stage.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false, clientX: r.left + 20, clientY: r.top + 12 }));
    })()`);
    const hoverReveal = await cdp.evaluate("document.querySelector('.itd-active-line-label').textContent");
    assert.equal(hoverReveal, "Line 3 (logical order)", "Plain text hover must not change active line");

    // Read-only stage click on multiline malformed upload switches exploded line cleanly
    await uploadBytes(
      [0x61, 0xff, 0x62, 0x0a, 0x63, 0xe2, 0x80, 0x8b, 0x64],
      "multiline-bad.bin",
    );
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"malformed-text\"]')?.textContent?.includes('a[FF]b') && document.querySelector('[data-role=\"active-line-reveal\"]')?.textContent?.includes('Line 1 (logical order)')",
      "Multiline malformed upload ready",
    );
    await cdp.evaluate(`(() => {
      const el = document.querySelector('[data-role="malformed-text"]');
      const r = el.getBoundingClientRect();
      const lh = parseFloat(getComputedStyle(el).lineHeight) || 24;
      el.dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: r.left + 24, clientY: r.top + lh * 1.4 }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"active-line-reveal\"]')?.textContent?.includes('Line 2 (logical order)')",
      "Clicking line 2 in read-only stage moves exploded line to Line 2",
    );

    // Also verify standalone line-start RLO stem in bidi-override-filename sits at line start within 1px
    await selectExample(
      "bidi-override-filename",
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Direction controls')",
    );
    const rloStemCheck = await cdp.evaluate(`(() => {
      const mirrorNode = document.querySelector('[data-role="text-mirror"]').firstChild;
      const runRange = document.createRange();
      runRange.setStart(mirrorNode, 1);
      runRange.setEnd(mirrorNode, mirrorNode.textContent.length);
      const expX = runRange.getBoundingClientRect().left;
      const stem = document.querySelector('button.itd-text-marker:not(.is-boxed) .itd-text-marker-line').getBoundingClientRect();
      const stemX = (stem.left + stem.right) / 2;
      return { expX, stemX, diff: Math.abs(stemX - expX) };
    })()`);
    assert.ok(rloStemCheck.diff <= 1.0, `Line-start RLO stem must align with visual start of run (diff=${rloStemCheck.diff})`);

    // --- 10. Real WASM Incomplete verdict ("Could not finish") inside full page header/footer layout ---
    const incPageHtml = `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Incomplete budget test</title>
  <link rel="stylesheet" href="${originPrefix}text-policy/styles.css">
</head>
<body class="itd-page">
  <div id="mount-root" class="itd-page-shell">
    <header class="itd-page-header">
      <div class="itd-header-inner">
        <a class="itd-back-link" href="../">Integrity</a>
        <h1 class="itd-page-title">Text policy debugger</h1>
      </div>
    </header>
    <main class="itd-layout">
      <div class="itd-slot-policy-head" data-slot="policy-head"></div>
      <div class="itd-main-surface" aria-label="Inspected text and result">
        <div data-slot="marked-text"></div>
        <div data-slot="character-detail"></div>
        <div data-slot="decision"></div>
      </div>
      <div class="itd-slot-policy-rules" data-slot="policy-rules"></div>
    </main>
    <footer class="itd-page-footer" data-slot="footer"></footer>
  </div>
  <script type="module">
    window.__INTEGRITY_DISABLE_AUTOBOOT__ = true;
    import { mountDebuggerPage, getSharedEngineClient } from "${originPrefix}text-policy/app.mjs";
    const client = getSharedEngineClient({ workerUrl: "${originPrefix}text-policy/worker.mjs" });
    const app = mountDebuggerPage(document.getElementById("mount-root"), {
      client,
      sessionId: "inc-budget-test",
      initialText: "Plain text long enough to exhaust tiny checking work budget immediately",
      coreBudgetOverride: {
        input_bytes: "65536",
        output_bytes: "65536",
        working_storage_bytes: "65536",
        work: "5",
        optional_work: "0",
        optional_storage_bytes: "0",
      },
    });
    await app.init();
    window.__INC_READY__ = true;
  </script>
</body>
</html>`;
    await cdp.send("Page.navigate", { url: `${originPrefix}text-policy/` });
    await cdp.evaluate(`(() => {
      document.open();
      document.write(${JSON.stringify(incPageHtml)});
      document.close();
    })()`);
    await cdp.waitFor(
      "() => window.__INC_READY__ === true && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Could not finish')",
      "Real WASM incomplete verdict via tiny coreBudgetOverride",
    );
    const incCheck = await cdp.evaluate(`({
      decText: document.querySelector('[data-part="decision"]').textContent,
      markedHidden: document.querySelector('[data-role="marked-list"]')?.hidden ?? true,
      markedText: document.querySelector('[data-role="marked-list"]').textContent,
      rulesEmptyText: document.querySelector('[data-part="policy-rules"]').textContent,
      scopeHidden: document.querySelector('[data-role="scope-bar"]')?.hidden ?? true,
      scopeText: document.querySelector('[data-role="scope-bar"]')?.textContent ?? '',
    })`);
    assert.match(incCheck.decText, /Could not finish/);
    assert.match(incCheck.decText, /than the page's checking limit allows/i);
    assert.doesNotMatch(incCheck.markedText, /No marked characters/i);
    assert.doesNotMatch(incCheck.markedText, /UTF-16 units/);
    assert.equal(incCheck.markedHidden, true, "Incomplete state must hide redundant marked-list strip");
    assert.equal(incCheck.scopeHidden, true, "Incomplete unwindowed state must hide redundant scope bar");
    assert.match(incCheck.rulesEmptyText, /Checking ran out of allowed steps/);
    await checkInvariants("Incomplete Could not finish 1280x800");
    await capture("increment-e-incomplete-1280x800");
    await setViewport(1900, 1850);
    await checkInvariants("Incomplete Could not finish 1900x1850");
    await capture("increment-e-incomplete-1900x1850");
    await setViewport(390, 844);
    await checkInvariants("Incomplete Could not finish 390x844");
    await capture("increment-e-incomplete-390x844");
    await setViewport(1280, 800);

    // This host has no other-rules slot, so the full rule list stays inside the disclosure.
    await cdp.evaluate("document.querySelector('[data-role=\"other-rules\"] > summary').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"policy-other-rules\"]')?.hidden === false",
      "Unplaced Other rules list opens in place",
    );
    const unplaced = await cdp.evaluate(`(() => {
      const region = document.querySelector('[data-part="policy-other-rules"]');
      const rules = document.querySelector('[data-part="policy-rules"]').getBoundingClientRect();
      const r = region.getBoundingClientRect();
      return {
        inDisclosure: region.parentElement === document.querySelector('[data-role="other-rules"]'),
        withinRulesPart: r.left >= rules.left && r.right <= rules.right && r.bottom <= rules.bottom,
        selects: region.querySelectorAll('select.itd-rule-action-select').length,
      };
    })()`);
    assert.deepEqual(
      { inDisclosure: unplaced.inDisclosure, withinRulesPart: unplaced.withinRulesPart },
      { inDisclosure: true, withinRulesPart: true },
    );
    assert.ok(unplaced.selects > 0, "Unplaced full rule list must still offer rule actions");
    await checkInvariants("Unplaced Other rules open 1280x800");

    for (const ev of cdp.events) {
      if (ev.method === "Runtime.exceptionThrown") {
        pageErrors.push(JSON.stringify(ev.params));
      } else if (ev.method === "Network.loadingFailed") {
        failedUrls.push(JSON.stringify(ev.params));
      } else if (ev.method === "Network.responseReceived" && ev.params.response?.status >= 400) {
        failedUrls.push(`${ev.params.response.status} ${ev.params.response.url}`);
      }
    }
    assert.deepEqual(pageErrors, [], `Page exceptions: ${pageErrors.join("; ")}`);
    assert.deepEqual(failedUrls, [], `HTTP failures: ${failedUrls.join("; ")}`);
  } finally {
    await cdp?.close();
    server.closeAllConnections?.();
    server.close();
    fs.rmSync(tmpSite, { recursive: true, force: true });
    fs.rmSync(tmpProfile, { recursive: true, force: true });
  }
});

test("Per-cluster marks invariant: across every curated example and Allowed-characters setting, refusal marks match distinct clusters holding findings", async () => {
  const buildDir = fs.mkdtempSync(path.join(os.tmpdir(), "itd-cluster-matrix-"));
  try {
    execFileSync(
      "uv",
      ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", buildDir],
      { cwd: REPO_ROOT, stdio: "pipe" },
    );
    const wasmFile = fs
      .readdirSync(path.join(buildDir, "text-policy/wasm"))
      .find((f) => f.endsWith(".wasm"));
    const wasmBytes = fs.readFileSync(path.join(buildDir, "text-policy/wasm", wasmFile));
    const bridge = await WasmDemoBridge.instantiate(new Uint8Array(wasmBytes));
    const handler = createWasmWorkerHandler({ bridge });
    const client = new DebuggerWorkerClient({
      workerFactory: () => ({
        onmessage: null,
        onerror: null,
        postMessage(msg) {
          const { response, buffers } = handler.handleWithBuffers(msg);
          const reply = buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
          queueMicrotask(() => this.onmessage?.({ data: reply }));
        },
        terminate() {},
      }),
    });

    const capRes = await client.runPrimary({ op: "capabilities" });
    const capabilities = capRes.response.operation.capabilities;
    const composer = new PolicyComposerController(capabilities.catalogue);
    const repertoireSettings = [
      { label: "unrestricted", rep: { mode: "unrestricted" } },
      { label: "latin@1", rep: { mode: "pack-union", packs: ["latin@1"] } },
      { label: "greek-limited@1", rep: { mode: "pack-union", packs: ["greek-limited@1"] } },
      { label: "cyrillic-limited@1", rep: { mode: "pack-union", packs: ["cyrillic-limited@1"] } },
      { label: "cjk-limited@1", rep: { mode: "pack-union", packs: ["cjk-limited@1"] } },
    ];

    for (const ex of CURATED_EXAMPLES) {
      if (ex.kind === "bytes" || ex.text === null) continue;
      const spec = createSpecimen({
        kind: "bytes",
        data: ex.bytes,
        origin: "preset",
        declaredEncoding: "utf-8",
      });
      await client.registerSpecimen(spec);
      const sourceMap = buildSourceMap(spec);
      const anatRes = await client.runSecondary({
        op: "inspect-range",
        key: {
          run: `anat-${ex.id}`,
          worker_epoch: client.workerEpoch,
          specimen: { id: spec.id, revision: spec.revision },
          interpretation: spec.defaultInterpretation,
          provider: capabilities.provider,
          analysis_options: {},
        },
        range: {
          value: `val-${spec.id}-r${spec.revision}-orig`,
          space: `space-${spec.id}-r${spec.revision}-orig`,
          start: 0,
          end: spec.length,
        },
        query: `q-${ex.id}`,
        lenses: ["anatomy", "grapheme", "nfc"],
        budget: {
          work: "524288",
          retained_bytes: "4194304",
          serialized_bytes: "1048576",
          events: 0,
          page_items: 256,
        },
      });
      const anatomyFrame = anatRes.response.operation.frame;
      const clusters = (anatomyFrame?.relations ?? [])
        .filter((r) => r.semantics === "grapheme-cluster")
        .map((r) => r.sources?.[0])
        .filter(Boolean);

      for (const setting of repertoireSettings) {
        composer.selectNamedFieldPreset("prose@1", {
          repertoire: setting.rep,
          rules: {},
          limits: {},
        });
        const compiled = await composer.compile({ client });
        const polBudget = deriveBudgetPolicyForSpecimen(spec).recommendedBudget;
        const evalRes = await client.runPrimary({
          op: "evaluate",
          key: {
            run: `eval-${ex.id}-${setting.label}`,
            worker_epoch: client.workerEpoch,
            specimen: { id: spec.id, revision: spec.revision },
            interpretation: spec.defaultInterpretation,
            provider: capabilities.provider,
            analysis_options: {},
            policy: compiled.policy,
            core_budget: polBudget,
            report_options: {
              counts: true,
              findings: 64,
              observations: 256,
              exclude_plain_whitespace: true,
              refused_candidate: true,
              edit_map: true,
            },
          },
        });
        const evaluationVm = deriveEvaluationViewModel({
          settled: evalRes,
          expectedContext: {
            specimenId: spec.id,
            specimenRevision: spec.revision,
            interpretation: spec.defaultInterpretation,
            policyDigest: compiled.policy.digest,
            providerBuild: capabilities.provider.adapter.build_id,
          },
          policyIsStale: false,
          workerEpoch: client.workerEpoch,
        });
        const base = createInitialState({
          baseFieldId: "prose@1",
          catalogue: capabilities.catalogue,
          catalogueFields: Object.fromEntries(
            (capabilities.catalogue?.fields ?? []).map((f) => [f.id, f]),
          ),
          cataloguePacks: Object.fromEntries(
            (capabilities.catalogue?.packs ?? []).map((p) => [p.id, p]),
          ),
          catalogueRules: Object.fromEntries(
            (capabilities.catalogue?.rules ?? []).map((r) => [r.id, r]),
          ),
        });
        const state = {
          ...base,
          phase: "ready",
          specimen: spec,
          sourceMap,
          policy: compiled.policy,
          repertoire: setting.rep,
          evaluationVm,
          anatomyFrame,
        };
        const vm = deriveFirstScreenViewModel(state);

        if (evaluationVm.verdictKind === "refuse") {
          const findings = evaluationVm.frame?.metadata?.report?.findings ?? [];
          const hasWordSpan = findings.some(
            (f) => f.matcher === "mixed-script-words@1" || !clusters.some((c) => c.start <= f.attribution?.source?.start && f.attribution?.source?.end <= c.end),
          );
          if (!hasWordSpan) {
            const refSpan = evaluationVm.refusalSummary?.attribution?.source;
            const clusterKeys = new Set();
            if (refSpan) {
              const cl = clusters.find((c) => c.start <= refSpan.start && refSpan.end <= c.end);
              clusterKeys.add(cl ? `${cl.start}:${cl.end}` : `${refSpan.start}:${refSpan.end}`);
            }
            for (const f of findings) {
              const s = f.attribution?.source;
              if (!s) continue;
              const cl = clusters.find((c) => c.start <= s.start && s.end <= c.end);
              clusterKeys.add(cl ? `${cl.start}:${cl.end}` : `${s.start}:${s.end}`);
            }
            const refuseMarks = vm.markers.filter((m) => m.kind === "refuse");
            assert.equal(
              refuseMarks.length,
              clusterKeys.size,
              `${ex.id} under ${setting.label}: expected ${clusterKeys.size} cluster refusal marks, got ${refuseMarks.length}`,
            );
          }
        }
      }
    }

    // Visible-cluster context wording check
    const emojiLine = "Status 😀 and family 👩‍👩‍👧‍👦 (🇫🇮)";
    const emojiSpec = createSpecimen({
      kind: "bytes",
      data: new TextEncoder().encode(emojiLine),
      origin: "preset",
    });
    const emojiMap = buildSourceMap(emojiSpec);
    assert.equal(
      buildCompactContextLine(
        emojiMap,
        7,
        11,
        { span: { start: 6, end: 7 }, token: { code_point: 0x20 } },
        { span: { start: 11, end: 12 }, token: { code_point: 0x20 } },
      ),
      'After "Status", before "and family".',
    );
    assert.equal(
      buildCompactContextLine(
        emojiMap,
        23,
        48,
        { span: { start: 22, end: 23 }, token: { code_point: 0x20 } },
        { span: { start: 48, end: 49 }, token: { code_point: 0x20 } },
      ),
      'After "family", before "(🇫🇮)".',
    );
    bridge.dispose();
  } finally {
    fs.rmSync(buildDir, { recursive: true, force: true });
  }
});
