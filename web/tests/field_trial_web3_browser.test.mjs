// The debugger after the second field trial: an acceptance never shows green beside a review
// warning, a refusal says it is of the text as pasted, the right-to-left override card says how
// the text is stored with no policy, a skip link passes the policy controls, the policy picker
// comes first on a narrow page, chip text is at least 12 px, and choosing packs shows the pack it
// starts with.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

import { buildSite, launchChromiumCdp, requireChromiumBinary, startStaticServer } from "./chromium.mjs";

const CYRILLIC_LINK = "Verify at https://p\u0430ypal.com/login now";
const RLO_NAME = "Invoice from \u202Egnp.exe";

test("the debugger's verdicts, labels, keyboard path and layout after the second field trial", async () => {
  const site = buildSite("integrity-web3-");
  const { server, port } = await startStaticServer(site);
  let cdp;
  try {
    cdp = await launchChromiumCdp(requireChromiumBinary());
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    const viewport = (width) =>
      cdp.send("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
    const read = (selector) => cdp.evaluate(`document.querySelector(${JSON.stringify(selector)})?.innerText ?? null`);
    const readAll = (selector) =>
      cdp.evaluate(`Array.from(document.querySelectorAll(${JSON.stringify(selector)})).map((n) => n.innerText)`);
    const click = (selector) => cdp.evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
    const greenPills = () => cdp.evaluate(`document.querySelectorAll('.itd-verdict-pill.is-pass').length`);
    const open = async () => {
      await cdp.send("Page.navigate", { url: "about:blank" });
      await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/text-policy/` });
      await cdp.waitFor(`() => document.querySelector('[data-role="review-headline"]')?.textContent === 'Nothing to inspect yet'`, "the page");
    };
    const type = (text) =>
      cdp.evaluate(`(() => {
        const ta = document.querySelector('textarea[data-role="text-input"]');
        ta.value = ${JSON.stringify(text)};
        ta.dispatchEvent(new Event('input', { bubbles: true }));
      })()`);
    const settled = (verdict, clean) =>
      cdp.waitFor(
        `() => document.querySelector('[data-role="verdict-heading"]')?.textContent === ${JSON.stringify(verdict)} && document.querySelector('[data-role="clean-heading"]')?.textContent === ${JSON.stringify(clean)}`,
        `${verdict} | ${clean}`,
      );

    await viewport(1280);
    await open();

    // I5, G-p2a: prose accepts the look-alike link, and neither card shows green beside the warning.
    await click('[data-role="field-btn"][data-field-id="prose@1"]');
    await type(CYRILLIC_LINK);
    await settled("Accepted unchanged; the review still warns: 1", "Accepted; the review still warns: 1");
    assert.equal(await greenPills(), 0);
    assert.deepEqual(await readAll('[data-role="clean-unfixed"] li'), ["Mixed-script word: Check the odd letter, and retype the word in one alphabet."]);
    // The steps change nothing, so there is no copy of the same text to take away as clean.
    assert.equal(await cdp.evaluate(`document.querySelector('[data-part="cleaning"] button[data-role^="copy"]')`), null);

    // A repair inside the warned word, here composing a + U+0301, leaves the odd letter: the
    // review of the text the field would store still warns, so neither card is green. The field
    // refuses nothing, so nothing is suggested and the cleaning card cleans nothing.
    await type("Verify at https://p\u0430ypa\u0301l.com now");
    await settled("Accepted with 1 repair; the review still warns: 1", "Accepted with repairs; the review still warns: 1");
    assert.equal(await greenPills(), 0);
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="verdict-heading"]').className`), "itd-verdict-pill is-neutral");

    // A text the review leaves clear is still green, so the check above is not vacuous.
    await type("Plain words.");
    await settled("Accepted unchanged", "Accepted");
    assert.equal(await greenPills(), 2);

    // A repair that removes the only warned character leaves nothing to warn about.
    await click('[data-role="field-btn"][data-field-id="label@1"]');
    await type("note\u200Bbook");
    await settled("Accepted with 1 repair", "Accepted with repairs");
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="verdict-heading"]').className`), "itd-verdict-pill is-repaired");
    // W11: the stored value is named for what it is.
    assert.match(await read('[data-part="decision"] .itd-diff-grid'), /Text after repairs/);
    assert.doesNotMatch(await read("main"), /Stored text|Applied policy/);
    assert.equal(await read('[data-part="policy-string"] .itd-eyebrow'), "FIELD POLICY");

    // G-p2b, W11: a refusal is of the text as pasted, glossed beside the cleaning card's verdict.
    await click('[data-role="field-btn"][data-field-id="prose@1"]');
    await type(RLO_NAME);
    await settled("Refused as pasted", "Accepted after cleaning");
    assert.equal(
      await read('[data-role="verdict-gloss"]'),
      "A field with this policy would not store the text as pasted. Clean a copy, below, checks a cleaned version.",
    );

    // G-3b: with no policy, the override's card says how the text is stored and displayed.
    await click('[data-role="field-btn"][data-field-id="none"]');
    await cdp.waitFor(`() => document.querySelector('[data-role="verdict-heading"]')?.textContent === 'No field policy selected'`, "no policy");
    assert.deepEqual(await readAll('[data-role="review-warning"][data-reason="review:direction-override"] [data-role="review-note"]'), [
      'Stored as "gnp.exe", but most viewers display it as "exe.png".',
    ]);
    assert.equal(await read('[data-role="active-line-label"], .itd-active-line-label'), "Logical order (as stored)");

    // A single character after the override reads the same either way, so there is no sentence.
    await type("Invoice from \u202Ey");
    await cdp.waitFor(`() => document.querySelector('[data-role="review-detail"]')?.textContent.startsWith('15 characters') && document.querySelector('[data-role="review-warning"]') !== null`, "the one-character override");
    assert.equal(await read('[data-role="review-warning"][data-reason="review:direction-override"] [data-role="review-note"]'), null);

    // G-9b: chip text is at least 12 px, measured on every chip a dense text draws.
    await type(`a\tb${"\u200B".repeat(150)}x\u202Ey\u0003`);
    await cdp.waitFor(`() => document.querySelector('.itd-text-marker-pip.is-count') !== null && document.querySelector('.itd-reveal-token') !== null`, "the chips");
    const chips = await cdp.evaluate(`Array.from(document.querySelectorAll('.itd-code-chip, .itd-reveal-token, .itd-text-marker-pip.is-count, .itd-ex-outcome'))
      .filter((n) => n.getClientRects().length > 0)
      .map((n) => ({ chip: n.className, px: parseFloat(getComputedStyle(n).fontSize) }))`);
    assert.ok(chips.length > 3, "the text draws chips");
    assert.deepEqual(chips.filter((c) => c.px < 12), []);
    // More places than the lists keep: the review rows count the full scan, and the marked
    // chips, counted from the kept markers, say they count only those shown.
    assert.deepEqual(await readAll('[data-role="review-count"]'), ["1", "1", "150"]);
    assert.match(await read(".itd-marked-summary-count"), /^64 of 15\d marked:$/);
    const counted = (await readAll(".itd-marked-item-btn")).filter((label) => label.includes("×"));
    assert.ok(counted.length > 0 && counted.every((label) => label.endsWith(" shown")), JSON.stringify(counted));

    // G-4b: from the top of the page, the first Tab reaches a skip link, which moves the focus
    // to the editor. A click on the page title starts the keyboard path there.
    await open();
    for (const type of ["mousePressed", "mouseReleased"]) {
      await cdp.send("Input.dispatchMouseEvent", { type, x: 900, y: 20, button: "left", clickCount: 1 });
    }
    await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 });
    await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Tab", code: "Tab", windowsVirtualKeyCode: 9 });
    const skip = await cdp.evaluate(`(() => { const r = document.activeElement.getBoundingClientRect(); return { text: document.activeElement.textContent, width: r.width, top: r.top }; })()`);
    assert.equal(skip.text, "Skip to the text");
    assert.ok(skip.width > 40 && skip.top >= 0, `the focused skip link is visible: ${JSON.stringify(skip)}`);
    await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r" });
    await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
    await cdp.waitFor(`() => document.activeElement?.dataset.role === 'text-input'`, "the editor has the focus");
    assert.equal(await cdp.evaluate("location.hash"), "", "the skip link leaves the page link alone");

    // One name per character, the engine's, code first: each marked chip names its character as
    // the review card does, and so does the refusal that cites the marker.
    await type("let a = 1;\u001b[2J\tdone \u0003 x\u200By \u202Ez");
    await cdp.waitFor(`() => document.querySelectorAll('.itd-marked-item-btn').length === 5`, "the five chips");
    const chipLabels = await cdp.evaluate(`Array.from(document.querySelectorAll('.itd-marked-item-btn')).map((b) => b.lastChild.textContent)`);
    const reviewNames = await readAll('[data-role="review-warning"] .itd-review-what');
    for (const label of chipLabels) assert.match(label, /^U\+[0-9A-F]{4,6} [A-Z]/, label);
    for (const name of reviewNames) assert.ok(chipLabels.includes(name), `${name} is a chip label: ${JSON.stringify(chipLabels)}`);
    assert.ok(chipLabels.includes("U+001B ESCAPE") && reviewNames.includes("U+001B ESCAPE"));
    await click('[data-role="field-btn"][data-field-id="source@1"]');
    await cdp.waitFor(`() => document.querySelector('[data-role="verdict-heading"]')?.textContent === 'Refused as pasted'`, "the source refusal");
    assert.match(await read('[data-role="result-summary"]'), /^U\+001B ESCAPE is refused by /);

    // G-1b: every refusal card names what a match found in the engine's words, the odd letter
    // of a mixed-script word included, never the record's kind label.
    await click('[data-role="field-btn"][data-field-id="label@1"]');
    await type("Invoice \u202Egnp.exe from p\u0430ypal");
    await cdp.waitFor(`() => document.querySelector('[data-role="verdict-heading"]')?.textContent === 'Refused as pasted' && document.querySelector('[data-role="clean-heading"]')?.textContent === 'Still refused'`, "the two refusals");
    const mixedWords = "contains a word that mixes writing systems (U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word) after '...p.exe from p'";
    assert.ok((await readAll('[data-role="select-violation"]')).includes(`Mixed-script words: ${mixedWords}`));
    assert.deepEqual(await readAll('[data-part="cleaning"] .itd-cleaning-reasons li'), [`Mixed-script words: ${mixedWords}`]);
    assert.doesNotMatch(await read("main"), /word with incompatible scripts/);

    // A length limit makes the preset modified, in every label, as text-inspect says.
    await cdp.send("Page.navigate", { url: "about:blank" });
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/text-policy/#label:any:utf16=..4` });
    await cdp.waitFor(`() => document.querySelector('[data-role="review-headline"]')?.textContent === 'Nothing to inspect yet'`, "the limited label");
    await type("Hello");
    await cdp.waitFor(`() => document.querySelector('[data-role="decision-policy"]')?.textContent === 'Single-line label, modified:'`, "the modified label");
    assert.equal(await read('[data-part="policy-string"] [data-role="policy-label"]'), "Single-line label, modified");
    assert.equal(await read('[data-role="policy-diff-text"]'), "Single-line label, modified");
    await open();

    // G-5: choosing packs starts with Latin text ticked, and the page says so where it names the policy.
    await click('[data-role="field-btn"][data-field-id="label@1"]');
    await click('[data-role="repertoire-mode-btn"][data-mode="pack-union"]');
    await cdp.waitFor(`() => document.querySelector('[data-part="policy-string"] [data-role="policy-command"]')?.textContent.includes('--policy-string')`, "packs");
    assert.deepEqual(
      await cdp.evaluate(`Array.from(document.querySelectorAll('[data-role="pack-checkbox"]')).filter((b) => b.checked).map((b) => b.dataset.packId)`),
      ["latin-text@1"],
    );
    assert.match(await read('[data-role="policy-diff-text"]'), /Latin text/);
    assert.match(await read('[data-part="policy-string"]'), /Allowed characters\s+Latin text/);

    // G-t3a: on a narrow page the policy picker comes first, as in the tab order.
    await viewport(400);
    await type(CYRILLIC_LINK);
    await cdp.waitFor(`() => document.querySelector('[data-role="review-warning"]') !== null`, "the narrow page");
    const order = await cdp.evaluate(`({
      picker: document.querySelector('[data-slot="policy-head"]').getBoundingClientRect().bottom,
      text: document.querySelector('[data-slot="marked-text"]').getBoundingClientRect().top,
      overflow: document.documentElement.scrollWidth - window.innerWidth,
    })`);
    assert.ok(order.picker <= order.text, `the picker ends above the text: ${JSON.stringify(order)}`);
    assert.ok(order.overflow <= 1, `no horizontal overflow: ${order.overflow}px`);
  } finally {
    await cdp?.close();
    server.closeAllConnections?.();
    server.close();
    fs.rmSync(site, { recursive: true, force: true });
  }
});
