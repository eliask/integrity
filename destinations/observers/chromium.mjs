// Observes what headless Chromium shows for each stored value: the lines a reader sees, whether a
// label puts any ink on the screen, its accessible name, and what a required form field submits.
// It reads a job file of observations to make and prints one JSON object of results. It measures
// the browser's own layout, accessibility tree and form validation; it parses nothing itself.
//
// Usage: node destinations/observers/chromium.mjs JOB.json > results.json
import { createHash } from "node:crypto";
import fs from "node:fs";
import { launchChromiumCdp, requireChromiumBinary } from "../../web/tests/chromium.mjs";

const PAGE = `<!doctype html><html lang="en"><head><meta charset="utf-8"><style>
  html, body { margin: 0; padding: 0; background: #fff; color: #000; }
  body { font: 16px/24px "DejaVu Sans"; padding: 16px; }
  #slot { width: 320px; height: 24px; overflow: hidden; list-style: none; }
  #label { color: #000; text-decoration: none; }
</style></head><body><div id="root"></div></body></html>`;

// The visible characters of each line box, in document order. A character is visible when the
// layout gives it a box of nonzero width; characters whose boxes overlap vertically share a line.
// A character takes its last box, because Chromium also gives the letter after a soft-hyphen
// break the hyphen's box on the line above. A line feed, tab or carriage return that the layout
// shows takes the place of a space, as CSS white-space processing renders it.
const LINES = `(root) => {
  const range = document.createRange();
  const glyphs = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    let offset = 0;
    for (const ch of node.data) {
      range.setStart(node, offset);
      range.setEnd(node, offset + ch.length);
      offset += ch.length;
      const rect = [...range.getClientRects()].filter((r) => r.width > 0).pop();
      const shown = ch === "\\t" || ch === "\\n" || ch === "\\r" ? " " : ch;
      if (rect) glyphs.push({ ch: shown, top: rect.top, bottom: rect.bottom, right: rect.right });
    }
  }
  const lines = [];
  for (const glyph of glyphs) {
    const line = lines.find((l) => glyph.top < l.bottom && glyph.bottom > l.top);
    if (line) {
      line.text += glyph.ch;
      line.top = Math.min(line.top, glyph.top);
      line.bottom = Math.max(line.bottom, glyph.bottom);
      line.right = Math.max(line.right, glyph.right);
    } else {
      lines.push({ text: glyph.ch, top: glyph.top, bottom: glyph.bottom, right: glyph.right });
    }
  }
  lines.sort((a, b) => a.top - b.top);
  const left = root.getBoundingClientRect().left;
  return lines.map((l) => ({ text: l.text.replace(/^ +| +$/g, ""), width: Math.round(l.right - left) }));
}`;

const job = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
const binary = requireChromiumBinary();
const binarySha256 = createHash("sha256").update(fs.readFileSync(binary)).digest("hex");
const browser = await launchChromiumCdp(binary);
const { send, evaluate } = browser;

try {
  const version = await send("Browser.getVersion");
  await send("Emulation.setDeviceMetricsOverride", { width: 800, height: 600, deviceScaleFactor: 1, mobile: false });
  await send("Page.enable");
  await send("DOM.enable");
  await send("Accessibility.enable");
  const frameId = (await send("Page.getFrameTree")).frameTree.frame.id;

  const load = async (body) => {
    await send("Page.setDocumentContent", { frameId, html: PAGE });
    await evaluate(`(() => { document.getElementById("root").innerHTML = ${JSON.stringify(body)}; return true; })()`);
    await evaluate("document.fonts.ready.then(() => true)");
  };

  const fontUsed = async () => {
    await load("<p>A</p>");
    return evaluate(`document.fonts.check('16px "DejaVu Sans"')`);
  };

  // Lines at each width, and whether the text overflowed the box at that width.
  const lines = async (style, widths) => {
    const out = [];
    for (const width of widths) {
      await evaluate(`(() => {
        const root = document.getElementById("root");
        root.setAttribute("style", ${JSON.stringify(style)} + "; width: ${width}px");
        return true;
      })()`);
      const observed = await evaluate(`(() => {
        const root = document.getElementById("root");
        return { lines: (${LINES})(root), overflow: root.scrollWidth > root.clientWidth };
      })()`);
      out.push({ width, ...observed });
    }
    return out;
  };

  // Each observation names what it observed: the HTML it loaded, or the text read back from the
  // page, so the checker can tie it to the stored value.
  const render = async (page) => {
    let input = page.html;
    if (page.kind === "html") {
      await load(page.html);
    } else {
      await load("");
      input = await evaluate(`(() => {
        const root = document.getElementById("root");
        root.textContent = ${JSON.stringify(page.text)};
        return root.textContent;
      })()`);
    }
    return { input, style: page.style, layouts: await lines(page.style, page.widths) };
  };

  const screenshot = async (selector) => {
    const clip = await evaluate(`(() => {
      const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect();
      return { x: r.x, y: r.y, width: r.width, height: r.height, scale: 1 };
    })()`);
    return (await send("Page.captureScreenshot", { format: "png", clip })).data;
  };

  const accessible = async (selector) => {
    const doc = await send("DOM.getDocument", { depth: 0 });
    const { nodeId } = await send("DOM.querySelector", { nodeId: doc.root.nodeId, selector });
    const { nodes } = await send("Accessibility.getPartialAXTree", { nodeId, fetchRelatives: false });
    const node = nodes[0];
    return { role: node.role?.value ?? null, name: node.name?.value ?? null, ignored: Boolean(node.ignored) };
  };

  // A published label: a link in a list of names, as a page of members shows one.
  const label = async (page) => {
    await load(`<ul><li id="slot"><a id="label" href="#member"></a></li></ul>`);
    const input = await evaluate(`(() => {
      const label = document.getElementById("label");
      label.textContent = ${JSON.stringify(page.text)};
      return label.textContent;
    })()`);
    const shown = await evaluate(`(() => (${LINES})(document.getElementById("slot")))()`);
    const ax = await accessible("#label");
    const withText = await screenshot("#slot");
    await evaluate(`(() => { document.getElementById("label").textContent = ""; return true; })()`);
    const without = await screenshot("#slot");
    return { input, lines: shown.map((l) => l.text), ink: withText !== without, accessible_name: ax.name, role: ax.role, ignored: ax.ignored };
  };

  // A required one-line field, with a maxlength when the page gives one: the value is pasted as
  // one insertion, then the Save button is clicked. The page records what was pasted, the
  // field's maxlength, and the submitted form value or the browser's refusal.
  const form = async (page) => {
    const limit = page.maxlength ? ` maxlength="${Number(page.maxlength)}"` : "";
    await load(`<form id="form"><input id="name" name="name" required${limit}><button id="save">Save</button></form>`);
    await evaluate(`(() => {
      const form = document.getElementById("form");
      const input = document.getElementById("name");
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        window.__outcome = { submitted: true, value: new FormData(form).get("name") };
      });
      input.addEventListener("invalid", () => {
        window.__outcome = { submitted: false, value_missing: input.validity.valueMissing, message: input.validationMessage };
      });
      input.focus();
      return true;
    })()`);
    if (page.value !== "") await send("Input.insertText", { text: page.value });
    const box = await evaluate(`(() => {
      const r = document.getElementById("save").getBoundingClientRect();
      return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
    })()`);
    for (const type of ["mousePressed", "mouseReleased"]) {
      await send("Input.dispatchMouseEvent", { type, x: box.x, y: box.y, button: "left", clickCount: 1 });
    }
    const maxLength = await evaluate(`document.getElementById("name").maxLength`);
    const outcome = await evaluate("window.__outcome ?? {}");
    return { input: page.value, maxlength: maxLength >= 0 ? maxLength : null, ...outcome };
  };

  // The ink check must see a letter and must not see an empty slot; otherwise every label
  // observation from this run is unusable.
  const inkCheck = {
    letter: (await label({ text: "X" })).ink,
    empty: (await label({ text: "" })).ink,
  };

  const results = {};
  for (const page of job.pages) {
    if (page.kind === "label") results[page.id] = await label(page);
    else if (page.kind === "form") results[page.id] = await form(page);
    else results[page.id] = await render(page);
  }
  process.stdout.write(JSON.stringify({
    browser: { product: version.product, revision: version.revision, user_agent: version.userAgent },
    binary_sha256: binarySha256,
    dejavu_sans_loaded: await fontUsed(),
    ink_check: inkCheck,
    results,
  }));
} finally {
  await browser.close();
}
