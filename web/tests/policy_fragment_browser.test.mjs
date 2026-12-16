// The debugger keeps its policy in the URL fragment as a tp1: string. Opening a link restores
// the policy or shows why it cannot, and the panel shows the pinned string for text-inspect.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import {
  REPO_ROOT,
  buildSite,
  findChromiumBinary,
  launchChromiumCdp,
  startStaticServer,
} from "./chromium.mjs";

const VECTORS = JSON.parse(
  fs.readFileSync(path.join(REPO_ROOT, "text-policy/spec/vectors/vectors.json"), "utf8"),
).policy_strings;
const PINNED = /^tp1:[a-z0-9.-]+:[^:]+:[^:]+(:[^:]+)?:[0-9a-f]{16}$/;

// What a reader of the page sees of the policy, and what the address bar holds.
const READ_PAGE = `(() => {
  const q = (sel) => document.querySelector(sel);
  return {
    hash: location.hash,
    policyString: q('[data-part="policy-string"]:not([hidden]) [data-role="policy-string"]')?.textContent ?? null,
    linkError: q('[data-role="policy-link-error"]')?.textContent ?? null,
    linkErrorReason: q('[data-role="policy-link-error-reason"]')?.textContent ?? null,
    verdict: q('[data-role="verdict-heading"]')?.textContent ?? null,
    markers: document.querySelectorAll('.itd-marked-item-btn').length,
    field: q('[data-role="field-btn"][aria-pressed="true"]')?.dataset.fieldId ?? null,
    packMode: q('[data-role="repertoire-mode-btn"][data-mode="pack-union"]')?.getAttribute('aria-pressed') === 'true',
    packs: Array.from(document.querySelectorAll('[data-role="pack-checkbox"]'))
      .filter((cb) => cb.checked).map((cb) => cb.dataset.packId).sort(),
    head: q('[data-part="policy-head"]')?.innerText ?? '',
    stringPart: q('[data-part="policy-string"]:not([hidden])')?.innerText ?? null,
  };
})()`;

// Settled: the engine has answered, and the result or the refusal is on screen.
const SETTLED = `() => {
  const verdict = document.querySelector('[data-role="verdict-heading"]')?.textContent ?? '';
  const answered = document.querySelector('[data-role="policy-string"]') || document.querySelector('[data-role="policy-link-error"]');
  return answered && verdict && !verdict.startsWith('Checking');
}`;

test("the URL fragment keeps the policy as a tp1: string", async (t) => {
  const chromeBin = findChromiumBinary();
  if (!chromeBin) {
    t.skip("No Chromium binary available");
    return;
  }
  const site = buildSite("integrity-fragment-site-");
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "integrity-fragment-chrome-"));
  const { server, port } = await startStaticServer(site);
  const pageUrl = `http://127.0.0.1:${port}/text-policy/`;
  const shotsDir = process.env.FRAGMENT_SHOTS_DIR
    ? path.resolve(REPO_ROOT, process.env.FRAGMENT_SHOTS_DIR)
    : null;
  if (shotsDir) fs.mkdirSync(shotsDir, { recursive: true });

  let cdp;
  try {
    cdp = await launchChromiumCdp(chromeBin, profile);
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");

    const setViewport = async (width, height) => {
      await cdp.send("Emulation.setDeviceMetricsOverride", {
        width,
        height,
        deviceScaleFactor: 1,
        mobile: width < 600,
      });
      await cdp.evaluate("new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
    };
    const read = () => cdp.evaluate(READ_PAGE);
    const settle = (desc) => cdp.waitFor(SETTLED, desc);
    // A fresh load, never a same-document fragment navigation.
    const open = async (fragment, desc) => {
      await cdp.send("Page.navigate", { url: "about:blank" });
      await cdp.waitFor("() => location.href === 'about:blank'", "blank page");
      await cdp.send("Page.navigate", { url: fragment === null ? pageUrl : `${pageUrl}#${fragment}` });
      await settle(desc);
      return read();
    };
    // Checks that nothing, the long policy string included, is wider than a phone or a laptop
    // window, and saves screenshots when FRAGMENT_SHOTS_DIR names a folder.
    const checkSizes = async (name) => {
      for (const [width, height] of [[1280, 800], [390, 844]]) {
        await setViewport(width, height);
        const overflow = await cdp.evaluate("document.documentElement.scrollWidth - window.innerWidth");
        assert.ok(overflow <= 1, `${name} ${width}x${height}: page is ${overflow}px wider than the window`);
        if (!shotsDir) continue;
        const file = `fragment-${name}-${width}x${height}`;
        const { data } = await cdp.send("Page.captureScreenshot", { format: "png" });
        fs.writeFileSync(path.join(shotsDir, `${file}.png`), Buffer.from(data, "base64"));
        if (width < 600) {
          // On a narrow screen the policy string sits below the rules, out of the first view.
          const full = await cdp.evaluate("document.documentElement.scrollHeight");
          const shot = await cdp.send("Page.captureScreenshot", {
            format: "png",
            captureBeyondViewport: true,
            clip: { x: 0, y: 0, width, height: full, scale: 1 },
          });
          fs.writeFileSync(path.join(shotsDir, `${file}-full.png`), Buffer.from(shot.data, "base64"));
        }
      }
      await setViewport(1280, 800);
    };
    const expectRefused = async (input, reason, desc) => {
      const page = await open(input, desc);
      assert.equal(page.hash, `#${input}`, `${desc}: the link stays as it was`);
      assert.equal(page.stringPart, null, `${desc}: no policy string is offered`);
      assert.match(page.linkError ?? "", /The policy in this page's link was not applied\./, desc);
      assert.match(page.linkErrorReason ?? "", reason, desc);
      assert.equal(page.verdict, "Not checked", `${desc}: no result is shown as if a policy applied`);
      assert.equal(page.markers, 0, `${desc}: no characters are marked`);
      return page;
    };
    await setViewport(1280, 800);

    // Absent fragment: the default field, then the link names it.
    const defaults = await open(null, "no fragment");
    assert.match(defaults.policyString, PINNED);
    assert.match(defaults.policyString, /:prose@1:any:/);
    assert.equal(defaults.hash, `#${defaults.policyString}`);
    assert.equal(defaults.verdict, "Accepted with 1 repair");
    assert.equal(defaults.linkError, null);
    assert.match(
      defaults.stringPart,
      /Pass it to text-inspect --policy-string to check files with this exact policy\./,
    );

    // A valid pinned link: restored as it is, URL untouched.
    const label = VECTORS.valid.label;
    const restored = await open(label.string, "pinned label link");
    assert.equal(restored.hash, `#${label.string}`);
    assert.equal(restored.policyString, label.string);
    assert.equal(restored.field, "label@1");
    assert.deepEqual(restored.packs, ["greek-limited@1", "latin@1"]);
    assert.match(restored.head, /Length: at most 80 grapheme clusters\./);
    assert.equal(restored.linkError, null);
    assert.notEqual(restored.verdict, "Not checked");
    // One click selects the whole string, and the selection is exactly the pinned string.
    const box = await cdp.evaluate(`(() => {
      const r = document.querySelector('[data-role="policy-string"]').getBoundingClientRect();
      return { x: r.left + 12, y: r.top + r.height / 2 };
    })()`);
    for (const type of ["mousePressed", "mouseReleased"]) {
      await cdp.send("Input.dispatchMouseEvent", { type, ...box, button: "left", clickCount: 1 });
    }
    assert.equal(await cdp.evaluate("getSelection().toString()"), label.string);
    await cdp.evaluate("getSelection().removeAllRanges()");
    await checkSizes("restored");

    // A short link: resolved and rewritten to the pinned form. The `+` between packs survives.
    const prose = VECTORS.valid["base-prose"];
    assert.match(prose.short, /\+/);
    const short = await open(prose.short, "short link");
    assert.equal(short.hash, `#${prose.string}`);
    assert.equal(short.policyString, prose.string);
    assert.deepEqual(short.packs, ["greek-limited@1", "latin@1"]);
    assert.equal(short.verdict, "Refused");

    // Reload restores the same policy from the rewritten link.
    await cdp.send("Page.reload");
    await settle("reload");
    const reloaded = await read();
    assert.equal(reloaded.hash, `#${prose.string}`);
    assert.equal(reloaded.policyString, prose.string);
    assert.deepEqual(reloaded.packs, ["greek-limited@1", "latin@1"]);

    // Refused links keep the URL, explain why, and check nothing.
    const checksum = VECTORS.invalid["checksum-changed"].string;
    await expectRefused(checksum, /^Checksum does not match the policy\. At: [0-9a-f]{16}$/, "bad checksum");
    await checkSizes("invalid");
    // New text is not checked either while the link is refused.
    await cdp.evaluate(`(() => {
      const ta = document.querySelector('textarea[data-role="text-input"]');
      ta.value = 'note\\u200Bbook again';
      ta.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(
      "() => document.querySelector('[data-part=\"marked-text\"]')?.textContent?.includes('Characters not checked')",
      "typed text while refused",
    );
    const typed = await read();
    assert.equal(typed.verdict, "Not checked");
    assert.equal(typed.hash, `#${checksum}`);

    await expectRefused(
      VECTORS.invalid["unsupported-version"].string,
      /this build reads tp1\. At: tp2$/,
      "tp2 link",
    );
    const edition = VECTORS.invalid["edition-unsupported"].string;
    await expectRefused(edition, /^Edition is not supported by this build\. At: u19\.0\.0-e19\.0-cldr50-r1$/, "other edition");

    // Reset clears the refusal and writes the default policy into the link.
    await cdp.evaluate("document.querySelector('[data-role=\"policy-link-error\"] [data-role=\"reset-policy\"]').click()");
    await cdp.waitFor("() => !document.querySelector('[data-role=\"policy-link-error\"]')", "reset clears the refusal");
    await settle("after reset");
    const reset = await read();
    assert.equal(reset.policyString, defaults.policyString);
    assert.equal(reset.hash, `#${defaults.policyString}`);
    assert.equal(reset.verdict, "Accepted with 1 repair");

    // A repertoire edit keeps the named field.
    await cdp.evaluate("document.querySelector('[data-role=\"repertoire-mode-btn\"][data-mode=\"pack-union\"]').click()");
    await cdp.waitFor("() => location.hash.includes(':prose@1:latin@1:')", "packs keep prose@1");
    await settle("packs");
    const packs = await read();
    assert.match(packs.policyString, /^tp1:[^:]+:prose@1:latin@1:[0-9a-f]{16}$/);
    assert.equal(packs.hash, `#${packs.policyString}`);

    // A rule edit makes the policy unnamed, and the link follows.
    await cdp.evaluate(`(() => {
      const sel = document.querySelector('select[data-rule-id="emoji@1"]');
      sel.value = 'reject';
      sel.dispatchEvent(new Event('change', { bubbles: true }));
    })()`);
    await cdp.waitFor("() => location.hash.includes(':custom+prose@1:latin@1:emoji@1=reject:')", "rule edit");
    await settle("rule edit");
    const edited = await read();
    assert.equal(edited.hash, `#${edited.policyString}`);
    assert.match(edited.policyString, PINNED);

    // Editing the fragment applies the policy it names, or refuses it in place.
    await cdp.evaluate(`location.hash = ${JSON.stringify(label.short)}`);
    await cdp.waitFor(`() => location.hash === ${JSON.stringify(`#${label.string}`)}`, "edited fragment");
    await settle("edited fragment");
    const followed = await read();
    assert.equal(followed.policyString, label.string);
    assert.equal(followed.field, "label@1");
    await cdp.evaluate(`location.hash = ${JSON.stringify(checksum)}`);
    await cdp.waitFor("() => document.querySelector('[data-role=\"policy-link-error\"]')", "edited to a bad link");
    const badEdit = await read();
    assert.equal(badEdit.hash, `#${checksum}`);
    assert.equal(badEdit.verdict, "Not checked");
  } finally {
    await cdp?.close();
    server.closeAllConnections?.();
    server.close();
    fs.rmSync(site, { recursive: true, force: true });
    fs.rmSync(profile, { recursive: true, force: true });
  }
});
