// A text with more matches than the engine's report keeps: the engine reports such a list as
// truncated and counts the rest, and the page says it is not the whole list instead of
// presenting it as complete.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import {
  REPO_ROOT,
  buildSite,
  launchChromiumCdp,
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
    scope: text('[data-role="scope-bar"]'),
    decisionNote: text('[data-role="result-incomplete-note"]'),
    panelNote: text('[data-role="policy-incomplete-note"]'),
  };
})()`;

const SCOPE = "All of it was checked, but some characters it found may not be marked.";

test("lists cut at the report limits say they are incomplete", async () => {
  const chromeBin = requireChromiumBinary();
  const site = buildSite("integrity-truncated-site-");
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "integrity-truncated-chrome-"));
  const { server, port } = await startStaticServer(site);
  const shotsDir = process.env.TRUNCATED_SHOTS_DIR
    ? path.resolve(REPO_ROOT, process.env.TRUNCATED_SHOTS_DIR)
    : null;
  if (shotsDir) fs.mkdirSync(shotsDir, { recursive: true });

  let cdp;
  try {
    cdp = await launchChromiumCdp(chromeBin, profile);
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Emulation.setDeviceMetricsOverride", {
      width: 1280,
      height: 1000,
      deviceScaleFactor: 1,
      mobile: false,
    });
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/text-policy/` });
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

    // 300 right-to-left overrides, each refused by two rules: 600 rule matches, more than the 64
    // the page asks the engine to keep, and 300 special characters, more than its 256.
    const refused = await check("a\u202E".repeat(300), "Refused", "refused");
    assert.equal(refused.marked, "64 marked (may be incomplete):");
    assert.equal(refused.scope, SCOPE);
    const matches =
      "This text has 600 rule matches, more than the page lists, so other rules may also refuse it.";
    assert.equal(refused.decisionNote, matches);
    assert.equal(refused.panelNote, matches);

    // 300 no-break spaces, each repaired: more special characters than the engine keeps and more
    // repairs than one page of the repair ledger holds. The count is the engine's, not the page's.
    const accepted = await check("\u00A0a".repeat(300), "Accepted with 300 repairs", "accepted");
    assert.equal(accepted.marked, "64 marked (may be incomplete):");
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
    fs.rmSync(profile, { recursive: true, force: true });
  }
});
