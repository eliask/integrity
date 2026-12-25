// What a moderator meets on the debugger's first screen, in real Chromium: a paste works on a
// freshly opened page, the strip above the editor and the review agree, a refused copy says so,
// an incomplete policy is shown as none, and no control is a duplicate tab stop.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

import { buildSite, launchChromiumCdp, requireChromiumBinary, startStaticServer } from "./chromium.mjs";

const CYRILLIC = "Hi, your account is locked. Verify at https://pаypal.com/login within 24 hours.";

test("the first screen takes a paste at once, agrees with itself, and says when a copy fails", async () => {
  const site = buildSite("integrity-web2-first-screen-");
  const { server, port } = await startStaticServer(site);
  let cdp;
  try {
    cdp = await launchChromiumCdp(requireChromiumBinary());
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
    const text = (selector) => cdp.evaluate(`document.querySelector(${JSON.stringify(selector)})?.innerText ?? null`);
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/text-policy/` });
    await cdp.waitFor(
      `() => document.querySelector('[data-role="review-headline"]')?.textContent === 'Nothing to inspect yet'`,
      "the first screen",
    );

    // Ctrl+V on a freshly opened page: the editor already has the focus, and a paste that lands on
    // the page itself goes into the editor.
    assert.equal(await cdp.evaluate(`document.activeElement?.dataset.role`), "text-input");
    await cdp.evaluate(`(() => {
      document.activeElement.blur();
      const data = new DataTransfer();
      data.setData('text/plain', ${JSON.stringify(CYRILLIC)});
      document.body.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
    })()`);
    await cdp.waitFor(
      `() => document.querySelector('[data-role="review-headline"]')?.textContent === 'Review recommended: 1 warning location'`,
      "the page-level paste",
    );
    assert.equal(await cdp.evaluate(`document.querySelector('textarea[data-role="text-input"]').value`), CYRILLIC);
    // A paste into another field stays there: the limit box does not feed the editor.
    await cdp.evaluate(`(() => {
      const box = document.querySelector('[data-role="length-max"]');
      box.focus();
      const data = new DataTransfer();
      data.setData('text/plain', 'x');
      box.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
    })()`);
    assert.equal(await cdp.evaluate(`document.querySelector('textarea[data-role="text-input"]').value`), CYRILLIC);

    // The strip above the editor agrees with the review: it marks the word, it does not say all is clear.
    assert.match(await text('[data-role="marked-list"], .itd-marked-list'), /^1 marked:/);
    assert.match(await text('.itd-marked-list'), /p\[а\]ypal/);
    assert.doesNotMatch(await text('.itd-marked-list'), /No hidden or special characters/);
    // The card says what the letter means and what to do, in the catalogue's words.
    assert.match(await text('[data-role="review-explanation"]'), /A word mixes letters from different alphabets/);
    assert.match(await text('[data-role="review-next-step"]'), /^What to do: Check the odd letter/);
    // No field policy refuses anything, so nothing is suggested or copied as cleaned, and there is
    // no command until the reader chooses a step. The cleaning card settles after the review, so
    // wait for its own result rather than for the review's.
    await cdp.waitFor(
      `() => { const heading = document.querySelector('[data-role="clean-heading"]')?.innerText; return heading != null && heading !== 'Cleaning\u2026'; }`,
      "the cleaning card",
    );
    assert.equal(await text('[data-role="clean-heading"]'), "Cannot be cleaned automatically");
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="copy-clean-proposed"]')`), null);
    assert.match(await text('[data-role="clean-unfixed"]'), /Mixed-script word: Check the odd letter/);
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="clean-command"]').hidden`), true);
    await cdp.evaluate(`document.querySelector('[data-role="clean-step"][data-step-id="controls"]').click()`);
    await cdp.waitFor(`() => document.querySelector('[data-role="clean-command"]')?.hidden === false`, "the command");
    assert.match(await text('[data-role="clean-command"]'), /^Equivalent command: text-inspect clean --policy-string 'tp1:\S+' --remove controls-except-tab-line-endings FILE$/);

    // A text the steps do change offers its copy; the browser refusing the write says so.
    await cdp.evaluate(`(() => {
      const box = document.querySelector('textarea[data-role="text-input"]');
      box.value = "echo hello\\u0003";
      box.dispatchEvent(new Event('input', { bubbles: true }));
      window.__refuse = true;
      Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: { writeText: async () => { if (window.__refuse) throw new Error('denied'); } },
      });
    })()`);
    await cdp.waitFor(`() => document.querySelector('[data-role="copy-clean-proposed"]') !== null`, "the cleaned copy");
    await cdp.evaluate(`document.querySelector('[data-role="copy-clean-proposed"]').click()`);
    await cdp.waitFor(`() => document.querySelector('[data-role="copy-failed"]') !== null`, "the refused copy");
    assert.equal(await text('[data-role="copy-clean-proposed"]'), "Could not copy");
    assert.match(await text('[data-role="copy-failed"]'), /The browser did not allow the copy\. Select the text above and copy it by hand\./);
    // A copy that works says "Copied" and drops the message.
    await cdp.evaluate(`window.__refuse = false`);
    await cdp.evaluate(`document.querySelector('[data-role="copy-clean-proposed"]').click()`);
    await cdp.waitFor(`() => document.querySelector('[data-role="copy-clean-proposed"]')?.innerText === 'Copied'`, "the copy");
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="copy-failed"]')`), null);

    // No two controls in the tab order share a name: the logical-order strip repeats the editor's
    // own markers and is not a second stop for each.
    const names = await cdp.evaluate(`(() => {
      const selector = 'a[href], button:not([disabled]), input:not([disabled]), select, textarea';
      return [...document.querySelectorAll(selector)]
        .filter((n) => n.tabIndex >= 0 && n.getClientRects().length > 0 && n.dataset.role !== 'clean-step')
        .map((n) => n.getAttribute('aria-label') ?? n.textContent.trim())
        .filter((name) => name && !['Show in text'].includes(name));
    })()`);
    assert.deepEqual(names.filter((name, i) => names.indexOf(name) !== i), []);
  } finally {
    await cdp?.close();
    server.closeAllConnections?.();
    server.close();
    fs.rmSync(site, { recursive: true, force: true });
  }
});

test("an incomplete policy shows no policy and offers no copy; a complete one shows its command", async () => {
  const site = buildSite("integrity-web2-policy-");
  const { server, port } = await startStaticServer(site);
  let cdp;
  try {
    cdp = await launchChromiumCdp(requireChromiumBinary());
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/text-policy/` });
    await cdp.waitFor(`() => document.querySelector('[data-role="review-headline"]')?.textContent === 'Nothing to inspect yet'`, "the page");
    const click = (selector) => cdp.evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
    const panel = () => cdp.evaluate(`(() => {
      const root = document.querySelector('[data-part="policy-string"]');
      return {
        hidden: root.hidden,
        label: root.querySelector('[data-role="policy-label"]').textContent,
        note: root.querySelector('[data-role="policy-label-note"]').textContent,
        string: root.querySelector('[data-role="policy-string"]').textContent,
        command: root.querySelector('[data-role="policy-command"]').textContent,
        copyDisabled: [...root.querySelectorAll('.itd-copy-row button')].map((b) => b.disabled),
        shown: root.innerText,
      };
    })()`);

    await click('[data-role="field-btn"][data-field-id="label@1"]');
    await cdp.waitFor(`() => /^#tp1:/.test(location.hash)`, "the label policy");
    await click('[data-role="repertoire-mode-btn"][data-mode="pack-union"]');
    // With packs the policy is no longer the preset as it is, so the command names it by its string.
    await cdp.waitFor(
      `() => document.querySelector('[data-part="policy-string"] [data-role="policy-command"]')?.textContent.includes('--policy-string')`,
      "packs",
    );
    let state = await panel();
    assert.equal(state.label, "Single-line label");
    assert.match(state.command, /^Equivalent command: text-inspect --policy-string 'tp1:/);
    assert.deepEqual(state.copyDisabled, [false, false]);

    // Choosing the pack again unticks it, which leaves the choice of packs empty: no policy.
    await click('[data-role="pack-checkbox"]');
    await cdp.waitFor(
      `() => document.querySelector('[data-part="policy-string"] [data-role="policy-label"]')?.textContent === 'No valid policy'`,
      "no valid policy",
    );
    state = await panel();
    assert.match(state.note, /pack/i);
    assert.equal(state.string, "");
    assert.equal(state.command, "");
    assert.deepEqual(state.copyDisabled, [true, true]);
    assert.doesNotMatch(state.shown, /tp1:/);
    assert.doesNotMatch(state.shown, /No limit/);
  } finally {
    await cdp?.close();
    server.closeAllConnections?.();
    server.close();
    fs.rmSync(site, { recursive: true, force: true });
  }
});

test("the first screen has no horizontal overflow at 400 px with the cards and the command", async () => {
  const site = buildSite("integrity-web2-narrow-");
  const { server, port } = await startStaticServer(site);
  let cdp;
  try {
    cdp = await launchChromiumCdp(requireChromiumBinary());
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: 400, height: 900, deviceScaleFactor: 1, mobile: false });
    await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/text-policy/#label@1:any` });
    await cdp.waitFor(`() => document.querySelector('[data-role="review-headline"]')?.textContent === 'Nothing to inspect yet'`, "the page");
    await cdp.evaluate(`(() => {
      const box = document.querySelector('textarea[data-role="text-input"]');
      box.value = ${JSON.stringify(`${CYRILLIC}\u0003`)};
      box.dispatchEvent(new Event('input', { bubbles: true }));
    })()`);
    await cdp.waitFor(`() => document.querySelector('[data-role="clean-command"]')?.textContent.includes('clean') && document.querySelector('[data-role="clean-heading"]')?.textContent !== 'Cleaning…'`, "the cards");
    const overflow = await cdp.evaluate(`document.documentElement.scrollWidth - window.innerWidth`);
    assert.ok(overflow <= 1, `the page is ${overflow}px wider than the window`);
  } finally {
    await cdp?.close();
    server.closeAllConnections?.();
    server.close();
    fs.rmSync(site, { recursive: true, force: true });
  }
});
