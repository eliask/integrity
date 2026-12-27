// The debugger after the third field trial: a repaired text is never accepted "as it is" or green,
// an incomplete pack choice stays incomplete whatever limit is typed, advice names this page's
// controls and no command-line flag, one word counts rule matches, a file is not "pasted", an
// empty final line says what it is, a pack says what it does not limit, the review opens with one
// line, and a UTF-16 file is read as the signature says or as the reader chooses.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { buildSite, launchChromiumCdp, requireChromiumBinary, startStaticServer } from "./chromium.mjs";

const q = (selector) => JSON.stringify(selector);

test("the debugger after the third field trial", async () => {
  const site = buildSite("integrity-round3-web-");
  const { server, port } = await startStaticServer(site);
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "integrity-round3-files-"));
  let cdp;
  try {
    cdp = await launchChromiumCdp(requireChromiumBinary());
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");
    await cdp.send("DOM.enable");
    const read = (selector) => cdp.evaluate(`document.querySelector(${q(selector)})?.innerText ?? null`);
    const attr = (selector, name) => cdp.evaluate(`document.querySelector(${q(selector)})?.getAttribute(${q(name)}) ?? null`);
    const click = (selector) => cdp.evaluate(`document.querySelector(${q(selector)}).click()`);
    const open = async () => {
      await cdp.send("Page.navigate", { url: "about:blank" });
      await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/text-policy/` });
      await cdp.waitFor(`() => document.querySelector('[data-role="review-headline"]')?.textContent === 'Nothing to inspect yet'`, "the page");
      // Counts how often the verdict has shown "Checking text..." since the last trigger.
      await cdp.evaluate(`(() => {
        window.__checks = 0;
        const note = () => {
          if (document.querySelector('[data-role="verdict-heading"]')?.textContent === 'Checking text\u2026') window.__checks += 1;
        };
        new MutationObserver(note).observe(document.body, { subtree: true, childList: true, characterData: true });
        note();
      })()`);
    };
    // Every step that starts an evaluation calls this first, so verdict can tell that evaluation's
    // result from an earlier one with the same heading: the page passes through "Checking text..."
    // for each new text, policy or encoding.
    const trigger = () => cdp.evaluate("window.__checks = 0");
    const pick = async (fieldId) => (await trigger(), click(`[data-role="field-btn"][data-field-id="${fieldId}"]`));
    const type = async (text) =>
      (await trigger(), cdp.evaluate(`(() => {
        const ta = document.querySelector('textarea[data-role="text-input"]');
        ta.value = ${JSON.stringify(text)};
        ta.dispatchEvent(new Event('input', { bubbles: true }));
      })()`));
    const paste = async (text) =>
      (await trigger(), cdp.evaluate(`(() => {
        const ta = document.querySelector('textarea[data-role="text-input"]');
        ta.focus();
        const data = new DataTransfer();
        data.setData('text/plain', ${JSON.stringify(text)});
        ta.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
      })()`));
    // The verdict has settled, and the cleaning card under it is no longer "Cleaning...".
    const verdict = (heading) =>
      cdp.waitFor(
        `() => window.__checks > 0 && document.querySelector('[data-role="verdict-heading"]')?.textContent === ${JSON.stringify(heading)} && !/^Cleaning/.test(document.querySelector('[data-role="clean-heading"]')?.textContent ?? 'Cleaning')`,
        heading,
      );
    const openFile = async (name, bytes) => {
      await trigger();
      const file = path.join(scratch, name);
      fs.writeFileSync(file, bytes);
      const { root } = await cdp.send("DOM.getDocument");
      const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: root.nodeId, selector: 'input[type="file"]' });
      await cdp.send("DOM.setFileInputFiles", { files: [file], nodeId });
    };
    const chooseEncoding = async (id) =>
      (await trigger(), cdp.evaluate(`(() => {
        const s = document.querySelector('[data-role="file-encoding"]');
        s.value = ${JSON.stringify(id)};
        s.dispatchEvent(new Event('change', { bubbles: true }));
      })()`));
    // The page's own words, apart from the equivalent commands it prints on purpose.
    const prose = () =>
      cdp.evaluate(`(() => {
        const main = document.querySelector('main').cloneNode(true);
        for (const n of main.querySelectorAll('[data-role="clean-command"], [data-part="policy-string"], code, pre')) n.remove();
        return main.innerText;
      })()`);
    const noFlags = async (what) => assert.doesNotMatch(await prose(), /(^|\s)--[a-z]/, `${what}: a command-line flag in the page's own words`);

    await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
    await open();

    // 3r-502: repairs were made and the review warns about the pasted text, so the cleaning card is
    // not green and does not say the field accepts the text as it is.
    await pick("prose@1");
    await type("Free\u200B gift\u200B card\u200B click\u200B here");
    await verdict("Accepted with 4 repairs");
    assert.equal(await read('[data-role="clean-heading"]'), "Accepted with repairs");
    assert.equal(await attr('[data-role="clean-heading"]', "class"), "itd-verdict-pill is-repaired");
    assert.doesNotMatch(await read('[data-part="cleaning"]'), /as it is/);
    assert.equal(await cdp.evaluate(`document.querySelectorAll('.itd-cleaning .itd-verdict-pill.is-pass').length`), 0);
    // A text the field leaves alone is still green, so the check is not vacuous.
    await type("Plain words.");
    await verdict("Accepted unchanged");
    assert.equal(await read('[data-role="clean-heading"]'), "Accepted");
    assert.match(await read('[data-role="clean-summary"]'), /accepts the text as it is/);

    // 3r-601: typing a limit while no pack is ticked leaves the policy incomplete, with nothing to copy.
    await open();
    await pick("label@1");
    await click('[data-role="repertoire-mode-btn"][data-mode="pack-union"]');
    await click('[data-role="pack-checkbox"]');
    const incomplete = async (when) => {
      assert.match(await read('[data-part="policy-string"]'), /No valid policy/, when);
      assert.doesNotMatch(await read('[data-part="policy-string"]'), /tp1:/, when);
      assert.equal(
        await cdp.evaluate(`Array.from(document.querySelectorAll('[data-part="policy-string"] button')).every((b) => b.disabled)`),
        true,
        `${when}: the copy buttons are off`,
      );
      assert.equal(await cdp.evaluate("location.hash"), "", `${when}: the page link names no policy`);
    };
    await incomplete("before a limit");
    for (const [role, value] of [["length-min", "3"], ["length-max", "32"]]) {
      await cdp.evaluate(`document.querySelector('[data-role="${role}"]').focus()`);
      await cdp.send("Input.insertText", { text: value });
      await cdp.waitFor(`() => document.querySelector('[data-role="${role}"]').value === ${JSON.stringify(value)}`, role);
      // Deterministic barrier: flush microtasks and two animation frames so any synchronous or
      // queued policy update has painted (replaces the 300 ms sleep).
      await cdp.evaluate("new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => queueMicrotask(resolve))))");
      await incomplete(`after typing ${value}`);
    }
    // The limits wait for the pack choice and apply once it is complete.
    await click('[data-role="pack-checkbox"]');
    await cdp.waitFor(`() => /3 to 32 grapheme clusters/.test(document.querySelector('[data-part="policy-string"]')?.innerText ?? '')`, "the limits with the pack");

    // 3a-025, 3a-027: advice names this page's controls, never a command-line flag.
    await open();
    await pick("prose@1");
    await paste("Join\uFEFFed file");
    await verdict("Refused as pasted");
    await noFlags("an interior U+FEFF");
    assert.match(await read('[data-role="clean-advice"]'), /delete it from the text if it is a signature/);
    await pick("label@1");
    await paste("Hello\u200F world");
    await verdict("Refused as pasted");
    await noFlags("a direction mark");
    assert.match(await read('[data-role="clean-advice"]'), /set Direction marks to Repair in the rule list below/);
    await pick("prose@1");
    await paste("see [3\u0003 on");
    await verdict("Refused as pasted");
    await noFlags("a control inside a line");

    // 3d-010: the count of violations is "rule matches", never "places".
    await open();
    await pick("label@1");
    await type("a\u202E".repeat(300));
    await verdict("Refused as pasted");
    await cdp.waitFor(`() => document.querySelector('[data-role="result-violations-note"]')`, "the note");
    assert.equal(
      await read('[data-role="result-violations-note"]'),
      "This text has 600 rule matches against the policy (one place can match several rules); the page lists the first 64.",
    );

    // 3d-013: a file is refused "as the file is", a pasted text "as pasted".
    await open();
    await pick("label@1");
    await openFile("rlo.txt", Buffer.from("name\u202Egnp.exe\n", "utf8"));
    await verdict("Refused as the file is");
    assert.match(await read('[data-part="decision"]'), /would not store the file's text as it is/);
    assert.doesNotMatch(await read('[data-part="decision"]'), /pasted/);
    await paste("name\u202Egnp.exe");
    await verdict("Refused as pasted");

    // 3a-028: the empty line after a final line break says so, instead of numbering past the count.
    await open();
    await pick("prose@1");
    await type("Hello there.\n");
    await cdp.waitFor(`() => /1 line/.test(document.querySelector('[data-role="review-detail"]')?.textContent ?? '')`, "the count");
    assert.match(await read('[data-part="marked-text"]'), /Empty line 2, after the last line break/);
    assert.doesNotMatch(await read('[data-part="marked-text"]'), /^Line 2 /m);

    // 3r-503: a pack says it limits writing systems, not look-alikes inside one.
    await open();
    await pick("label@1");
    await click('[data-role="repertoire-mode-btn"][data-mode="pack-union"]');
    assert.match(await read('[data-role="pack-limit-note"]'), /does not stop a look-alike inside one system, such as a dotless i \(U\+0131\)/);

    // 3r-504: the review opens with one line naming the first warning.
    await open();
    await type("Please log in at p\u0430ypal.com today.");
    await cdp.waitFor(`() => document.querySelector('[data-role="review-summary"]')`, "the summary");
    assert.equal(await read('[data-role="review-summary"]'), "Mixed-script word: p[U+0430]ypal (Cyrillic)");
    await type("Note \u{E0069}\u{E0067}\u{E006E}\u{E006F}\u{E0072}\u{E0065}");
    await cdp.waitFor(`() => /spell hidden text/.test(document.querySelector('[data-role="review-summary"]')?.textContent ?? '')`, "the tag summary");
    assert.equal(await read('[data-role="review-summary"]'), "Hidden tag characters: 6 tag characters spell hidden text");
    await type("Plain words.");
    await cdp.waitFor(`() => document.querySelector('[data-role="review-headline"]')?.textContent === 'No inspection warnings'`, "no warnings");
    assert.equal(await read('[data-role="review-summary"]'), null);

    // 3a-019, 3d-011: a UTF-16 file with a signature is read as UTF-16; one without says what it
    // looks like and can be read as the reader chooses; malformed UTF-16 is refused.
    const utf16le = (text, bom) => Buffer.concat([bom ? Buffer.from([0xff, 0xfe]) : Buffer.alloc(0), Buffer.from(text, "utf16le")]);
    const utf16be = (text) => Buffer.from(utf16le(text, false)).swap16();
    await open();
    await pick("prose@1");
    await openFile("bom.txt", utf16le("Hi\u200B x\n", true));
    await verdict("Accepted with 2 repairs");
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="file-encoding"]').value`), "utf-16le");
    assert.match(await read('[data-role="source-badge"]'), /UTF-16LE \(\d+ bytes\)/);
    await openFile("nobom-le.txt", utf16le("Hi\u200B x\n", false));
    await verdict("Refused as the file is");
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="file-encoding"]').value`), "utf-8");
    assert.equal(
      await read('[data-role="file-encoding-hint"]'),
      "Looks like UTF-16LE without a byte-order mark. Choose UTF-16LE under File encoding to read it that way.",
    );
    await chooseEncoding("utf-16le");
    await verdict("Accepted with 1 repair");
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="file-encoding-hint"]').hidden`), true);
    await openFile("nobom-be.txt", utf16be("Hi \u{1F600}x\u200Bz ok\n"));
    await verdict("Refused as the file is");
    assert.match(await read('[data-role="file-encoding-hint"]'), /^Looks like UTF-16BE/);
    await chooseEncoding("utf-16be");
    await verdict("Accepted with 1 repair");
    await openFile("odd.txt", Buffer.concat([utf16le("Hi", true), Buffer.from([0])]));
    await verdict("Refused as the file is");
    assert.match(await read('[data-part="decision"]'), /Invalid UTF-16LE byte sequence/);
    await openFile("lone.txt", Buffer.from([0xff, 0xfe, 0x48, 0x00, 0x3d, 0xd8, 0x69, 0x00]));
    await verdict("Refused as the file is");
    assert.match(await read('[data-part="decision"]'), /Invalid UTF-16LE byte sequence/);
    // Plain UTF-8 offers the choice and no hint.
    await openFile("plain.txt", Buffer.from("Hello\n", "utf8"));
    await verdict("Accepted unchanged");
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="file-encoding"]').value`), "utf-8");
    assert.equal(await cdp.evaluate(`document.querySelector('[data-role="file-encoding-hint"]').hidden`), true);
  } finally {
    await cdp?.close();
    server.close();
    fs.rmSync(scratch, { recursive: true, force: true });
  }
});
