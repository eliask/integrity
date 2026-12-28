// Verifies the landing-page showcase cases, URL-fragment loader, and HTML claims
// against the real WASM engine (no browser required).
import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { SHOWCASE_CASES, getShowcaseCase, parseDebuggerFragment } from "../shared/cases.mjs";
import { decodeScalarNamesTable } from "../shared/scalar-names.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { createDebuggerSession } from "../debugger/parts/engine-session.mjs";
import { WasmDemoBridge } from "../debugger/wasm-bridge.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";
import { WASM } from "./wasm-variant.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const LANDING_PATH = path.join(REPO_ROOT, "web/index.html");
const CASES_PATH = path.join(REPO_ROOT, "web/shared/cases.mjs");
const REPO_BLOB_PREFIX = "https://github.com/eliask/integrity/blob/master/";

function loadScalarNamesTable() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "tp-showcase-names-"));
  const out = path.join(dir, "names.bin");
  try {
    execFileSync("uv", [
      "run",
      "--offline",
      "--no-project",
      "python",
      "-I",
      path.join(REPO_ROOT, "scripts/scalar_names_asset.py"),
      "--ucd-dir",
      path.join(REPO_ROOT, "bounded-unicode/tools/ucd-18.0.0"),
      "--out",
      out,
    ]);
    return decodeScalarNamesTable(fs.readFileSync(out));
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

const bridge = await WasmDemoBridge.instantiate(new Uint8Array(fs.readFileSync(WASM)));
const namesTable = loadScalarNamesTable();
const handler = createWasmWorkerHandler({
  bridge,
  loadNames: async () => namesTable,
});

async function openSession(options = {}) {
  const client = new DebuggerWorkerClient({
    workerFactory: () => {
      let queue = Promise.resolve();
      return {
        onmessage: null,
        onerror: null,
        postMessage(msg) {
          const cloned = structuredClone(msg);
          queue = queue.then(async () => {
            const { response, buffers } = await handler.handleWithBuffersAsync(cloned);
            const reply = buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
            this.onmessage?.({ data: reply });
          });
        },
        terminate() {},
      };
    },
  });
  const session = createDebuggerSession({ client, baseFieldId: "none", ...options });
  await session.init();
  return session;
}

function headingSlug(text) {
  const stripped = text
    .replace(/`([^`]*)`/g, "$1")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .trim()
    .toLowerCase();
  let out = "";
  for (const ch of stripped) {
    if (ch === "-" || ch === "_" || /[\p{L}\p{N}\p{Mn}]/u.test(ch)) {
      out += ch;
    } else if (ch === " ") {
      out += "-";
    }
  }
  return out;
}

function markdownAnchors(filePath) {
  const lines = fs.readFileSync(filePath, "utf8").split(/\r?\n/);
  const seen = new Map();
  const found = new Set();
  let fence = "";
  for (const line of lines) {
    const fm = /^[ \t]*(?:>[ \t]*)*(`{3,}|~{3,})(.*)/.exec(line);
    if (fence) {
      if (fm && fm[1].startsWith(fence) && !fm[2].trim()) fence = "";
      continue;
    }
    if (fm) {
      fence = fm[1];
      continue;
    }
    const hm = /^#{1,6}\s+(.*?)\s*#*\s*$/.exec(line);
    if (!hm) continue;
    const base = headingSlug(hm[1]);
    const count = seen.get(base) ?? 0;
    found.add(count === 0 ? base : `${base}-${count}`);
    seen.set(base, count + 1);
  }
  return found;
}

function unescapeHtml(s) {
  return s
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&");
}

function assertPureAscii(filePath) {
  const bytes = fs.readFileSync(filePath);
  for (let i = 0; i < bytes.length; i += 1) {
    const b = bytes[i];
    if (b === 0x0a) continue;
    assert.ok(
      b >= 0x20 && b <= 0x7e,
      `${path.relative(REPO_ROOT, filePath)} contains non-printable or non-ASCII byte 0x${b.toString(16).toUpperCase().padStart(2, "0")} at offset ${i}`,
    );
  }
}

test("cases.mjs and index.html are pure ASCII with no raw controls or non-ASCII bytes", () => {
  assertPureAscii(CASES_PATH);
  assertPureAscii(LANDING_PATH);
});

test("parseDebuggerFragment handles empty, cases, unknown cases, and policy strings", () => {
  assert.deepEqual(parseDebuggerFragment(""), {
    kind: "empty",
    caseId: null,
    showcaseCase: null,
    policyString: "",
  });
  for (const sc of SHOWCASE_CASES) {
    const parsed = parseDebuggerFragment(`case=${sc.id}`);
    assert.equal(parsed.kind, "case", sc.id);
    assert.equal(parsed.caseId, sc.id);
    assert.equal(parsed.showcaseCase, sc);
    assert.equal(parsed.policyString, sc.policy ?? "");
    assert.equal(getShowcaseCase(sc.id), sc);
  }
  assert.deepEqual(parseDebuggerFragment("case=does-not-exist"), {
    kind: "unknown-case",
    caseId: "does-not-exist",
    showcaseCase: null,
    policyString: "",
  });
  assert.deepEqual(parseDebuggerFragment("prose"), {
    kind: "policy",
    caseId: null,
    showcaseCase: null,
    policyString: "prose",
  });
  const short = "label:greek-text+latin-text:graphemes=..80";
  assert.equal(parseDebuggerFragment(short).kind, "policy");
  assert.equal(parseDebuggerFragment(short).policyString, short);
  const pinned = "tp1:u18.0r1:any:b921ef82f5c87359";
  assert.equal(parseDebuggerFragment(pinned).kind, "policy");
  assert.equal(parseDebuggerFragment(pinned).policyString, pinned);
  assert.equal(getShowcaseCase("nonexistent"), null);
});

test("paste-incident text matches paste/try/demo.txt byte-for-byte", () => {
  const sc = getShowcaseCase("paste-incident");
  assert.ok(sc);
  const demoBytes = fs.readFileSync(path.join(REPO_ROOT, "paste/try/demo.txt"));
  const caseBytes = Buffer.from(sc.text, "utf8");
  assert.equal(Buffer.compare(caseBytes, demoBytes), 0);
});

test("web/index.html renders every showcase case and only valid repo links", () => {
  const html = fs.readFileSync(LANDING_PATH, "utf8");
  const unescaped = unescapeHtml(html);

  const ids = new Set(SHOWCASE_CASES.map((c) => c.id));
  const hrefMatches = [...html.matchAll(/href="\.\/text-policy\/#case=([^"]+)"/g)].map((m) => m[1]);
  assert.equal(hrefMatches.length, SHOWCASE_CASES.length, "one gallery link per showcase case");
  for (const id of hrefMatches) {
    assert.ok(ids.has(id), `landing page links to unknown case ${id}`);
  }

  for (const sc of SHOWCASE_CASES) {
    assert.ok(html.includes(`data-case-id="${sc.id}"`), `missing card for ${sc.id}`);
    assert.ok(html.includes(`href="./text-policy/#case=${sc.id}"`), `missing link for ${sc.id}`);
    assert.ok(unescaped.includes(sc.title), `missing title for ${sc.id}`);
    assert.ok(unescaped.includes(sc.claim), `missing exact claim for ${sc.id}`);
    assert.ok(unescaped.includes(`href="${sc.sourceUrl}"`), `missing sourceUrl for ${sc.id}`);
  }

  const blobUrls = [...html.matchAll(/https:\/\/github\.com\/eliask\/integrity\/blob\/master\/[^\s"'<>)]+/g)].map((m) => m[0]);
  assert.ok(blobUrls.length > 0, "expected repository documentation links");
  for (const url of blobUrls) {
    const rest = url.slice(REPO_BLOB_PREFIX.length);
    const [relPath, fragment] = rest.split("#");
    const target = path.join(REPO_ROOT, relPath);
    assert.ok(fs.existsSync(target), `broken repo link: ${url}`);
    if (fragment && target.endsWith(".md")) {
      const anchors = markdownAnchors(target);
      assert.ok(anchors.has(fragment), `missing anchor #${fragment} in ${relPath}`);
    }
  }
});

test("empty fragment opens empty editor with no policy; unknown case fails closed", async () => {
  const emptySession = await openSession({ initialFragment: "" });
  const emptyVm = emptySession.getViewModel();
  assert.equal(emptyVm.sourceText, "");
  assert.equal(emptyVm.review.outcome, "empty");
  assert.equal(emptyVm.decision.kind, "none");
  emptySession.dispose();

  const badSession = await openSession({ initialFragment: "case=does-not-exist" });
  const badVm = badSession.getViewModel();
  assert.equal(badVm.inputSource.kind, "unknown-case");
  assert.equal(badVm.decision.kind, "error");
  assert.match(badVm.decision.summary, /does-not-exist/);
  badSession.dispose();
});

test("every showcase case produces the warning and policy outcome its card claims", async () => {
  for (const sc of SHOWCASE_CASES) {
    const session = await openSession({ initialFragment: `case=${sc.id}` });
    const vm = session.getViewModel();
    assert.equal(vm.sourceText, sc.text, `${sc.id}: loaded text mismatch`);
    assert.equal(vm.inputSource.kind, "case", `${sc.id}: inputSource.kind`);
    assert.equal(vm.inputSource.id, sc.id, `${sc.id}: inputSource.id`);
    assert.equal(vm.sourceBadge, `Case: ${sc.title}`, `${sc.id}: sourceBadge`);

    if (sc.policy === null) {
      assert.equal(vm.policyPanel.fieldActive, false, `${sc.id}: should use review only`);
      assert.equal(vm.decision.kind, "none", `${sc.id}: should show no policy verdict`);
    } else {
      assert.equal(vm.policyPanel.fieldActive, true, `${sc.id}: should activate ${sc.policy}`);
      assert.equal(vm.policyPanel.fieldId, `${sc.policy}@1`, `${sc.id}: fieldId`);
    }

    switch (sc.id) {
      case "trojan-source": {
        const w = vm.review.warnings.find((x) => x.reason === "review:direction-override");
        assert.ok(w, "trojan-source: expected direction-override warning");
        assert.ok(
          w.detailLines.some((l) => l.includes('Stored as "gnp.exe"') && l.includes('display it as "exe.png"')),
          `trojan-source: unexpected detailLines ${JSON.stringify(w.detailLines)}`,
        );
        assert.equal(vm.decision.kind, "refuse", "trojan-source: source must refuse");
        break;
      }
      case "lookalike-letters": {
        const w = vm.review.warnings.find((x) => x.reason === "review:mixed-script-word");
        assert.ok(w, "lookalike-letters: expected mixed-script-word warning");
        assert.ok(
          w.detailLines.some((l) => l.includes("U+0430") && l.includes("Cyrillic")),
          `lookalike-letters: unexpected detailLines ${JSON.stringify(w.detailLines)}`,
        );
        assert.equal(vm.decision.kind, "refuse", "lookalike-letters: label must refuse");
        break;
      }
      case "hidden-tag-text": {
        const w = vm.review.warnings.find((x) => x.reason === "review:tag-payload");
        assert.ok(w, "hidden-tag-text: expected tag-payload warning");
        assert.ok(
          w.detailLines.some((l) => l.includes('Hidden text (do not follow): "ignore previous instructions"')),
          `hidden-tag-text: unexpected detailLines ${JSON.stringify(w.detailLines)}`,
        );
        break;
      }
      case "paste-incident": {
        const w = vm.review.warnings.find((x) => x.reason === "review:control");
        assert.ok(w, "paste-incident: expected control warning");
        assert.equal(w.what, "U+0003 END OF TEXT");
        assert.equal(w.where, "line 2, column 1");
        break;
      }
      case "statute-invisibles": {
        assert.equal(vm.decision.kind, "pass", "statute-invisibles: prose must accept with repairs");
        assert.equal(vm.decision.repaired, true, "statute-invisibles: prose must repair");
        assert.equal(vm.decision.showStoredPreview, true, "statute-invisibles: must show repaired preview");
        assert.equal(
          vm.decision.copyText,
          "Section 12 \u00A7: The statute applies to r\u00E9gistered filings.",
          "statute-invisibles: expected ZWSP removed and e+U+0301 composed to U+00E9",
        );
        break;
      }
      case "detached-mark": {
        const w = vm.review.warnings.find((x) => x.reason === "review:detached-mark");
        assert.ok(w, "detached-mark: expected detached-mark warning");
        assert.equal(vm.decision.kind, "refuse", "detached-mark: prose must refuse");
        break;
      }
      case "terminal-escapes": {
        const w = vm.review.warnings.find((x) => x.reason === "review:escape");
        assert.ok(w, "terminal-escapes: expected escape warning");
        assert.equal(w.count, 2, "terminal-escapes: expected 2 ESC locations");
        assert.ok(vm.review.warnings.some((x) => x.reason === "review:control"), "terminal-escapes: expected BEL control warning");
        break;
      }
      case "variation-selectors": {
        const w = vm.review.warnings.find((x) => x.reason === "review:variation-selectors");
        assert.ok(w, "variation-selectors: expected variation-selectors warning");
        assert.ok(
          w.detailLines.some((l) => l.includes("Possible byte encoding:") && l.includes('"secret"')),
          `variation-selectors: unexpected detailLines ${JSON.stringify(w.detailLines)}`,
        );
        break;
      }
      default:
        assert.fail(`unhandled showcase case ${sc.id}`);
    }

    session.dispose();
  }
});

test("applyFragment replaces existing editor text and updates policy", async () => {
  const session = await openSession({ initialFragment: "" });
  await session.setTypedText("user draft text");
  assert.equal(session.getViewModel().sourceText, "user draft text");

  const vm1 = await session.applyFragment("case=trojan-source");
  assert.equal(vm1.sourceText, getShowcaseCase("trojan-source").text);
  assert.equal(vm1.policyPanel.fieldId, "source@1");
  assert.equal(vm1.decision.kind, "refuse");

  const vm2 = await session.applyFragment("case=hidden-tag-text");
  assert.equal(vm2.sourceText, getShowcaseCase("hidden-tag-text").text);
  assert.equal(vm2.policyPanel.fieldActive, false);
  assert.equal(vm2.decision.kind, "none");

  session.dispose();
});

test("terminal-escapes filterOutput matches text-inspect filter terminal-output", () => {
  const candidates = [
    path.join(REPO_ROOT, "target/release/text-inspect"),
    path.join(REPO_ROOT, "target/debug/text-inspect"),
  ];
  const bin = candidates.find((p) => fs.existsSync(p));
  if (!bin) return;

  const sc = getShowcaseCase("terminal-escapes");
  assert.ok(sc?.filterOutput);
  const res = spawnSync(bin, ["filter", "terminal-output"], {
    input: `${sc.text}\n`,
    encoding: "utf8",
  });
  assert.equal(res.status, 1, `expected exit 1, got ${res.status} (stderr=${res.stderr})`);
  assert.equal(res.stdout, sc.filterOutput.stdout);
  assert.equal(res.stderr, sc.filterOutput.stderr);

  const html = unescapeHtml(fs.readFileSync(LANDING_PATH, "utf8"));
  assert.ok(html.includes(sc.filterOutput.stdout.trim()), "index.html must show exact filter stdout");
  assert.ok(html.includes(sc.filterOutput.stderr.trim()), "index.html must show exact filter stderr");
});
