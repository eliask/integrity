// A text with more violations or characters than the engine keeps: the engine counts them all and
// marks the list truncated, and the page says it is not the whole list instead of presenting it
// as complete.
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

// What a reader sees of the result and of how complete it is.
const READ_PAGE = `(() => {
  const text = (sel) => {
    const node = document.querySelector(sel);
    return node && !node.hidden ? node.textContent : null;
  };
  return {
    verdict: text('[data-role="verdict-heading"]'),
    marked: text('.itd-marked-summary-count'),
    chips: Array.from(document.querySelectorAll('.itd-marked-item-btn')).map((b) => b.textContent),
    scope: text('[data-role="scope-bar"]'),
    violationsNote: text('[data-role="result-violations-note"]'),
    decisionNote: text('[data-role="result-incomplete-note"]'),
    panelNote: text('[data-role="policy-incomplete-note"]'),
  };
})()`;

// The markers the chips say are shown, summed: one kind of character can fill several chips.
const shownTotal = (chips) =>
  chips.reduce((sum, chip) => sum + Number(/×(\d+) shown$/.exec(chip)?.[1] ?? 0), 0);

const SCOPE = "All of it was checked, but some characters it found may not be marked.";

test("lists cut at the report limits say they are incomplete", async () => {
  const chromeBin = requireChromiumBinary();
  const site = buildSite("integrity-truncated-site-");
  const { server, port } = await startStaticServer(site);
  const shotsDir = process.env.TRUNCATED_SHOTS_DIR
    ? path.resolve(REPO_ROOT, process.env.TRUNCATED_SHOTS_DIR)
    : null;
  if (shotsDir) fs.mkdirSync(shotsDir, { recursive: true });

  let cdp;
  try {
    cdp = await launchChromiumCdp(chromeBin);
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 1280,
      height: 1000,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await openWithProsePolicy(cdp, `http://127.0.0.1:${port}/text-policy/`);
    await cdp.waitFor(
      "() => /^Accepted/.test(document.querySelector('[data-role=\"verdict-heading\"]')?.textContent ?? '')",
      "the first example",
    );

    const check = async (text, verdict, name) => {
      await cdp.evaluate(`(() => {
        const ta = document.querySelector('textarea[data-role="text-input"]');
        ta.value = ${JSON.stringify(text)};
        ta.dispatchEvent(new Event('input', { bubbles: true }));
      })()`);
      await cdp.waitFor(
        `() => document.querySelector('[data-role="verdict-heading"]')?.textContent === ${JSON.stringify(verdict)}
          && document.querySelector('[data-role="scope-bar"]')?.hidden === false`,
        name,
      );
      if (shotsDir) {
        const height = await cdp.evaluate("document.documentElement.scrollHeight");
        const { data } = await cdp.send("Page.captureScreenshot", {
          format: "png",
          captureBeyondViewport: true,
          clip: { x: 0, y: 0, width: 1280, height, scale: 1 },
        });
        fs.writeFileSync(path.join(shotsDir, `truncated-${name}.png`), Buffer.from(data, "base64"));
      }
      return cdp.evaluate(READ_PAGE);
    };

    // 300 right-to-left overrides, each refused by direction-overrides: 300 violations, more than the 64 a
    // refusal keeps, and 300 special characters, more than the 256 the page asks for. The counts
    // per rule are exact, so the rule list is whole.
    const refused = await check("a\u202E".repeat(300), "Refused as pasted", "refused");
    assert.equal(refused.marked, "64 of 300 special characters marked:");
    // A chip counts the markers drawn, not the characters in the text, so it says "shown".
    assert.equal(shownTotal(refused.chips), 64, refused.chips.join(" | "));
    assert.equal(refused.scope, SCOPE);
    assert.equal(
      refused.violationsNote,
      "This text has 300 rule matches against the policy (one place can match several rules); the page lists the first 64.",
    );
    assert.equal(
      refused.decisionNote,
      "This text has 300 special characters, more than the page marks.",
    );
    assert.equal(refused.panelNote, null);

    // 300 zero-width spaces, each repaired: more special characters than the engine keeps and
    // more repairs than one page of the repair ledger holds. The count is the engine's, not the
    // page's.
    const accepted = await check("\u200Ba".repeat(300), "Accepted with 300 repairs", "accepted");
    assert.equal(accepted.marked, "64 of 300 special characters marked:");
    assert.equal(shownTotal(accepted.chips), 64, accepted.chips.join(" | "));
    assert.equal(accepted.scope, SCOPE);
    assert.equal(
      accepted.decisionNote,
      "This text has 300 special characters, more than the page marks.",
    );
    assert.equal(
      accepted.panelNote,
      "This text has 300 repairs, more than the page lists, so other rules may also repair it.",
    );
  } finally {
    await cdp?.close();
    server.closeAllConnections?.();
    server.close();
    fs.rmSync(site, { recursive: true, force: true });
  }
});
