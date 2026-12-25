// The work the page does to place the markers is bounded by the marker cap, not by the text. The
// engine lists at most 64 marked characters, and each one is placed with a bounded number of DOM
// measurements. A text of 12,000 zero-width spaces once took one measurement per character per
// marker, each costing time in proportion to the text, so the page never answered. The test counts
// the measurements, never the time, so it gives the same answer on any machine.
import test from "node:test";
import assert from "node:assert/strict";

import { buildSite, launchChromiumCdp, requireChromiumBinary, startStaticServer } from "./chromium.mjs";
import {
  COUNTERS,
  RESET_COUNTERS,
  TEXTS,
  assertNoGrowthWithText,
  assertPassWorkBounded,
} from "./marker_work.mjs";

test("the measurements that place the markers do not grow with the text", async () => {
  const site = buildSite("integrity-marker-work-");
  const { server, port } = await startStaticServer(site);
  let cdp;
  try {
    cdp = await launchChromiumCdp(requireChromiumBinary());
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Page.addScriptToEvaluateOnNewDocument", { source: COUNTERS });
    for (const [name, make] of Object.entries(TEXTS)) {
      const perPass = [];
      for (const n of [1200, 6000]) {
        await cdp.send("Page.navigate", { url: "about:blank" });
        await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/text-policy/` });
        await cdp.waitFor(
          `() => document.querySelector('[data-role="review-headline"]')?.textContent === 'Nothing to inspect yet'`,
          "the page",
        );
        await cdp.evaluate(RESET_COUNTERS);
        await cdp.evaluate(`(() => {
          const ta = document.querySelector('textarea[data-role="text-input"]');
          ta.value = ${JSON.stringify(make(n))};
          ta.dispatchEvent(new Event('input', { bubbles: true }));
        })()`);
        await cdp.waitFor(
          `() => /marked/.test(document.querySelector('.itd-marked-summary-count')?.textContent ?? '') && (window.__ranges?.passes?.length ?? 0) >= 1`,
          `${name}, ${n} characters`,
          60000,
        );
        // Wait for fonts and two animation frames so follow-up layout passes have settled.
        await cdp.evaluate(`(document.fonts?.ready ?? Promise.resolve()).then(
          () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
        )`);
        const ranges = await cdp.evaluate(`window.__ranges`);
        perPass.push(assertPassWorkBounded(name, n, ranges));
      }
      // Compare per-pass maxima rather than totals so load-dependent pass counts do not flake.
      assertNoGrowthWithText(name, perPass[0], perPass[1]);
    }
  } finally {
    await cdp?.close();
    server.close();
  }
});
