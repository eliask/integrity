// The debugger keeps its policy in the URL fragment as a pinned tp1: string. Opening a link
// restores the policy or shows why it cannot, a short form is rewritten to its pinned string,
// and the panel shows the policy's label, its parts and the pinned string for text-inspect.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";

import {
  REPO_ROOT,
  buildSite,
  launchChromiumCdp,
  requireChromiumBinary,
  startStaticServer,
} from "./chromium.mjs";

const VECTORS = JSON.parse(
  fs.readFileSync(path.join(REPO_ROOT, "text-policy/spec/vectors/vectors.json"), "utf8"),
).policy_strings;
const PINNED = /^tp1:[a-z0-9.-]+:[^:]+(:[^:]+)?:[0-9a-f]{16}$/;
const PROSE_ANY = VECTORS.short["prose@1:any"].pinned;
const PROSE_LATIN = VECTORS.valid["prose-latin"].string;

// What a reader of the page sees of the policy, and what the address bar holds.
const READ_PAGE = `(() => {
  const q = (sel) => document.querySelector(sel);
  const applied = (role) => q('[data-part="policy-string"]:not([hidden]) [data-role="' + role + '"]')?.textContent ?? null;
  return {
    href: location.href,
    hash: location.hash,
    policyString: applied('policy-string'),
    label: applied('policy-label'),
    repertoire: applied('policy-repertoire'),
    limits: applied('policy-limits'),
    bom: applied('policy-bom'),
    edition: applied('policy-edition'),
    linkError: q('[data-role="policy-link-error"]')?.textContent ?? null,
    linkErrorReason: q('[data-role="policy-link-error-reason"]')?.textContent ?? null,
    linkErrorEditions: q('[data-role="policy-link-error-editions"]')?.textContent ?? null,
    verdict: q('[data-role="verdict-heading"]')?.textContent ?? null,
    markers: document.querySelectorAll('.itd-marked-item-btn').length,
    field: q('[data-role="field-btn"][aria-pressed="true"]')?.dataset.fieldId ?? null,
    packs: Array.from(document.querySelectorAll('[data-role="pack-checkbox"]'))
      .filter((cb) => cb.checked).map((cb) => cb.dataset.packId).sort(),
    stringPart: q('[data-part="policy-string"]:not([hidden])')?.innerText ?? null,
  };
})()`;

// Settled: the engine has answered, and the result or the refusal is on screen.
const SETTLED = `() => {
  const verdict = document.querySelector('[data-role="verdict-heading"]')?.textContent ?? '';
  // With no field policy the verdict is the answer: no policy string is shown.
  const answered = document.querySelector('[data-part="policy-string"]:not([hidden])') || document.querySelector('[data-role="policy-link-error"]') || verdict === 'No field policy selected';
  return answered && verdict && !verdict.startsWith('Checking');
}`;

test("the URL fragment keeps the policy as a pinned tp1: string", async (t) => {
  const chromeBin = requireChromiumBinary();
  const site = buildSite("integrity-fragment-site-");
  const { server, port } = await startStaticServer(site);
  const pageUrl = `http://127.0.0.1:${port}/text-policy/`;
  const shotsDir = process.env.FRAGMENT_SHOTS_DIR
    ? path.resolve(REPO_ROOT, process.env.FRAGMENT_SHOTS_DIR)
    : null;
  if (shotsDir) fs.mkdirSync(shotsDir, { recursive: true });
  // Each link a reader would share: the whole URL here, and the fragment with its `#`, which is
  // what the policy adds to the page's own address.
  const lengths = [];
  const measure = (what, href) => lengths.push({ what, url: href.length, fragment: href.length - pageUrl.length });

  let cdp;
  try {
    cdp = await launchChromiumCdp(chromeBin);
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
    const setRule = async (ruleId, action) => {
      await cdp.evaluate(`(() => {
        const sel = document.querySelector('select[data-rule-id="${ruleId}"]');
        sel.value = '${action}';
        sel.dispatchEvent(new Event('change', { bubbles: true }));
      })()`);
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
      assert.equal(page.stringPart, null, `${desc}: no policy is shown as applied`);
      assert.match(page.linkError ?? "", /The policy in this page's link was not applied\./, desc);
      assert.match(page.linkErrorReason ?? "", reason, desc);
      assert.equal(page.verdict, "Not checked", `${desc}: no result is shown as if a policy applied`);
      assert.equal(page.markers, 0, `${desc}: no characters are marked`);
      return page;
    };
    await setViewport(1280, 800);

    // Absent fragment: no field policy, so no verdict, and the link names no policy.
    const defaults = await open(null, "no fragment");
    assert.equal(defaults.field, "none");
    assert.equal(defaults.policyString, null);
    assert.equal(defaults.hash, "");
    assert.equal(defaults.verdict, "No field policy selected");
    assert.equal(defaults.linkError, null);

    // A preset link: restored as it is, with the preset's name and each part of the policy.
    const preset = await open(PROSE_ANY, "preset link");
    assert.equal(preset.hash, `#${PROSE_ANY}`);
    assert.equal(preset.policyString, PROSE_ANY);
    assert.equal(preset.field, "prose@1");
    assert.deepEqual(
      [preset.label, preset.repertoire, preset.limits, preset.bom, preset.edition],
      ["Multiline prose", "Any writing system", "No limit", "Checked as text", "u18.0.0-e18.0-cldr49-r1"],
    );
    measure("preset link (prose@1, any writing system)", preset.href);

    // A pinned link with packs and a limit: restored as it is, URL untouched.
    const label = VECTORS.valid["label-latin-greek-max-80"];
    const restored = await open(label.string, "pinned label link");
    assert.equal(restored.hash, `#${label.string}`);
    assert.equal(restored.policyString, label.string);
    assert.equal(restored.field, "label@1");
    assert.equal(restored.label, "Single-line label, modified");
    assert.deepEqual(restored.packs, ["greek-text@1", "latin-text@1"]);
    assert.equal(restored.repertoire, "Greek text and Latin text");
    assert.equal(restored.limits, "At most 80 grapheme clusters");
    assert.equal(restored.linkError, null);
    assert.notEqual(restored.verdict, "Not checked");
    // One click selects the whole string, and the selection is exactly the pinned string.
    const box = await cdp.evaluate(`(() => {
      const code = document.querySelector('[data-role="policy-string"]');
      code.scrollIntoView({ block: "center" });
      const r = code.getBoundingClientRect();
      return { x: r.left + 12, y: r.top + r.height / 2 };
    })()`);
    for (const type of ["mousePressed", "mouseReleased"]) {
      await cdp.send("Input.dispatchMouseEvent", { type, ...box, button: "left", clickCount: 1 });
    }
    assert.equal(await cdp.evaluate("getSelection().toString()"), label.string);
    await cdp.evaluate("getSelection().removeAllRanges()");
    await checkSizes("restored");

    // A short-form link: resolved and rewritten to the pinned form. The `+` between packs survives.
    const short = VECTORS.short["label@1:greek-text@1+latin-text@1:graphemes=..80"];
    assert.match(short.short, /\+/);
    const opened = await open(short.short, "short link");
    assert.equal(opened.hash, `#${short.pinned}`);
    assert.equal(opened.policyString, short.pinned);
    assert.deepEqual(opened.packs, ["greek-text@1", "latin-text@1"]);
    measure(`short-form link as opened (${short.short})`, `${pageUrl}#${short.short}`);
    measure("the same link rewritten to its pinned string", opened.href);

    // Reload restores the same policy from the rewritten link.
    await cdp.send("Page.reload");
    await settle("reload");
    const reloaded = await read();
    assert.equal(reloaded.hash, `#${short.pinned}`);
    assert.equal(reloaded.policyString, short.pinned);
    assert.deepEqual(reloaded.packs, ["greek-text@1", "latin-text@1"]);

    // Refused links keep the URL, explain why, and check nothing.
    const checksum = VECTORS.invalid["checksum-changed"].string;
    const badChecksum = await expectRefused(checksum, /^Checksum does not match the policy\. At: [0-9a-f]{16}$/, "bad checksum");
    assert.equal(badChecksum.linkErrorEditions, null);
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
    const otherEdition = await expectRefused(edition, /^Edition is not supported by this build\. At: u19\.0\.0-e19\.0-cldr50-r1$/, "other edition");
    // Never opened under this build's edition: the reader is told which edition it has.
    assert.equal(
      otherEdition.linkErrorEditions,
      "This debugger has only edition u18.0.0-e18.0-cldr49-r1. To check text with the link's edition, open the link in a debugger that has it.",
    );

    // Reset clears the refusal and the link: the page is back to no field policy.
    await cdp.evaluate("document.querySelector('[data-role=\"policy-link-error\"] [data-role=\"reset-policy\"]').click()");
    await cdp.waitFor("() => !document.querySelector('[data-role=\"policy-link-error\"]')", "reset clears the refusal");
    await settle("after reset");
    const reset = await read();
    assert.equal(reset.policyString, null);
    assert.equal(reset.hash, "");
    assert.equal(reset.verdict, "No field policy selected");

    // Choosing a field shows its policy, and writes it into the link.
    await cdp.evaluate("document.querySelector('[data-role=\"field-btn\"][data-field-id=\"prose@1\"]').click()");
    await cdp.waitFor(`() => location.hash === ${JSON.stringify(`#${PROSE_ANY}`)}`, "prose chosen");
    await settle("prose chosen");
    const chosen = await read();
    assert.equal(chosen.verdict, "Accepted unchanged");
    assert.equal(chosen.policyString, PROSE_ANY);
    // The command that checks files with this policy: a preset as it is is named, as the CLI does.
    assert.match(chosen.stringPart, /Equivalent command: text-inspect --policy prose@1 FILE/);
    // The reader learns what the edition is and that the string and the link keep it.
    assert.match(chosen.stringPart, /Both name the Unicode edition, the character data the policy checks with/);

    // A repertoire edit is not a rule edit: the label stays the preset's.
    await cdp.evaluate("document.querySelector('[data-role=\"repertoire-mode-btn\"][data-mode=\"pack-union\"]').click()");
    await cdp.waitFor(`() => location.hash === ${JSON.stringify(`#${PROSE_LATIN}`)}`, "packs");
    await settle("packs");
    const packs = await read();
    assert.equal(packs.policyString, PROSE_LATIN);
    // A policy that changes a preset is named exactly, by its pinned string.
    assert.match(packs.stringPart, new RegExp(`Equivalent command: text-inspect --policy-string '${PROSE_LATIN}' FILE`));
    assert.equal(packs.label, "Multiline prose");
    assert.equal(packs.repertoire, "Latin text");

    // An edited preset: a rule edit makes the policy the preset, modified, and the link follows.
    await setRule("emoji@1", "reject");
    await cdp.waitFor("() => location.hash.includes(',emoji@1=reject,')", "rule edit");
    await settle("rule edit");
    const edited = await read();
    assert.equal(edited.hash, `#${edited.policyString}`);
    assert.match(edited.policyString, PINNED);
    assert.equal(edited.label, "Multiline prose, modified");
    assert.equal(edited.field, "prose@1", "the preset stays the starting point");
    measure("edited preset (prose@1 with Latin, emoji refused)", edited.href);
    await checkSizes("edited");

    // Editing back to the preset's exact expansion names the preset again.
    await setRule("emoji@1", "permit");
    await cdp.waitFor(`() => location.hash === ${JSON.stringify(`#${PROSE_LATIN}`)}`, "edit back");
    await settle("edit back");
    const back = await read();
    assert.equal(back.policyString, PROSE_LATIN);
    assert.equal(back.label, "Multiline prose");
    measure("edited back to the exact expansion (prose@1 with Latin)", back.href);

    // Editing the fragment applies the policy it names, or refuses it in place.
    await cdp.evaluate(`location.hash = ${JSON.stringify(short.short)}`);
    await cdp.waitFor(`() => location.hash === ${JSON.stringify(`#${short.pinned}`)}`, "edited fragment");
    await settle("edited fragment");
    const followed = await read();
    assert.equal(followed.policyString, short.pinned);
    assert.equal(followed.field, "label@1");
    await cdp.evaluate(`location.hash = ${JSON.stringify(checksum)}`);
    await cdp.waitFor("() => document.querySelector('[data-role=\"policy-link-error\"]')", "edited to a bad link");
    const badEdit = await read();
    assert.equal(badEdit.hash, `#${checksum}`);
    assert.equal(badEdit.verdict, "Not checked");

    for (const { what, url, fragment } of lengths) {
      t.diagnostic(`${what}: fragment ${fragment} characters, URL ${url} characters`);
    }
  } finally {
    await cdp?.close();
    server.closeAllConnections?.();
    server.close();
    fs.rmSync(site, { recursive: true, force: true });
  }
});
