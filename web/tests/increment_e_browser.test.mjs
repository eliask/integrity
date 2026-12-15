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
        return {
          scrollWidth: docEl.scrollWidth,
          innerWidth: window.innerWidth,
          clipped,
          uiCopyText: text,
        };
      })()`);
      assert.equal(
        m.scrollWidth <= m.innerWidth + 1,
        true,
        `${label}: horizontal overflow ${m.scrollWidth} > ${m.innerWidth}`,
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
        taVal: ta.value,
        decText: document.querySelector('[data-part="decision"]').textContent,
        scopeText: document.querySelector('[data-role="scope-bar"]')?.textContent ?? '',
        markedBtns: Array.from(document.querySelectorAll('.itd-marked-item-btn')).map((b) => b.textContent),
      };
    })()`);
    assert.deepEqual(malInfo.tokens, ["a", "[FF]", "b", "[C3]", "("]);
    assert.deepEqual(malInfo.badges, ["[FF]", "[C3]"]);
    assert.equal(malInfo.text, "a[FF]b[C3](");
    assert.equal(malInfo.taHidden, true);
    assert.equal(malInfo.taVal, "");
    assert.match(malInfo.decText, /Invalid UTF-8 byte sequence at byte offset 1\./);
    assert.match(malInfo.scopeText, /Accepted:\s*5 bytes/);
    assert.match(malInfo.scopeText, /Evaluated:\s*Stopped at first invalid sequence \(byte 1\)/);

    // Click second bad byte badge [C3] directly -> explains layered scan clearly
    await cdp.evaluate("document.querySelectorAll('[data-role=\"byte-badge\"]')[1].click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-part=\"character-detail\"]')?.hidden && document.querySelector('[data-part=\"character-detail\"]')?.textContent?.includes('FF at byte 1')",
      "Click second [C3] badge opens character detail with layered sentence",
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
      "() => document.querySelector('[data-role=\"folded-cluster\"]')?.textContent?.includes('a + 10,000 × U+0301') && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Refused')",
      "10,000 combining marks folded cluster",
    );
    const floodCheck = await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      const stageNodes = document.querySelector('.itd-part.itd-marked-text').querySelectorAll('*').length;
      const badge = document.querySelector('[data-role="folded-cluster"]').textContent;
      const scope = document.querySelector('[data-role="scope-bar"]').textContent;
      return {
        taHidden: ta.hidden,
        taLen: ta.value.length,
        stageNodes,
        badge,
        scope,
      };
    })()`);
    assert.equal(floodCheck.taHidden, true);
    assert.equal(floodCheck.taLen, 0, "Pathological text must never enter textarea");
    assert.ok(floodCheck.stageNodes <= 120, `Expected <= 120 DOM nodes, got ${floodCheck.stageNodes}`);
    assert.equal(floodCheck.badge, "a + 10,000 × U+0301");
    assert.match(floodCheck.scope, /Accepted:\s*20,001 bytes/);
    assert.match(floodCheck.scope, /Full input \(20,001 bytes\)/);
    assert.match(floodCheck.scope, /All 20,001 bytes \(long sequences folded\)/);
    await cdp.evaluate("document.querySelector('[data-role=\"folded-cluster\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-part=\"character-detail\"]')?.hidden",
      "Folded cluster selection shows compact Character Detail",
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
      "() => document.querySelector('[data-role=\"folded-cluster\"]')?.textContent?.includes('4,096 Hangul jamo')",
      "4096 Hangul jamo folded cluster",
    );
    await checkInvariants("Folded 4096 Hangul jamo 1280x800");

    // --- 5. Large 120 KB valid prose file with hidden U+0003 near byte 80,000 -> windowing + Jump to refusal ---
    const largeLine = "Clean line of normal documentation text.\n";
    const lineBytes = Array.from(new TextEncoder().encode(largeLine));
    const largeBytes = [];
    while (largeBytes.length < 79990) {
      largeBytes.push(...lineBytes);
    }
    largeBytes.push(...Array.from(new TextEncoder().encode("Secret \x03 control here.\n")));
    while (largeBytes.length < 120000) {
      largeBytes.push(...lineBytes);
    }
    await uploadBytes(largeBytes, "large-120kb.txt");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"window-next\"]') !== null && document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('Refused')",
      "120 KB windowed file evaluated in full and displays bounded window",
    );
    const largeInit = await cdp.evaluate(`({
      scope: document.querySelector('[data-role="scope-bar"]').textContent,
      jumpLabel: document.querySelector('[data-role="jump-refusal"]')?.textContent ?? '',
    })`);
    assert.match(largeInit.scope, /Full input \(/);
    assert.match(largeInit.scope, /bytes 0–/);
    assert.equal(largeInit.jumpLabel, "Jump to refusal");

    // Click Jump to refusal -> shifts display window to ~byte 80,000 and selects U+0003!
    await cdp.evaluate("document.querySelector('[data-role=\"jump-refusal\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('[data-part=\"character-detail\"]')?.hidden && !document.querySelector('[data-role=\"window-prev\"]')?.disabled",
      "Jump to refusal shifts window to late U+0003 and opens detail",
    );
    const largeJumped = await cdp.evaluate(`({
      scope: document.querySelector('[data-role="scope-bar"]').textContent,
      detailText: document.querySelector('[data-part="character-detail"]').textContent,
    })`);
    assert.doesNotMatch(largeJumped.scope, /bytes 0–/);
    assert.match(largeJumped.detailText, /U\+0003/);
    await checkInvariants("Large windowed file jumped 1280x800");
    await capture("increment-e-windowed-1280x800");
    await setViewport(1900, 1850);
    await checkInvariants("Large windowed file jumped 1900x1850");
    await capture("increment-e-windowed-1900x1850");
    await setViewport(390, 844);
    await checkInvariants("Large windowed file jumped 390x844");
    await capture("increment-e-windowed-390x844");
    await setViewport(1280, 800);

    // Next/Previous window navigation works cleanly
    await cdp.evaluate("document.querySelector('[data-role=\"window-prev\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"scope-bar\"]')?.textContent?.includes('bytes ')",
      "Previous window click updates displayed range",
    );

    // --- 6. Transition large -> small & Repair Conflict (`e\u200B\u0301`) ---
    await cdp.evaluate("document.querySelector('[data-role=\"clear-malformed\"]').click()");
    await cdp.waitFor(
      "() => !document.querySelector('textarea[data-role=\"text-input\"]').hidden && document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "Large windowed file -> Clear to empty",
    );

    // Check explicit transition: empty -> repair conflict `e\u200B\u0301`
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.focus();
      ta.setRangeText('e\\u200B\\u0301', 0, ta.value.length, 'end');
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]')?.textContent?.includes('conflicting policy repairs')",
      "Repair conflict explanation",
    );
    const rcText = await cdp.evaluate("document.querySelector('[data-part=\"decision\"]').textContent");
    assert.match(rcText, /accent attaches to/i);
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

    // --- 8. Example #7 (`emoji-in-text`): family single marker (3 joiners), flag, wording fixes ---
    await selectExample(
      "emoji-in-text",
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged') && document.querySelector('.itd-marked-list').textContent.includes('3 joiners')",
    );
    const famCheck = await cdp.evaluate(`({
      btnCount: document.querySelectorAll('.itd-marked-item-btn').length,
      text: Array.from(document.querySelectorAll('.itd-marked-item-btn')).map((b) => b.textContent).join('|'),
      pinCount: document.querySelectorAll('button.itd-text-marker').length,
    })`);
    assert.equal(famCheck.btnCount, 1);
    assert.equal(famCheck.pinCount, 1);
    assert.match(famCheck.text, /Joined sequence \(3 joiners\)/);

    // Switch Emoji -> Refuse: verify new non-redundant wording + diff colon + GitHub link at 3 viewports!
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
      docHref: document.querySelector('[data-rule-row="emoji@1"] a.itd-doc-link')?.getAttribute('href') ?? '',
      docText: document.querySelector('[data-rule-row="emoji@1"] a.itd-doc-link')?.textContent ?? '',
    })`);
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

    // --- 10. Real WASM Incomplete verdict ("Could not finish") via tiny coreBudgetOverride in embed mode ---
    const incPageHtml = `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Incomplete budget test</title>
  <link rel="stylesheet" href="${originPrefix}text-policy/styles.css">
</head>
<body>
  <main style="max-width: 60rem; margin: 1rem auto;">
    <div id="mount-root">
      <div data-slot="marked-text"></div>
      <div data-slot="character-detail"></div>
      <div data-slot="decision"></div>
      <div data-slot="policy-head"></div>
      <div data-slot="policy-rules"></div>
      <div data-slot="footer"></div>
    </div>
  </main>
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
      markedText: document.querySelector('[data-role="marked-list"]').textContent,
      rulesEmptyText: document.querySelector('[data-part="policy-rules"]').textContent,
      scopeText: document.querySelector('[data-role="scope-bar"]')?.textContent ?? '',
    })`);
    assert.match(incCheck.decText, /Could not finish/);
    assert.match(incCheck.decText, /required more checking than this browser run allows/i);
    assert.doesNotMatch(incCheck.markedText, /No marked characters/i);
    assert.match(incCheck.markedText, /Could not finish scanning all characters/);
    assert.match(incCheck.rulesEmptyText, /Checking ran out of allowed steps/);
    assert.match(incCheck.scopeText, /Stopped early before finishing/);
    await checkInvariants("Incomplete Could not finish 1280x800");
    await capture("increment-e-incomplete-1280x800");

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
