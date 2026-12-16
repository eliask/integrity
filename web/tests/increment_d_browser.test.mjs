import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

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
  const tmpSite = fs.mkdtempSync(path.join(os.tmpdir(), "integrity-inc-d-site-"));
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

  let nextId = 0;
  const pending = new Map();
  const events = [];

  ws.addEventListener("message", (ev) => {
    const msg = JSON.parse(String(ev.data));
    if (msg.id !== undefined) {
      const slot = pending.get(msg.id);
      if (slot) {
        pending.delete(msg.id);
        if (msg.error) slot.reject(new Error(`CDP error ${msg.error.code}: ${msg.error.message}`));
        else slot.resolve(msg.result);
      }
    } else {
      events.push(msg);
    }
  });

  const send = (method, params = {}) =>
    new Promise((resolve, reject) => {
      const id = ++nextId;
      pending.set(id, { resolve, reject });
      ws.send(JSON.stringify({ id, method, params }));
    });

  const evaluate = async (expression) => {
    const res = await send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (res.exceptionDetails) {
      throw new Error(`Page eval exception: ${res.exceptionDetails.text ?? JSON.stringify(res.exceptionDetails)}`);
    }
    return res.result?.value;
  };

  const waitFor = async (predicateExpr, label, timeoutMs = 15000) => {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (await evaluate(`Boolean((${predicateExpr})())`)) return;
      await new Promise((r) => setTimeout(r, 40));
    }
    throw new Error(`Timed out waiting for ${label}`);
  };

  const close = async () => {
    try {
      ws.close();
    } catch {
      // ignore
    }
    if (proc.exitCode === null && proc.signalCode === null) {
      proc.kill("SIGTERM");
      await new Promise((resolve) => {
        const killTimer = setTimeout(() => {
          try {
            proc.kill("SIGKILL");
          } catch {
            // ignore
          }
          resolve();
        }, 2000);
        proc.once("exit", () => {
          clearTimeout(killTimer);
          resolve();
        });
      });
    }
  };

  return { send, evaluate, waitFor, events, close };
}

test("Increment D full Chromium developer workflow: field profiles, Allowed characters packs, Other rules, catalogue docs/examples, Example #5 mixed-script", async (t) => {
  const binPath = findChromiumBinary();
  if (!binPath) {
    t.skip("No Chromium binary available in Playwright cache or PATH");
    return;
  }

  const tmpSite = buildTempSite();
  const tmpProfile = fs.mkdtempSync(path.join(os.tmpdir(), "integrity-inc-d-prof-"));
  const { server, port } = await startStaticServer(tmpSite);
  let cdp = null;

  try {
    cdp = await launchChromiumCdp(binPath, tmpProfile);
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Network.enable");

    const pageErrors = [];
    const failedUrls = [];
    cdp.events.length = 0;

    const originPrefix = `http://127.0.0.1:${port}/`;
    const shotsDir = process.env.INCREMENT_D_SHOTS_DIR
      ? path.resolve(REPO_ROOT, process.env.INCREMENT_D_SHOTS_DIR)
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
        // The policy string is text for text-inspect, so it names versioned IDs by design.
        const policyString = document.querySelector('[data-role="policy-string"]')?.textContent ?? '';
        const appOwnedParts = Array.from(
          document.querySelectorAll('[data-part="decision"], [data-part="policy-head"], [data-part="policy-rules"], [data-part="policy-other-rules"], [data-part="character-detail"], [data-role="marked-list"], footer')
        ).map((n) => n.textContent.replaceAll(policyString, '')).join('\\n');
        const hiddenNonNone = Array.from(document.querySelectorAll('[hidden]'))
          .filter((el) => getComputedStyle(el).display !== 'none')
          .map((el) => el.getAttribute('data-role') || el.className);
        return {
          overflow: document.documentElement.scrollWidth > window.innerWidth,
          scrollWidth: document.documentElement.scrollWidth,
          innerWidth: window.innerWidth,
          hiddenNonNone,
          appOwnedParts,
        };
      })()`);
      assert.equal(info.overflow, false, `Horizontal overflow on ${label}: ${info.scrollWidth} > ${info.innerWidth}`);
      assert.deepEqual(info.hiddenNonNone, [], `[hidden] leaked on ${label}`);
      for (const bp of BANNED_UI_PATTERNS) {
        assert.doesNotMatch(info.appOwnedParts, bp.re, `Banned token "${bp.label}" on ${label}`);
      }
    };

    await setViewport(1280, 800);
    await cdp.send("Page.navigate", { url: `${originPrefix}text-policy/` });
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Accepted with 1 repair') && document.querySelector('[data-role=\"field-selector\"]') !== null",
      "Increment D debugger boot",
    );

    // 0. Check desktop fold: Field policy AND Affects this text are both visible at 1280x800,
    //    and Allowed characters packs stay hidden under "Any writing system".
    const bootLayout = await cdp.evaluate(`({
      packListHidden: document.querySelector('[data-role="pack-list"]').hidden,
      repertoireText: document.querySelector('[data-role="repertoire-control"]').textContent,
      rulesTop: document.querySelector('[data-part="policy-rules"]').getBoundingClientRect().top,
      winHeight: window.innerHeight,
    })`);
    assert.equal(bootLayout.packListHidden, true, "Packs must be hidden until Selected packs applies");
    assert.match(bootLayout.repertoireText, /Allowed characters/);
    assert.ok(bootLayout.rulesTop < bootLayout.winHeight, "Affects this text must start inside 1280x800 fold");
    await checkInvariants("Initial 1280x800");

    // --- 1. Named field profiles: Multiline prose vs Single-line label ---
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setSelectionRange(0, ta.value.length);
      ta.setRangeText('Hello  world\\nnext', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "Prose accepts multi-line double-spaced text",
    );

    // Switch field profile -> Single-line label (keeps current text, refuses LF)
    await cdp.evaluate("document.querySelector('[data-role=\"field-btn\"][data-field-id=\"label@1\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Refused') && document.querySelector('select[data-rule-id=\"line-breaks@1\"]') !== null && document.querySelector('.itd-result-alternative') !== null",
      "Label refuses line break",
    );
    const labelCheck = await cdp.evaluate(`({
      pressed: document.querySelector('[data-role="field-btn"][data-field-id="label@1"]').getAttribute('aria-pressed'),
      alt: document.querySelector('.itd-result-alternative').textContent,
      decText: document.querySelector('[data-part="decision"]').textContent,
    })`);
    assert.equal(labelCheck.pressed, "true");
    assert.match(labelCheck.alt, /Repeated interior spaces/);
    assert.match(labelCheck.decText, /Line breaks are not allowed in this field \(refused by Line breaks\)\./);
    await checkInvariants("Single-line label 1280x800");
    await capture("increment-d-label-1280x800");

    // --- 2. Example #5: Latin word containing a Cyrillic letter ---
    await cdp.evaluate("document.querySelector('[data-role=\"field-btn\"][data-field-id=\"prose@1\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"field-btn\"][data-field-id=\"prose@1\"]').getAttribute('aria-pressed') === 'true'",
      "Return to Multiline prose",
    );
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('[data-role="example-select"]');
      sel.value = 'mixed-script-spoof';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused') && document.querySelector('[data-part=\"decision\"]').textContent.includes('Mixed-script words')",
      "Example #5 mixed-script refusal",
    );
    await cdp.evaluate("document.querySelector('[data-role=\"jump-refusal\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === false && document.querySelector('[data-part=\"character-detail\"]').textContent.includes('Cyrillic')",
      "Mixed-script detail opens with Script info",
    );
    const mixedCheck = await cdp.evaluate(`({
      detail: document.querySelector('[data-part="character-detail"]').textContent,
      decision: document.querySelector('[data-part="decision"]').textContent,
    })`);
    assert.match(mixedCheck.decision, /Latin and Cyrillic/);
    assert.match(mixedCheck.detail, /U\+0430/);
    assert.match(mixedCheck.detail, /Script: Cyrillic/);
    await checkInvariants("Mixed-script Example #5 1280x800");
    await capture("increment-d-mixed-script-1280x800");

    // --- 3. Allowed characters (writing-system packs) & empty-pack fail-closed ---
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('[data-role="example-select"]');
      sel.value = 'hidden-control-copied';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setSelectionRange(0, ta.value.length);
      ta.setRangeText('Greek \\u03B1 text', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "Greek alpha accepted under Any writing system",
    );

    // Switch to Selected packs -> reveals 4 packs, Latin selected, refuses Greek alpha via Allowed characters
    await cdp.evaluate("document.querySelector('[data-role=\"repertoire-mode-btn\"][data-mode=\"pack-union\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-role=\"pack-list\"]')?.hidden && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Refused') && document.querySelector('.itd-result-alternative')?.textContent?.includes('Any writing system')",
      "Selected packs (Latin) refuses Greek alpha and runs Any writing system probe",
    );
    const packCheck = await cdp.evaluate(`({
      packs: Array.from(document.querySelectorAll('[data-role="pack-checkbox"]')).map((c) => ({ id: c.getAttribute('data-pack-id'), checked: c.checked })),
      diffText: document.querySelector('[data-role="policy-diff-text"]').textContent,
      decText: document.querySelector('[data-part="decision"]').textContent,
      affectedRep: document.querySelector('[data-role="repertoire-affected-row"]')?.textContent ?? '',
      hasFakeRepRow: document.querySelector('[data-rule-row="repertoire@1"]') !== null,
    })`);
    assert.equal(packCheck.hasFakeRepRow, false);
    assert.doesNotMatch(packCheck.decText, /Rejected by Repertoire/i);
    assert.deepEqual(packCheck.packs, [
      { id: "latin@1", checked: true },
      { id: "greek-limited@1", checked: false },
      { id: "cyrillic-limited@1", checked: false },
      { id: "cjk-limited@1", checked: false },
    ]);
    assert.equal(packCheck.diffText, "Multiline prose, plus Allowed characters: Latin");
    assert.match(packCheck.decText, /α \(Greek small letter alpha\) isn't in the selected packs \(Latin\)\./);
    assert.match(packCheck.decText, /Switching Allowed characters to Any writing system would accept this text unchanged\./);
    assert.match(packCheck.affectedRep, /Allowed characters/);
    await checkInvariants("Packs refusal 1280x800");
    await capture("increment-d-packs-1280x800");

    await setViewport(1900, 1850);
    await checkInvariants("Packs refusal 1900x1850");
    await capture("increment-d-packs-1900x1850");

    await setViewport(390, 844);
    await checkInvariants("Packs refusal 390x844");
    await capture("increment-d-packs-390x844");
    await setViewport(1280, 800);

    // Adding Greek (limited) admits Greek alpha live!
    await cdp.evaluate(`(() => {
      const cb = document.querySelector('[data-role="pack-checkbox"][data-pack-id="greek-limited@1"]');
      cb.checked = true;
      cb.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged') && document.querySelector('[data-role=\"policy-diff-text\"]')?.textContent?.includes('Greek (limited)')",
      "Adding Greek pack admits Greek alpha",
    );

    // Unchecking BOTH packs must never fall back to unrestricted: must show explicit Policy incomplete error
    await cdp.evaluate(`(() => {
      const cb1 = document.querySelector('[data-role="pack-checkbox"][data-pack-id="latin@1"]');
      cb1.checked = false;
      cb1.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"policy-diff-text\"]')?.textContent === 'Multiline prose, plus Allowed characters: Greek (limited)'",
      "Uncheck Latin leaves Greek only",
    );
    await cdp.evaluate(`(() => {
      const cb2 = document.querySelector('[data-role="pack-checkbox"][data-pack-id="greek-limited@1"]');
      cb2.checked = false;
      cb2.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"repertoire-error\"]') !== null && document.querySelector('[data-part=\"decision\"]').textContent.includes('Policy incomplete')",
      "Empty pack union triggers explicit invalid-policy state without fallback",
    );

    // Reset recovers clean unrestricted Multiline prose
    await cdp.evaluate("document.querySelector('[data-role=\"reset-policy\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"pack-list\"]').hidden === true && document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "Reset after empty-pack error restores unrestricted prose",
    );

    // --- 4. Other rules & single-source examples/docs disclosure ---
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setSelectionRange(0, ta.value.length);
      ta.setRangeText('Hello \\uD83D\\uDE00', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "Emoji text accepted under default prose",
    );

    // Open Other rules from the keyboard: the full list opens as a card grid spanning
    // the page below both columns, and Tab goes from the toggle into it.
    const pressKey = async (key, code, keyCode, text) => {
      await cdp.send("Input.dispatchKeyEvent", {
        type: text ? "keyDown" : "rawKeyDown",
        key,
        code,
        windowsVirtualKeyCode: keyCode,
        text,
      });
      await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key, code, windowsVirtualKeyCode: keyCode });
    };
    await cdp.evaluate("document.querySelector('[data-role=\"other-rules\"] > summary').focus()");
    await pressKey("Enter", "Enter", 13, "\r");
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"policy-other-rules\"]')?.hidden === false",
      "Other rules opens from the keyboard",
    );
    const readRulesGrid = () => cdp.evaluate(`(() => {
      const summary = document.querySelector('[data-role="other-rules"] > summary');
      const region = document.querySelector('[data-part="policy-other-rules"]');
      const main = document.querySelector('.itd-main-surface').getBoundingClientRect();
      const rules = document.querySelector('[data-part="policy-rules"]').getBoundingClientRect();
      const r = region.getBoundingClientRect();
      const cards = Array.from(region.querySelectorAll('.itd-rule-row'));
      return {
        expanded: summary.getAttribute('aria-expanded'),
        controlsRegion: summary.ariaControlsElements?.length === 1 && summary.ariaControlsElements[0] === region,
        insideRulesPart: region.closest('[data-part="policy-rules"]') !== null,
        leftGap: Math.abs(r.left - Math.min(main.left, rules.left)),
        rightGap: Math.abs(r.right - Math.max(main.right, rules.right)),
        belowColumns: r.top >= Math.max(main.bottom, rules.bottom),
        columns: new Set(cards.map((c) => Math.round(c.getBoundingClientRect().left))).size,
        cardCount: cards.length,
        summaryCount: Number(summary.textContent.match(/\\((\\d+)\\)/)?.[1]),
      };
    })()`);
    const grid1280 = await readRulesGrid();
    assert.equal(grid1280.expanded, "true");
    assert.equal(grid1280.controlsRegion, true, "Other rules toggle must control the moved list");
    assert.equal(grid1280.insideRulesPart, false, "Full rule list must leave the right column");
    assert.ok(grid1280.leftGap <= 1 && grid1280.rightGap <= 1, `Full rule list must span both columns: ${JSON.stringify(grid1280)}`);
    assert.equal(grid1280.belowColumns, true, "Full rule list must sit below both columns");
    assert.ok(grid1280.columns >= 2, `Expected at least 2 card columns at 1280px, got ${grid1280.columns}`);
    assert.equal(grid1280.cardCount, grid1280.summaryCount);
    await pressKey("Tab", "Tab", 9);
    const tabTarget = await cdp.evaluate(`(() => {
      const region = document.querySelector('[data-part="policy-other-rules"]');
      return document.activeElement === region.querySelector('select.itd-rule-action-select');
    })()`);
    assert.equal(tabTarget, true, "Tab from Other rules must reach the first rule in the list");
    await checkInvariants("Other rules open 1280x800");

    await setViewport(390, 844);
    const grid390 = await readRulesGrid();
    assert.ok(grid390.leftGap <= 1 && grid390.rightGap <= 1, `Full rule list must span the 390px page: ${JSON.stringify(grid390)}`);
    assert.equal(grid390.columns, 1, "Full rule list must use one card column at 390px");
    await checkInvariants("Other rules open 390x844");
    await setViewport(1280, 800);

    // Check Emoji rule has ONLY Off/Refuse + inspect its Examples & docs disclosure
    await cdp.evaluate(`(() => {
      const emojiDet = document.querySelector('[data-rule-row="emoji@1"] details.itd-doc-disclosure');
      emojiDet.open = true;
    })()`);
    const emojiMeta = await cdp.evaluate(`({
      options: Array.from(document.querySelector('select[data-rule-id="emoji@1"]').options).map((o) => o.value),
      docText: document.querySelector('[data-rule-row="emoji@1"] details.itd-doc-disclosure').textContent,
      docHref: document.querySelector('[data-rule-row="emoji@1"] a.itd-doc-link')?.getAttribute('href') ?? '',
      docLinkText: document.querySelector('[data-rule-row="emoji@1"] a.itd-doc-link')?.textContent ?? '',
    })`);
    assert.deepEqual(emojiMeta.options, ["reject", "off"]);
    assert.equal(
      emojiMeta.docHref,
      "https://github.com/eliask/integrity/blob/master/text-policy/docs/policies.md#emoji-matching",
    );
    assert.equal(emojiMeta.docLinkText, "Emoji matching rules");
    assert.match(emojiMeta.docText, /Copyright/);

    // Toggle Emoji -> Refuse live from Other rules -> stays open/moves to Affects this text + updates diff
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="emoji@1"]');
      sel.value = 'reject';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused') && document.querySelector('[data-role=\"policy-rules-body\"] [data-rule-row=\"emoji@1\"]') !== null",
      "Emoji refusal live from Other rules",
    );
    const emojiAfter = await cdp.evaluate(`({
      diffText: document.querySelector('[data-role="policy-diff-text"]').textContent,
      decText: document.querySelector('[data-part="decision"]').textContent,
      otherOpen: document.querySelector('[data-role="other-rules"]').open,
      listShown: document.querySelector('[data-part="policy-other-rules"]').hidden === false,
    })`);
    assert.equal(emojiAfter.diffText, "Multiline prose, plus Emoji set to Refuse");
    assert.match(emojiAfter.decText, /😀 Grinning face is an emoji, and this field's Emoji rule refuses emoji\./);
    assert.doesNotMatch(emojiAfter.decText, /Rejected by Emoji\./);
    assert.equal(emojiAfter.otherOpen, true, "Other rules <details> stays open across live toggles");
    assert.equal(emojiAfter.listShown, true, "Full rule list stays shown across live toggles");
    await checkInvariants("Other rules emoji refusal 1280x800");
    await capture("increment-d-other-rules-1280x800");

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
