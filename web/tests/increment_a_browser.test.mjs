import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

import {
  REPO_ROOT,
  buildSite,
  launchChromiumCdp,
  openWithProsePolicy,
  requireChromiumBinary,
  startStaticServer,
} from "./chromium.mjs";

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
  const spec = createSpecimen({ kind: "bytes", data: bytes });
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
  st = reduce(st, { type: "BOOTSTRAP_READY" });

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

  // A verdict appears only under a chosen field policy.
  const settled = reduce(st, {
    type: "EVAL_SETTLED",
    evalSeq: 2,
    acceptedText: "notebook",
    policy: {
      label: "prose@1",
      repertoire: { mode: "unrestricted" },
      limits: {},
      bom: "text",
      edition: "u18.0.0-e18.0-cldr49-r1",
      pinned: "tp1:test",
    },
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

test("Increment A renders live WASM ZWSP example, marker overlay, repair diff, and rule row cleanly across 1900x1850, 1280x800, and 390x844 in real Chromium", async () => {
  const binPath = requireChromiumBinary();

  const tmpSite = buildSite("inc-a-site-");
  let serverInfo = null;
  let cdp = null;

  try {
    serverInfo = await startStaticServer(tmpSite);
    cdp = await launchChromiumCdp(binPath);

    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Network.enable");

    const networkFailures = [];
    const originPrefix = `http://127.0.0.1:${serverInfo.port}/`;
    const wsRef = cdp;
    await openWithProsePolicy(cdp, `${originPrefix}text-policy/`);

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
          visibleText: [...document.querySelectorAll('[data-role$="command"] code')].reduce((t, n) => t.replaceAll(n.textContent, ''), document.body.innerText.replaceAll(policyString, '')),
          attrStrings,
          rects: {
            policyHeadBottom: policyHead.getBoundingClientRect().bottom,
            policyHeadTop: policyHead.getBoundingClientRect().top,
            mainTop: mainRegion.getBoundingClientRect().top,
            mainBottom: mainRegion.getBoundingClientRect().bottom,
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

      assert.match(snapshot.markerLabel, /U\+200B ZERO WIDTH SPACE/);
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
        // The field policy picker comes first, as in the tab order; the text and its result follow.
        assert.ok(
          snapshot.rects.policyHeadBottom <= snapshot.rects.mainTop + 2,
          "On 390px mobile, the Field policy picker should sit above the text surface",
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
    fs.rmSync(tmpSite, { recursive: true, force: true });
  }
});
