// When the debugger is updated while a page is open, a worker the page starts later is a different
// build. It refuses to start, and the reader is told to reload instead of seeing results from a
// build the page's controls do not describe.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

import {
  buildSite,
  launchChromiumCdp,
  openWithProsePolicy,
  requireChromiumBinary,
  startStaticServer,
} from "./chromium.mjs";

const DECISION = `document.querySelector('[data-part="decision"]')?.innerText ?? ''`;

test("a worker of a newer build refuses to start, and the page asks the reader to reload", async () => {
  const chromeBin = requireChromiumBinary();
  const site = buildSite("integrity-build-mismatch-site-");
  const { server, port } = await startStaticServer(site);
  let cdp;
  try {
    cdp = await launchChromiumCdp(chromeBin);
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await openWithProsePolicy(cdp, `http://127.0.0.1:${port}/text-policy/`);
    await cdp.waitFor(`() => (${DECISION}).includes('Accepted with 1 repair')`, "first result", 60000);

    // The site is updated: the next worker to start finds another build.
    const metaPath = path.join(site, "text-policy/build-meta.json");
    const meta = JSON.parse(fs.readFileSync(metaPath, "utf8"));
    fs.writeFileSync(metaPath, JSON.stringify({ ...meta, build_id: "e".repeat(64) }));

    // The page's worker stops answering in time, so the client replaces it.
    const epoch = await cdp.evaluate(`(async () => {
      const { getSharedEngineClient } = await import("./app.mjs");
      const client = getSharedEngineClient();
      for (let i = 0; i < 50 && client.workerEpoch === "1"; i += 1) {
        await client.run({ op: "capabilities" }, { timeoutMs: 1 });
      }
      return client.workerEpoch;
    })()`);
    assert.notEqual(epoch, "1", "the worker was replaced");

    // Checking new text reaches the new worker, which is not the page's build.
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.value = 'note\\u200Bbook again';
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      `() => (${DECISION}).includes('The debugger was updated after this page opened.')`,
      "reload message",
      60000,
    );
    const decision = await cdp.evaluate(DECISION);
    assert.match(decision, /Reload the page to check text again\./);
    assert.doesNotMatch(decision, /Accepted with 1 repair/, "no result from the new build is shown");
    if (process.env.MISMATCH_SHOT) {
      const { data } = await cdp.send("Page.captureScreenshot", { format: "png" });
      fs.writeFileSync(process.env.MISMATCH_SHOT, Buffer.from(data, "base64"));
    }
  } finally {
    await cdp?.close();
    server.closeAllConnections?.();
    server.close();
    fs.rmSync(site, { recursive: true, force: true });
  }
});
