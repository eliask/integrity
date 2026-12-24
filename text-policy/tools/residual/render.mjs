// Renders text pairs in headless Chromium with the pinned fonts and grades each pair with
// inkshift.mjs: identical, shifted or visible.
//
// Usage: node render.mjs SPEC_JSON OUT_JSON
// SPEC: {"size": px, "coverage": bool, "pairs": [{"id", "a", "b", "stacks": {"NAME": [fontId, ...]},
//        "wrap": [em, ...]?, "white_space": "normal" | "pre"?, "coverage": bool?}]}
//
// Without "wrap", each text is drawn on one line of a canvas, as the context sweep drew it: a
// white canvas as wide as the wider text plus 32 px (at least 72 px), 2.2 times the size tall,
// black text from x = 16 px on an alphabetic baseline at 68% of the height. With "wrap", each
// text is laid out in a <div> of each given width in em, in normal flow or with white-space: pre,
// and the screenshot of the <div> is graded, so a different line break shows. A stack lists the
// pinned font IDs to request in order; Chromium falls back to system fonts after them. With
// "coverage", for every pair or for the pairs that ask, the fonts that drew each text are
// recorded, as Chromium reports them for the same text in a <span> with the same stack, so a
// result names the fonts actually used rather than the ones requested.
//
// Fonts come from target/residual/fonts/, laid out by prepare.py. Run from the repository root
// at low priority, one run at a time: nice -n 19 node text-policy/tools/residual/render.mjs ...
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { launchChromiumCdp, requireChromiumBinary, startStaticServer } from "../../../web/tests/chromium.mjs";
import { decodePng } from "./png.mjs";
import { grade } from "./inkshift.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../../..");
const fontDir = path.join(root, "target/residual/fonts");
const [, , specPath, outPath] = process.argv;
const spec = JSON.parse(fs.readFileSync(specPath, "utf8"));
const fontIndex = JSON.parse(fs.readFileSync(path.join(fontDir, "fonts.json"), "utf8")).fonts;

// Serve the fonts and the grading module from one temporary directory of links.
const site = fs.mkdtempSync(path.join(os.tmpdir(), "residual-render-"));
for (const [id, f] of Object.entries(fontIndex)) fs.symlinkSync(path.join(fontDir, f.file), path.join(site, f.file));
fs.symlinkSync(path.join(here, "inkshift.mjs"), path.join(site, "inkshift.js"));
fs.writeFileSync(path.join(site, "index.html"), "<!doctype html><meta charset=utf-8><title>render</title><body style='margin:0;background:#fff'></body>");

const binary = requireChromiumBinary();
const { server, port } = await startStaticServer(site);
const cdp = await launchChromiumCdp(binary);
const results = [];
try {
  const version = await cdp.send("Browser.getVersion");
  await cdp.send("Page.enable");
  await cdp.send("DOM.enable");
  await cdp.send("CSS.enable");
  await cdp.send("Page.navigate", { url: `http://127.0.0.1:${port}/index.html` });
  await cdp.waitFor("() => document.readyState === 'complete' && location.port !== ''", "page load");
  const used = new Set(spec.pairs.flatMap((p) => Object.values(p.stacks).flat()));
  for (const id of used) {
    if (!fontIndex[id]) throw new Error(`no pinned font ${id}`);
    await cdp.evaluate(`(async () => { const f = new FontFace(${JSON.stringify("pin-" + id)}, "url(/${fontIndex[id].file})"); await f.load(); document.fonts.add(f); return true; })()`);
  }
  await cdp.evaluate(`(async () => { window.inkshift = await import("/inkshift.js"); return true; })()`);
  const family = (stack) => stack.map((id) => `"pin-${id}"`).join(", ");

  const coverageCache = new Map();
  async function coverage(text, stack) {
    const key = JSON.stringify([text, stack]);
    if (coverageCache.has(key)) return coverageCache.get(key);
    await cdp.evaluate(`(async () => { document.body.innerHTML = ""; const s = document.createElement("span"); s.id = "cov"; s.style.fontFamily = ${JSON.stringify(family(stack))}; s.style.fontSize = "${spec.size}px"; s.style.whiteSpace = "pre"; s.textContent = ${JSON.stringify(text)}; document.body.appendChild(s); s.getBoundingClientRect(); await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); return true; })()`);
    const doc = await cdp.send("DOM.getDocument", { depth: -1 });
    const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: doc.root.nodeId, selector: "#cov" });
    const { fonts } = await cdp.send("CSS.getPlatformFontsForNode", { nodeId });
    const out = fonts
      .map((f) => ({ family: f.familyName, custom: f.isCustomFont, glyphs: f.glyphCount }))
      .sort((x, y) => y.glyphs - x.glyphs);
    coverageCache.set(key, out);
    return out;
  }

  async function canvasPair(p, stack) {
    return cdp.evaluate(`(() => {
      const a = ${JSON.stringify(p.a)}, b = ${JSON.stringify(p.b)}, size = ${spec.size};
      const font = size + "px " + ${JSON.stringify(family(stack))};
      const c = document.createElement("canvas");
      const ctx = c.getContext("2d", { willReadFrequently: true });
      ctx.font = font;
      const w = Math.ceil(Math.max(ctx.measureText(a).width, ctx.measureText(b).width, 40)) + 32;
      const h = Math.ceil(size * 2.2);
      const draw = (t) => {
        c.width = w; c.height = h;
        ctx.fillStyle = "#fff"; ctx.fillRect(0, 0, w, h);
        ctx.fillStyle = "#000"; ctx.font = font; ctx.textBaseline = "alphabetic";
        ctx.fillText(t, 16, Math.round(h * 0.68));
        return ctx.getImageData(0, 0, w, h).data;
      };
      const da = draw(a), db = draw(b);
      return window.inkshift.grade(da, db, w, h, size);
    })()`);
  }

  async function shot(text, stack, em, whiteSpace) {
    await cdp.evaluate(`(() => { document.body.innerHTML = ""; const d = document.createElement("div"); d.id = "wrap"; Object.assign(d.style, { fontFamily: ${JSON.stringify(family(stack))}, fontSize: "${spec.size}px", width: "${em}em", padding: "8px", lineHeight: "1.5", color: "#000", background: "#fff", overflowWrap: "normal", whiteSpace: ${JSON.stringify(whiteSpace)} }); d.textContent = ${JSON.stringify(text)}; document.body.appendChild(d); return true; })()`);
    const r = await cdp.evaluate(`(() => { const b = document.getElementById("wrap").getBoundingClientRect(); return [b.x, b.y, b.width, b.height]; })()`);
    return r;
  }

  async function wrapPair(p, stack, em) {
    const ws = p.white_space ?? "normal";
    const ra = await shot(p.a, stack, em, ws);
    const rb = await shot(p.b, stack, em, ws);
    const clip = { x: 0, y: 0, width: Math.ceil(Math.max(ra[2], rb[2])) + 16, height: Math.ceil(Math.max(ra[3], rb[3])) + 16, scale: 1 };
    const pics = [];
    for (const t of [p.a, p.b]) {
      await shot(t, stack, em, ws);
      const { data } = await cdp.send("Page.captureScreenshot", { format: "png", clip, captureBeyondViewport: true });
      pics.push(decodePng(Buffer.from(data, "base64")));
    }
    return grade(pics[0].data, pics[1].data, pics[0].width, pics[0].height, spec.size);
  }

  for (const p of spec.pairs) {
    for (const [name, stack] of Object.entries(p.stacks)) {
      const row = { id: p.id, config: name };
      if (p.wrap) {
        row.wrap = {};
        for (const em of p.wrap) row.wrap[em] = await wrapPair(p, stack, em);
      } else {
        Object.assign(row, await canvasPair(p, stack));
      }
      if (spec.coverage || p.coverage) {
        row.fonts_a = await coverage(p.a, stack);
        row.fonts_b = await coverage(p.b, stack);
      }
      results.push(row);
    }
  }
  fs.writeFileSync(outPath, JSON.stringify({ browser: version.product, user_agent: version.userAgent, size: spec.size, results }));
  console.log(`${results.length} renderings graded with ${version.product}`);
} finally {
  await cdp.close();
  server.close();
  fs.rmSync(site, { recursive: true, force: true });
}
