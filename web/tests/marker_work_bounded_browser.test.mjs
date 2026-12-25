// The work the page does to place the markers is bounded by the marker cap, not by the text. The
// engine lists at most 64 marked characters, and each one is placed with a bounded number of DOM
// measurements. A text of 12,000 zero-width spaces once took one measurement per character per
// marker, each costing time in proportion to the text, so the page never answered. The test counts
// the measurements, never the time, so it gives the same answer on any machine.
import test from "node:test";
import assert from "node:assert/strict";

import { buildSite, launchChromiumCdp, requireChromiumBinary, startStaticServer } from "./chromium.mjs";

const MARKER_CAP = 64;
// Placing one marker takes at most this many range measurements (one for the marker, 2 x the probe
// window of 24 while looking for a visible neighbour, and a few more for the line), and a text
// is laid out up to four times (input, resize observer, fonts).
const MEASUREMENTS_PER_MARKER = 2 * 24 + 6;
const PASSES = 4;
const BOUND = MARKER_CAP * MEASUREMENTS_PER_MARKER * PASSES;

const COUNTERS = `
  window.__ranges = { created: 0, measured: 0 };
  const create = Document.prototype.createRange;
  Document.prototype.createRange = function () { window.__ranges.created += 1; return create.call(this); };
  const measure = Range.prototype.getBoundingClientRect;
  Range.prototype.getBoundingClientRect = function () { window.__ranges.measured += 1; return measure.call(this); };
`;

const TEXTS = {
  "zero-width spaces": (n) => "\u200B".repeat(n),
  "right-to-left overrides": (n) => "\u202E".repeat(n),
  "one long word with hidden characters in it": (n) => "ab\u200B".repeat(n / 3),
};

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
      const counts = [];
      for (const n of [1200, 6000]) {
        await cdp.send("Page.navigate", { url: "about:blank" });
        await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/text-policy/` });
        await cdp.waitFor(
          `() => document.querySelector('[data-role="review-headline"]')?.textContent === 'Nothing to inspect yet'`,
          "the page",
        );
        await cdp.evaluate(`window.__ranges = { created: 0, measured: 0 }`);
        await cdp.evaluate(`(() => {
          const ta = document.querySelector('textarea[data-role="text-input"]');
          ta.value = ${JSON.stringify(make(n))};
          ta.dispatchEvent(new Event('input', { bubbles: true }));
        })()`);
        await cdp.waitFor(
          `() => /marked/.test(document.querySelector('.itd-marked-summary-count')?.textContent ?? '')`,
          `${name}, ${n} characters`,
          60000,
        );
        // Let the resize and font passes that follow the first layout finish.
        await new Promise((resolve) => setTimeout(resolve, 500));
        const ranges = await cdp.evaluate(`window.__ranges`);
        assert.ok(ranges.measured <= BOUND, `${name}, ${n} characters: ${ranges.measured} measurements, over ${BOUND}`);
        assert.ok(ranges.created <= BOUND, `${name}, ${n} characters: ${ranges.created} ranges, over ${BOUND}`);
        counts.push(ranges.measured);
      }
      // Five times the text, the same work: growth with the text shows as a larger count.
      assert.ok(counts[1] <= counts[0] * 1.25, `${name}: ${counts[0]} measurements for 1,200 characters, ${counts[1]} for 6,000`);
    }
  } finally {
    await cdp?.close();
    server.close();
  }
});
