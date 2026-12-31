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
  buildCompactContextLine,
  buildLogicalLineSegments,
  formatPolicyDifference,
} from "../debugger/present.mjs";
import { buildSourceMap } from "../debugger/source-map.mjs";
import {
  createInitialState,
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

const EXAMPLE_IDS = [
  "zwsp-inside-word",
  "hidden-control-copied",
  "bidi-override-filename",
  "decomposed-accent",
  "dense-pasted-excerpt",
];

test("Increment B pure state reducer, policy diff, logical line segments, and compact context", () => {
  const bytes = new TextEncoder().encode("note\u{200B}book");
  const spec = createSpecimen({ kind: "bytes", data: bytes });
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
  const f01Map = buildSourceMap(createSpecimen({ kind: "bytes", data: f01Bytes }));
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
    fields: { "prose": { title: "Multiline prose" } },
    rules: { "direction-overrides": { title: "Direction overrides", supportsRepair: false } },
  };
  assert.equal(
    formatPolicyDifference("prose", { "direction-overrides": "permit" }, null, bidiCatalogue),
    "Multiline prose, plus Direction overrides set to Permit",
  );

  let st = createInitialState();
  st = reduce(st, {
    type: "BOOTSTRAP_READY",
    baseFieldId: "prose",
    baseRules: { "direction-overrides": "reject", "invisibles": "reject" },
    catalogueRules: { "direction-overrides": { supportsRepair: false } },
  });
  st = reduce(st, {
    type: "EVAL_STARTED",
    evalSeq: 2,
    example: { id: "bidi-override-filename", title: "F01" },
    specimen: createSpecimen({ kind: "bytes", data: f01Bytes }),
  });
  st = reduce(st, { type: "POLICY_RULE_CHANGED", evalSeq: 3, ruleId: "direction-overrides", nextAction: "permit" });
  assert.equal(st.phase, "checking");
  assert.equal(st.ruleOverrides["direction-overrides"], "permit");

  // A delayed result for the old evalSeq must be dropped
  st = reduce(st, { type: "EVAL_SETTLED", evalSeq: 2, evaluationVm: { verdictKind: "pass" } });
  assert.equal(st.phase, "checking");
  assert.equal(st.evaluationVm, null);

  st = reduce(st, { type: "SET_ACTIVE_LINE", lineIndex: 2 });
  assert.equal(st.activeLineIndex, 2);

  st = reduce(st, { type: "POLICY_RESET", evalSeq: 4 });
  assert.deepEqual(st.ruleOverrides, {});
  assert.equal(st.phase, "checking");
});

test("Increment B full Chromium suite: F01 overlapping rules & live toggle, control refusal, dense 4-line 8-marker non-overlap + active-line move, and 25-pair history independence", async () => {
  const binPath = requireChromiumBinary();

  const tmpSite = buildSite("inc-b-site-");
  let serverInfo = null;
  let cdp = null;

  try {
    serverInfo = await startStaticServer(tmpSite);
    cdp = await launchChromiumCdp(binPath);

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
          corpus: [[...document.querySelectorAll('[data-role$="command"] code')].reduce((t, n) => t.replaceAll(n.textContent, ''), document.body.innerText.replaceAll(policyString, '')), ...attrStrings].join('\\n'),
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
        : "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused')";

    for (const id of EXAMPLE_IDS) {
      await openWithProsePolicy(cdp, `${originPrefix}text-policy/`);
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
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused')",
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
    assert.match(f01State.result, /Also refused:Invisible characters: U\+202E RIGHT-TO-LEFT OVERRIDE/);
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

    // Permitting Direction controls alone still leaves the text refused by Invisible characters:
    // permit does not override the other rule.
    await setViewport(1280, 800);
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="direction-overrides@1"]');
      sel.value = 'permit';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('A direction override changes how the following text reads (refused by Invisible characters).')",
      "F01 live refusal shift to Invisible characters",
    );
    assert.equal(
      await cdp.evaluate("document.querySelector('[data-rule-row=\"direction-overrides@1\"] .itd-rule-effect')?.textContent"),
      "Permits these characters.",
    );
    const f01BidiOff = await captureNormalizedDom();
    assert.match(f01BidiOff.policyHead, /Multiline prose, plus Direction controls set to Permit/);
    assert.deepEqual(
      f01BidiOff.policyRules.map((r) => `${r.title}:${r.action}`),
      ["Invisible characters:reject", "Direction controls:permit"],
    );
    await checkInvariantsAtViewport("F01 bidi-off 1280x800");
    await capture("increment-b-f01-bidi-off-1280x800");

    // Permitting Invisible characters as well accepts the text unchanged.
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="invisibles@1"]');
      sel.value = 'permit';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted unchanged')",
      "F01 accepted with both rules permitted",
    );
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="invisibles@1"]');
      sel.value = 'reject';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('(refused by Invisible characters)')",
      "F01 refused again by Invisible characters",
    );

    // Switch back to ZWSP with Direction controls still off: zero F01 refusal trace!
    await selectExampleAndWait(
      "zwsp-inside-word",
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Accepted with 1 repair')",
    );
    const zwspAfterF01 = await captureNormalizedDom();
    // The policy's name says Direction controls are permitted; no refusal is left.
    assert.doesNotMatch(zwspAfterF01.result, /Refused|refused by|Invisible characters/);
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
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused')",
    );
    await checkInvariantsAtViewport("Ctrl 1280x800");
    await capture("increment-b-ctrl-1280x800");

    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="controls-except-tab-lf@1"]');
      sel.value = 'permit';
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
      "() => document.querySelectorAll('.itd-text-marker').length === 7 && document.querySelector('[data-part=\"decision\"]').textContent.includes('Refused')",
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
      assert.match(denseGeom.markedText, /U\+200B ZERO WIDTH SPACE ×3/);
      assert.match(denseGeom.markedText, /U\+00A0 NO-BREAK SPACE ×2/);
      assert.match(denseGeom.markedText, /U\+00AD SOFT HYPHEN/);
      assert.match(denseGeom.markedText, /U\+2060 WORD JOINER/);
      assert.match(denseGeom.markedText, /U\+202E RIGHT-TO-LEFT OVERRIDE/);
      assert.match(denseGeom.revealText, /Line 4 \(logical order, as stored\)/);
      assert.match(denseGeom.resultText, /On line 4, "Page 4 file: \[RLO\]txt\.exe" displays as "…exe\.txt"\./);
      assert.equal(denseGeom.jumpText.trim(), "Jump to line 4");
      assert.match(denseGeom.rulesText, /Direction controls/);
      assert.match(denseGeom.rulesText, /Invisible characters/);
      assert.match(denseGeom.rulesText, /Hidden paste characters/);
      // prose keeps the no-break spaces, so no rule it selects affects them.
      assert.doesNotMatch(denseGeom.rulesText, /Look-alike spaces/);
      await capture(`increment-b-dense-${w}x${h}`);
    }

    // Select Soft hyphen on Line 2 -> active line moves to Line 2 & detail opens while [data-part="decision"] stays inside 1280x800 viewport!
    await setViewport(1280, 800);
    await cdp.evaluate(`(() => {
      const btn = Array.from(document.querySelectorAll('.itd-marked-item-btn')).find((b) => b.textContent.includes('U+00AD SOFT HYPHEN'));
      btn.click();
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').hidden === false && document.querySelector('[data-role=\"active-line-reveal\"]').textContent.includes('Line 2 (logical order, as stored)')",
      "dense line 2 active reveal + detail open",
    );
    await checkInvariantsAtViewport("Dense Line 2 detail 1280x800");
    const viewportCheck1280 = await cdp.evaluate(`({
      detailText: document.querySelector('[data-part="character-detail"]').textContent,
      revealText: document.querySelector('[data-role="active-line-reveal"]').textContent,
      // The inspection is the page's answer, right below the text.
      resultBottom: document.querySelector('[data-part="review"]').getBoundingClientRect().bottom,
      winHeight: window.innerHeight,
    })`);
    assert.match(viewportCheck1280.revealText, /ZWSP.*SHY|SHY/);
    assert.match(viewportCheck1280.detailText, /U\+00AD/);
    assert.match(viewportCheck1280.detailText, /Repairs to other characters aren't shown on a refused text\./);
    assert.doesNotMatch(viewportCheck1280.detailText, /not reached or unchanged/i);
    assert.ok(
      viewportCheck1280.resultBottom <= viewportCheck1280.winHeight,
      `Result pushed below 1280x800 viewport: resultBottom=${viewportCheck1280.resultBottom}, winHeight=${viewportCheck1280.winHeight}`,
    );
    await capture("increment-b-dense-detail-1280x800");

    // Cycle Zero-width space x3 -> confirms 1 of 3 -> 2 of 3 on Line 3!
    await cdp.evaluate(`(() => {
      const btn = Array.from(document.querySelectorAll('.itd-marked-item-btn')).find((b) => b.textContent.includes('U+200B ZERO WIDTH SPACE'));
      btn.click();
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').textContent.includes('1 of 3')",
      "ZWSP group 1 of 3",
    );
    await cdp.evaluate(`(() => {
      const btn = Array.from(document.querySelectorAll('.itd-marked-item-btn')).find((b) => b.textContent.includes('U+200B ZERO WIDTH SPACE'));
      btn.click();
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"character-detail\"]').textContent.includes('2 of 3') && document.querySelector('[data-role=\"active-line-reveal\"]').textContent.includes('Line 3 (logical order, as stored)')",
      "ZWSP group 2 of 3 moves active reveal to Line 3",
    );

    // Jump back to line 4 refusal via [data-role="jump-refusal"] -> active reveal returns to Line 4 & detail opens U+202E
    await cdp.evaluate("document.querySelector('[data-role=\"jump-refusal\"]').click()");
    await cdp.waitFor(
      "() => document.querySelector('[data-role=\"active-line-reveal\"]').textContent.includes('Line 4 (logical order, as stored)') && document.querySelector('[data-part=\"character-detail\"]').textContent.includes('U+202E') && document.querySelector('[data-part=\"character-detail\"]').textContent.includes('E2 80 AE')",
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
      const sel = document.querySelector('select[data-rule-id="direction-overrides@1"]');
      sel.value = 'permit';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"decision\"]').textContent.includes('Invisible characters') && document.querySelector('select[data-rule-id=\"invisibles@1\"]') !== null",
      "dense excerpt bidi off before toggling invisibles",
    );
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="invisibles@1"]');
      sel.value = 'permit';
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
    fs.rmSync(tmpSite, { recursive: true, force: true });
  }
});
