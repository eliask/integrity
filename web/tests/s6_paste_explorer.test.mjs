import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

globalThis.__INTEGRITY_DISABLE_AUTOBOOT__ = true;

const {
  PASTE_SUMMARY_SCHEMA,
  PasteEvidenceError,
  VALID_CELL_STATUSES,
  buildCellDisclosureViewModel,
  filterMatrixRows,
  formatTrialRate,
  lookupSpecimenPasteRelevance,
  summarizeMatrixTotals,
  validatePasteSummary,
} = await import("../paste/evidence.mjs");
const { PasteExplorerApp } = await import("../paste/app.mjs");

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const PASTE_HTML = fs.readFileSync(path.join(REPO_ROOT, "web/paste/index.html"), "utf8");

function createPasteDomStub(html = PASTE_HTML) {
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
      value: "",
      children: [],
      classList: {
        add(...names) {
          for (const n of names) classSet.add(n);
        },
        remove(...names) {
          for (const n of names) classSet.delete(n);
        },
        toggle(name, force) {
          const next = force === undefined ? !classSet.has(name) : Boolean(force);
          if (next) classSet.add(name);
          else classSet.delete(name);
          return next;
        },
        contains(name) {
          return classSet.has(name);
        },
      },
      set className(v) {
        classSet.clear();
        for (const n of String(v).split(/\s+/).filter(Boolean)) classSet.add(n);
      },
      get className() {
        return [...classSet].join(" ");
      },
      set textContent(v) {
        textVal = String(v ?? "");
        node.children = [];
      },
      get textContent() {
        return node.children.length > 0
          ? node.children.map((c) => c.textContent ?? "").join("")
          : textVal;
      },
      setAttribute(k, v) {
        if (k === "id") node.id = String(v);
        attrs.set(k, String(v));
      },
      getAttribute(k) {
        return attrs.has(k) ? attrs.get(k) : null;
      },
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
          await fn({ target: node, preventDefault() {}, stopPropagation() {}, ...evt });
        }
      },
    };
    return node;
  }

  const byId = new Map();
  for (const id of ids) {
    const tag = id.startsWith("sel-")
      ? "select"
      : id.startsWith("inp-")
        ? "input"
        : "div";
    const node = createFakeNode(tag, id);
    const openTagMatch = html.match(new RegExp(`<[^>]+id="${id}"[^>]*>`));
    if (openTagMatch && /\bhidden\b/.test(openTagMatch[0])) {
      node.hidden = true;
    }
    byId.set(id, node);
  }
  const fakeDoc = {
    getElementById(id) {
      return byId.get(id) ?? null;
    },
    createElement(tag) {
      return createFakeNode(tag);
    },
    createTextNode(text) {
      return { nodeType: 3, textContent: String(text), length: String(text).length };
    },
  };
  return { byId, fakeDoc };
}

function findNodes(root, predicate, acc = []) {
  if (!root || typeof root !== "object") return acc;
  if (predicate(root)) acc.push(root);
  for (const c of root.children ?? []) findNodes(c, predicate, acc);
  return acc;
}

function buildTempSite(outDir, zipPath = null) {
  const args = ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", outDir];
  if (zipPath) args.push("--zip", zipPath);
  execFileSync("uv", args, { cwd: REPO_ROOT, stdio: "pipe" });
}

test("S6 Deterministic double-build packaging: manifests, summary.json, ZIP SHA-256, and zero forbidden APIs/URLs", () => {
  const siteA = path.join(REPO_ROOT, "target/test-s6-site-a");
  const siteB = path.join(REPO_ROOT, "target/test-s6-site-b");
  const zipA = path.join(REPO_ROOT, "target/test-s6-a.zip");
  const zipB = path.join(REPO_ROOT, "target/test-s6-b.zip");

  try {
    buildTempSite(siteA, zipA);
    buildTempSite(siteB, zipB);

    const manifestA = fs.readFileSync(path.join(siteA, "manifest.json"));
    const manifestB = fs.readFileSync(path.join(siteB, "manifest.json"));
    assert.equal(Buffer.compare(manifestA, manifestB), 0, "manifest.json must be byte-identical");

    const tpManifestA = fs.readFileSync(path.join(siteA, "text-policy/manifest.json"));
    assert.equal(Buffer.compare(manifestA, tpManifestA), 0, "text-policy/manifest.json must match root manifest.json");

    const summaryA = fs.readFileSync(path.join(siteA, "paste/data/summary.json"));
    const summaryB = fs.readFileSync(path.join(siteB, "paste/data/summary.json"));
    assert.equal(Buffer.compare(summaryA, summaryB), 0, "paste/data/summary.json must be byte-identical");
    assert.equal(summaryA.includes(13), false, "summary.json must use LF line endings only");

    const zipShaA = crypto.createHash("sha256").update(fs.readFileSync(zipA)).digest("hex");
    const zipShaB = crypto.createHash("sha256").update(fs.readFileSync(zipB)).digest("hex");
    assert.equal(zipShaA, zipShaB, "offline ZIP SHA-256 must be byte-identical");

    const manifest = JSON.parse(manifestA.toString("utf8"));
    for (const rel of [
      "index.html",
      "paste/index.html",
      "paste/styles.css",
      "paste/evidence.mjs",
      "paste/app.mjs",
      "paste/data/summary.json",
      "shared/protocol.mjs",
      "shared/specimen.mjs",
    ]) {
      assert.ok(manifest.assets[rel], `manifest.json missing ${rel}`);
      const bytes = fs.readFileSync(path.join(siteA, rel));
      assert.equal(bytes.byteLength, manifest.assets[rel].bytes, `bytes mismatch for ${rel}`);
      const sha = crypto.createHash("sha256").update(bytes).digest("hex");
      assert.equal(sha, manifest.assets[rel].sha256, `sha256 mismatch for ${rel}`);
    }

    const landingHtml = fs.readFileSync(path.join(siteA, "index.html"), "utf8");
    assert.ok(landingHtml.includes('<a class="route-link" href="./paste/">Open ./paste/ evidence explorer</a>'));
    assert.ok(landingHtml.includes("Evidence Explorer"));
    assert.equal(landingHtml.includes("Planned (S6)"), false);

    // Zero external URLs, innerHTML, or browser storage across web/paste/
    for (const rel of ["web/paste/index.html", "web/paste/styles.css", "web/paste/evidence.mjs", "web/paste/app.mjs"]) {
      const raw = fs.readFileSync(path.join(REPO_ROOT, rel), "utf8");
      const code = rel.endsWith(".html")
        ? raw
        : raw.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
      assert.equal(/https?:\/\//i.test(raw), false, `Forbidden external URL in ${rel}`);
      assert.equal(/\blocalStorage\b|\bsessionStorage\b|\bindexedDB\b/.test(code), false, `Forbidden storage in ${rel}`);
      assert.equal(/\.innerHTML\b/.test(code), false, `Forbidden innerHTML in ${rel}`);
    }

    // Confirm paste/data/summary.json was NOT created in the read-only paste/ directory
    assert.equal(fs.existsSync(path.join(REPO_ROOT, "paste/data/summary.json")), false);
  } finally {
    fs.rmSync(siteA, { recursive: true, force: true });
    fs.rmSync(siteB, { recursive: true, force: true });
    fs.rmSync(zipA, { force: true });
    fs.rmSync(zipB, { force: true });
  }
});

test("S6 Real summary.json validation, provenance SHA-256 verification, filters, and honest cell disclosure", () => {
  const siteDir = path.join(REPO_ROOT, "target/test-s6-data");
  try {
    buildTempSite(siteDir);
    const rawSummary = JSON.parse(fs.readFileSync(path.join(siteDir, "paste/data/summary.json"), "utf8"));
    const summary = validatePasteSummary(rawSummary);
    assert.equal(summary.schema, PASTE_SUMMARY_SCHEMA);

    // Every generated_from entry matches actual disk file under repo root
    assert.ok(summary.generated_from.length >= 30);
    for (const src of summary.generated_from) {
      const fullPath = path.join(REPO_ROOT, src.path);
      assert.equal(fs.existsSync(fullPath), true, `Missing provenance source ${src.path}`);
      const bytes = fs.readFileSync(fullPath);
      assert.equal(bytes.byteLength, src.bytes, `Byte mismatch for ${src.path}`);
      const sha = crypto.createHash("sha256").update(bytes).digest("hex");
      assert.equal(sha, src.sha256, `SHA-256 mismatch for ${src.path}`);
    }

    // Matrices, edit-line, terminals, shells, reports
    assert.deepEqual(
      summary.conformance.matrices.map((m) => m.name),
      ["routes", "zellij", "tmux"],
    );
    const routesMatrix = summary.conformance.matrices[0];
    assert.equal(routesMatrix.rows.length, 42);
    assert.equal(routesMatrix.columns.length, 7);

    const allTotals = summarizeMatrixTotals(routesMatrix);
    assert.equal(allTotals.totalCells, 42 * 7);
    assert.ok(allTotals.pass > 0);
    assert.ok(allTotals.fail > 0);
    assert.ok(allTotals.mixed > 0);
    assert.ok(allTotals.refused > 0);
    assert.ok(allTotals.inconclusive > 0);
    assert.ok(allTotals.na > 0);
    assert.ok(allTotals.rerunCells > 0);

    // Filter by status=mixed and inspect a mixed cell
    const reqMap = new Map(summary.conformance.requirements.map((r) => [r.case, r]));
    const mixedFiltered = filterMatrixRows(routesMatrix, {
      statusFilter: "mixed",
      requirementsByCase: reqMap,
    });
    assert.ok(mixedFiltered.rows.length > 0);
    const mixedRow = mixedFiltered.rows[0];
    const mixedCol = mixedFiltered.columns.find((c) => mixedRow.cells[c.route].status === "mixed");
    const mixedCell = mixedRow.cells[mixedCol.route];
    const mixedVm = buildCellDisclosureViewModel(mixedCell, reqMap.get(mixedRow.case));
    assert.equal(mixedVm.status, "mixed");
    assert.match(mixedVm.honestExplanation, /Mixed verdicts/i);
    assert.match(mixedVm.denominatorLabel, /\d+\/\d+ pass/);

    // Check rerun cell disclosure (framing was rerun in reruns-framing.jsonl.gz)
    const framingRow = routesMatrix.rows.find((r) => r.case === "framing");
    const framingRerunCell = Object.values(framingRow.cells).find((c) => c.rerun_file !== null);
    assert.ok(framingRerunCell, "Expected framing cell to carry rerun_file provenance");
    const framingVm = buildCellDisclosureViewModel(framingRerunCell, reqMap.get("framing"));
    assert.match(framingVm.rerunDisclosure, /reruns-framing\.jsonl\.gz/);

    // Check synthetic unmeasured cell disclosure
    const unmeasuredVm = buildCellDisclosureViewModel(null, reqMap.get("canonical"));
    assert.equal(unmeasuredVm.status, "unmeasured");
    assert.match(unmeasuredVm.honestExplanation, /Unmeasured/);

    // Check edit_line direct inconclusive disclosure + bash/zsh matrices
    assert.equal(summary.conformance.edit_line.direct_counts.status, "inconclusive");
    assert.equal(summary.conformance.edit_line.direct_counts.total, 96);
    assert.match(summary.conformance.edit_line.direct_note, /inconclusive/i);
    assert.equal(summary.conformance.edit_line.bash.length, 9 * 16);
    assert.equal(summary.conformance.edit_line.zsh.length, 9 * 16);

    // Check terminals (including unmeasured Ghostty advisory row) & shells denominators
    const unmeasuredTerminal = summary.terminals.defaults.find((d) => d.measured === false);
    assert.ok(unmeasuredTerminal, "Expected unmeasured Ghostty advisory row");
    assert.match(unmeasuredTerminal.subject, /Ghostty/i);
    assert.equal(formatTrialRate(summary.shells.signals[0].results.bash), "20/20 valid");

    // Check reports relative paths exist on disk
    assert.equal(summary.reports.length, 16);
    for (const rep of summary.reports) {
      assert.ok(rep.report_path.startsWith("paste/reports/"));
      assert.equal(fs.existsSync(path.join(REPO_ROOT, rep.report_path)), true);
    }

    // Check specimen relevance lookup reuses shared specimen parser, rejects bad hex/oversize cleanly, and never simulates
    const probe = lookupSpecimenPasteRelevance("03 1c", "hex", summary);
    assert.equal(probe.ok, true);
    assert.equal(probe.measuredForArbitraryRoute, false);
    assert.ok(probe.matches.some((m) => m.case === "signals"));
    assert.ok(probe.matches.some((m) => m.case === "termios"));
    assert.match(probe.disclosure, /never simulated/i);

    const badHex = lookupSpecimenPasteRelevance("zz", "hex", summary);
    assert.equal(badHex.ok, false);
    assert.equal(typeof badHex.error, "string");
    assert.ok(badHex.error.length > 0);

    const oversizeUtf8 = lookupSpecimenPasteRelevance("a".repeat(1_100_000), "utf8", summary);
    assert.equal(oversizeUtf8.ok, false);
    assert.equal(typeof oversizeUtf8.error, "string");
    assert.ok(oversizeUtf8.error.length > 0);
  } finally {
    fs.rmSync(siteDir, { recursive: true, force: true });
  }
});

test("S6 Fail-closed schema validation & PasteExplorerApp error containment", async () => {
  const siteDir = path.join(REPO_ROOT, "target/test-s6-failclosed");
  try {
    buildTempSite(siteDir);
    const valid = JSON.parse(fs.readFileSync(path.join(siteDir, "paste/data/summary.json"), "utf8"));

    // 1. Wrong schema version
    const wrongSchema = structuredClone(valid);
    wrongSchema.schema = "paste-evidence-summary@999";
    assert.throws(() => validatePasteSummary(wrongSchema), PasteEvidenceError);

    // 2. Bad SHA-256 in generated_from
    const badSha = structuredClone(valid);
    badSha.generated_from[0].sha256 = "not-a-sha256";
    assert.throws(() => validatePasteSummary(badSha), PasteEvidenceError);

    // 3. Invalid cell status & direct_counts integer checks
    const badStatus = structuredClone(valid);
    const firstCol = badStatus.conformance.matrices[0].columns[0].route;
    badStatus.conformance.matrices[0].rows[0].cells[firstCol].status = "guessed";
    assert.throws(() => validatePasteSummary(badStatus), PasteEvidenceError);

    const badDirect = structuredClone(valid);
    badDirect.conformance.edit_line.direct_counts.total = -1;
    assert.throws(() => validatePasteSummary(badDirect), PasteEvidenceError);
    assert.equal(VALID_CELL_STATUSES.includes("guessed"), false);

    // 4. Inconsistent judged_total
    const badJudged = structuredClone(valid);
    badJudged.conformance.matrices[0].rows[0].cells[firstCol].judged_total += 1;
    assert.throws(() => validatePasteSummary(badJudged), PasteEvidenceError);

    // 5. ran > valid in shells
    const badRate = structuredClone(valid);
    badRate.shells.signals[0].results.bash.ran = 21;
    assert.throws(() => validatePasteSummary(badRate), PasteEvidenceError);

    // 6. PasteExplorerApp shows visible alert banner on 404 or corrupted summary
    const { byId, fakeDoc } = createPasteDomStub();
    const app404 = new PasteExplorerApp({
      doc: fakeDoc,
      fetchImpl: async () => ({ ok: false, status: 404, statusText: "Not Found" }),
    });
    const res404 = await app404.init();
    assert.equal(res404.ok, false);
    assert.equal(byId.get("global-alert-bar").hidden, false);
    assert.match(byId.get("global-alert-bar").textContent, /404/);

    const { byId: byIdBad, fakeDoc: docBad } = createPasteDomStub();
    const appBad = new PasteExplorerApp({
      doc: docBad,
      fetchImpl: async () => ({ ok: true, status: 200, json: async () => wrongSchema }),
    });
    const resBad = await appBad.init();
    assert.equal(resBad.ok, false);
    assert.equal(byIdBad.get("global-alert-bar").hidden, false);
    assert.match(byIdBad.get("global-alert-bar").textContent, /Unsupported paste summary schema/);
  } finally {
    fs.rmSync(siteDir, { recursive: true, force: true });
  }
});

test("S6 PasteExplorerApp DOM-stub boot, interactive filtering, cell inspection, and tab switching", async () => {
  const siteDir = path.join(REPO_ROOT, "target/test-s6-app");
  try {
    buildTempSite(siteDir);
    const summaryBytes = fs.readFileSync(path.join(siteDir, "paste/data/summary.json"), "utf8");
    const { byId, fakeDoc } = createPasteDomStub();

    const app = new PasteExplorerApp({
      doc: fakeDoc,
      fetchImpl: async () => ({
        ok: true,
        status: 200,
        json: async () => JSON.parse(summaryBytes),
      }),
    });
    const boot = await app.init();
    assert.equal(boot.ok, true);
    assert.equal(byId.get("global-alert-bar").hidden, true);
    assert.match(byId.get("summary-status-badge").textContent, /Verified \(paste-evidence-summary@1\)/);
    assert.match(byId.get("matrix-totals-bar").textContent, /42\/42 cases/);

    // Filter status = mixed
    byId.get("sel-status-filter").value = "mixed";
    await byId.get("sel-status-filter").dispatch("change");
    assert.match(byId.get("matrix-totals-bar").textContent, /\b\d+\/42 cases/);
    const cellButtons = findNodes(
      byId.get("matrix-table-host"),
      (n) => n.tagName === "BUTTON" && n.classList.contains("cell-btn"),
    );
    assert.ok(cellButtons.length > 0);

    // Search for "framing" after resetting filters and inspect a cell
    await byId.get("btn-reset-filters").dispatch("click");
    assert.match(byId.get("matrix-totals-bar").textContent, /42\/42 cases/);

    byId.get("inp-case-search").value = "framing";
    await byId.get("inp-case-search").dispatch("input");
    const framingButtons = findNodes(
      byId.get("matrix-table-host"),
      (n) => n.tagName === "BUTTON" && n.getAttribute("data-case") === "framing",
    );
    assert.ok(framingButtons.length > 0);
    await framingButtons[0].dispatch("click");
    assert.match(byId.get("cell-disclosure-panel").textContent, /framing @/);
    assert.match(byId.get("cell-disclosure-panel").textContent, /Denominator/);

    // Specimen probe interaction
    byId.get("inp-specimen-probe").value = "03 1c";
    byId.get("sel-probe-mode").value = "hex";
    await byId.get("btn-probe-lookup").dispatch("click");
    assert.match(byId.get("specimen-probe-output").textContent, /signals/);
    assert.match(byId.get("specimen-probe-output").textContent, /Measured for arbitrary route: false/);

    // Switch to Edit-Line Display tab
    await byId.get("tab-editline").dispatch("click");
    assert.equal(byId.get("panel-conformance").hidden, true);
    assert.equal(byId.get("panel-editline").hidden, false);
    assert.match(byId.get("editline-direct-note").textContent, /inconclusive/i);
    assert.match(byId.get("editline-tables-host").textContent, /Bash 5\.3\.9/);
    assert.match(byId.get("editline-tables-host").textContent, /zsh 5\.9/);

    // Switch to Terminals & Shells tab
    await byId.get("tab-terminals").dispatch("click");
    assert.equal(byId.get("panel-terminals").hidden, false);
    assert.match(byId.get("terminals-defaults-host").textContent, /unmeasured/);
    assert.match(byId.get("shells-signals-host").textContent, /20\/20 valid/);

    // Switch to Report Tracker & Provenance tab
    await byId.get("tab-reports").dispatch("click");
    assert.equal(byId.get("panel-reports").hidden, false);
    assert.match(byId.get("reports-tracker-host").textContent, /paste\/reports\/tmux\.md/);
    assert.match(byId.get("provenance-sources-host").textContent, /paste\/data\/conformance\.toml/);
  } finally {
    fs.rmSync(siteDir, { recursive: true, force: true });
  }
});

test("S6 HTTP server serves /, /paste/, /paste/data/summary.json, and /text-policy/ with 200 and MIME types", async () => {
  const siteDir = path.join(REPO_ROOT, "target/test-s6-http");
  let serverProc = null;
  try {
    buildTempSite(siteDir);

    const stdoutPromise = await new Promise((resolve) => {
      serverProc = spawn(
        "uv",
        ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", siteDir, "--serve", "--port", "0"],
        { cwd: REPO_ROOT, stdio: ["ignore", "pipe", "pipe"] },
      );
      let out = "";
      let errOut = "";
      const timer = setTimeout(() => resolve({ status: "TIMEOUT", out, errOut }), 4000);
      serverProc.stdout.on("data", (chunk) => {
        out += chunk.toString("utf8");
        if (
          /Serving Integrity Debugger at http:\/\/127\.0\.0\.1:\d+\/text-policy\//.test(out) &&
          /Paste Evidence Explorer: http:\/\/127\.0\.0\.1:\d+\/paste\//.test(out)
        ) {
          clearTimeout(timer);
          resolve({ status: "READY", out, errOut });
        }
      });
      serverProc.stderr.on("data", (chunk) => {
        errOut += chunk.toString("utf8");
      });
      serverProc.on("exit", () => {
        clearTimeout(timer);
        if (errOut.includes("Operation not permitted") || errOut.includes("PermissionError")) {
          resolve({ status: "SANDBOX_BLOCKED", out, errOut });
        } else {
          resolve({ status: "EXITED", out, errOut });
        }
      });
    });

    if (stdoutPromise.status === "SANDBOX_BLOCKED") {
      return;
    }
    assert.equal(stdoutPromise.status, "READY", `Server failed to start: ${stdoutPromise.errOut}`);
    const m = /http:\/\/127\.0\.0\.1:(\d+)\/paste\//.exec(stdoutPromise.out);
    assert.ok(m, "Missing /paste/ URL in server stdout");
    const origin = `http://127.0.0.1:${m[1]}`;

    const checks = [
      ["/", /text\/html/, "Open ./paste/ evidence explorer"],
      ["/paste/", /text\/html/, "Paste &amp; Terminal Evidence Explorer"],
      ["/paste/styles.css", /text\/css/, ".explorer-shell"],
      ["/paste/evidence.mjs", /javascript/, "validatePasteSummary"],
      ["/paste/app.mjs", /javascript/, "PasteExplorerApp"],
      ["/paste/data/summary.json", /application\/json/, "paste-evidence-summary@1"],
      ["/shared/specimen.mjs", /javascript/, "createSpecimen"],
      ["/text-policy/", /text\/html/, "Text policy debugger"],
    ];
    for (const [reqPath, mimeRe, expectedBody] of checks) {
      const resp = await fetch(`${origin}${reqPath}`, { headers: { connection: "close" } });
      assert.equal(resp.status, 200, `Expected 200 for ${reqPath}`);
      assert.match(resp.headers.get("content-type") ?? "", mimeRe, `Unexpected MIME for ${reqPath}`);
      const body = await resp.text();
      assert.ok(body.includes(expectedBody), `Body check failed for ${reqPath}`);
    }
  } finally {
    if (serverProc && !serverProc.killed) {
      serverProc.kill("SIGTERM");
    }
    fs.rmSync(siteDir, { recursive: true, force: true });
  }
});
