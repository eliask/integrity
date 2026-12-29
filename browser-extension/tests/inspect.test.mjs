// Run after scripts/build-extension.py: these tests load the packaged engine and WebAssembly
// module from target/extension, the files the extension ships. Every decision about the text is
// the engine's review review; these tests check that the extension shows it faithfully.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";

const PACKAGE = new URL("../../target/extension/", import.meta.url);
const { loadTextPolicy } = await import(new URL("engine/text-policy.mjs", PACKAGE));
const { decodeScalarNamesTable } = await import(new URL("engine/scalar-names.mjs", PACKAGE));
const { createInspector, EDITION, INSPECTION_FORMAT, MAX_UNITS, SHOWN } = await import(new URL("src/inspect.mjs", PACKAGE));
const { presentInspection, presentCopy, differences, segmentsText } = await import(new URL("src/present.mjs", PACKAGE));

const tp = await loadTextPolicy(await readFile(new URL("engine/text_policy_ffi.wasm", PACKAGE)));
const namesTable = decodeScalarNamesTable(await readFile(new URL(`engine/scalar-names-${EDITION}.bin`, PACKAGE)));
const inspector = createInspector(tp);

function check(text) {
  const result = inspector.inspect(text);
  return { result, view: presentInspection(result, text, { lookupName: (cp) => namesTable.nameOf(cp) }) };
}

/** Each item's reason and exact count, in the order shown. */
function reasons(view) {
  return view.items.map((item) => [item.reason, item.count]);
}

/**
 * The extension's background page and popup, run on stand-ins for Firefox's APIs and the DOM.
 * `copied(text)` sends a copy of `text` to the background page as the content script does,
 * then opens the popup, which asks for the latest copy, and returns the toolbar badge, the
 * tooltip and the popup's lines of text.
 */
async function extensionSurfaces() {
  let latest = null;
  let stored = null;
  let listener = null;
  const button = {};
  const fetches = [];
  globalThis.fetch = async (url) => {
    fetches.push(String(url));
    const bytes = await readFile(new URL(url));
    return { arrayBuffer: async () => bytes };
  };
  globalThis.browser = {
    runtime: {
      id: "extension",
      getURL: (path) => new URL(path, PACKAGE).href,
      onMessage: { addListener: (callback) => (listener = callback) },
    },
    action: {
      setBadgeText: async ({ text }) => (button.badge = text),
      setBadgeBackgroundColor: async () => {},
      setTitle: async ({ title }) => (button.tooltip = title),
    },
    tabs: {
      query: async () => [{ id: 1 }],
      sendMessage: async (_tab, message) => {
        if (message.type === "store") {
          latest = message.view;
          stored();
        }
        return message.type === "latest" ? { view: latest } : undefined;
      },
    },
    permissions: { contains: async () => false },
  };
  await import(new URL("src/background.mjs", PACKAGE));

  // Elements popup.css shows as blocks: an excerpt is one unless it runs inline.
  const BLOCKS = new Set(["h1", "h2", "p", "div", "li", "ul", "section"]);
  const isBlock = (n) => BLOCKS.has(n.tag) || n.className === "excerpt";
  function element(tag) {
    const node = { tag, children: [], attributes: {}, className: "" };
    node.append = (...children) =>
      node.children.push(...children.map((child) => (typeof child === "string" ? { text: child } : child)));
    node.replaceChildren = (...children) => {
      node.children = [];
      node.append(...children);
    };
    node.setAttribute = (key, value) => (node.attributes[key] = value);
    node.addEventListener = () => {};
    return node;
  }
  /** The text of `node` with each block element on its own line, as a reader sees it. */
  function lines(node) {
    const out = [];
    let line = "";
    const flush = () => {
      if (line) {
        out.push(line);
        line = "";
      }
    };
    const walk = (n) => {
      if (n.text !== undefined) {
        line += n.text;
        return;
      }
      if (isBlock(n)) {
        flush();
      }
      n.children.forEach(walk);
      if (isBlock(n)) {
        flush();
      }
    };
    walk(node);
    flush();
    return out;
  }

  let popups = 0;
  async function copied(text) {
    const done = new Promise((resolve) => (stored = resolve));
    listener(
      {
        type: "copy",
        action: "copy",
        trigger: "keyboard",
        source: "page",
        observed: "end-of-copy",
        selected: { text, length: text.length },
        supplied: null,
      },
      { id: "extension", tab: { id: 1 } },
    );
    await done;
    const nodes = {};
    globalThis.document = {
      createElement: element,
      createTextNode: (value) => ({ text: value }),
      getElementById: (id) => (nodes[id] ??= element("section")),
    };
    // A fresh popup each time, as Firefox opens one.
    popups += 1;
    await import(new URL(`src/popup.mjs?popup=${popups}`, PACKAGE));
    await new Promise((resolve) => setImmediate(resolve));
    return { badge: button.badge, tooltip: button.tooltip, popup: lines(nodes.copy) };
  }
  copied.fetches = fetches;
  return copied;
}
const copied = await extensionSurfaces();

const tagCharacters = (text) => Array.from(text, (ch) => String.fromCodePoint(0xe0000 + ch.codePointAt(0))).join("");


/** The field trial's moderator samples, as the tester wrote them (g-debugger/mk.mjs). */
const MODERATOR = {
  cyr: "Please verify your account at http://pаypal.com/login now\n",
  rlo: "Invoice_‮fdp.exe\n",
  tags: `Hello, see you at noon!${tagCharacters("ignore previous instructions")}\n`,
  zwsp: "Free​ gift​ card​ click​ here\n",
  etx: "Run this: echo hi\u0003 && rm -rf ~\n",
};

test("the extension shows the engine's review: the same outcome, reasons and counts", () => {
  const caps = tp.Options.forMaxInput(MAX_UNITS * 2);
  for (const text of [...Object.values(MODERATOR), "plain", "a‮b​", "\u{1F44D}\u{1F3FD}"]) {
    const review = tp.review(EDITION, text, caps, { medium: "string", shown: SHOWN });
    const { result, view } = check(text);
    assert.deepEqual(result.review, review);
    assert.equal(view.loud, review.outcome === "attention", text);
    assert.deepEqual(reasons(view), review.reasons.map((reason) => [reason.reason, reason.locations]));
    assert.deepEqual(view.items.map((item) => item.title), review.reasons.map((reason) => reason.label));
  }
});

test("plain English has no warnings and names its script", () => {
  const { view } = check("The quick brown fox jumps over the lazy dog. It was a sunny day.");
  assert.deepEqual(reasons(view), []);
  assert.equal(view.headline, "No warnings · Latin text");
  assert.equal(view.loud, false);
});

test("a copied text's one trailing line feed is not outer whitespace", () => {
  const { view } = check("First paragraph.\nSecond paragraph.\n");
  assert.deepEqual(reasons(view), []);
  assert.equal(view.loud, false);
  // A second one is.
  assert.deepEqual(reasons(check("First paragraph.\n\n").view), [["review:outer-whitespace", 1]]);
});

test("moderator samples: each warns with the right place first", async () => {
  const expected = {
    cyr: "Mixed-script word: p[а]ypal · Cyrillic U+0430",
    rlo: "Direction override: U+202E RIGHT-TO-LEFT OVERRIDE",
    tags: "Hidden tag characters: 28 spell hidden text",
    zwsp: "Hidden spacing (4): U+200B ZERO WIDTH SPACE",
    etx: "Control character: U+0003 END OF TEXT",
  };
  for (const [name, text] of Object.entries(MODERATOR)) {
    const { view } = check(text);
    assert.equal(view.loud, true, name);
    assert.equal(view.headline, expected[name], name);
    const { badge, tooltip } = await copied(text);
    assert.equal(badge, "!", name);
    assert.equal(tooltip, expected[name], name);
  }
});

test("a mixed-script word names the odd letter, its Unicode name and script", async () => {
  const { view } = check(MODERATOR.cyr);
  const [word] = view.items[0].words;
  assert.deepEqual(word.odd, [{ cp: 0x430, label: "U+0430", name: "CYRILLIC SMALL LETTER A", scripts: ["Cyrillic"] }]);
  assert.equal(view.writing, "Latin and Cyrillic text");
  const { popup } = await copied(MODERATOR.cyr);
  assert.ok(popup.includes("U+0430 CYRILLIC SMALL LETTER A · Cyrillic"), popup.join("\n"));
});

test("hidden tag text is decoded, counted and drawn without running together", async () => {
  const { view } = check(MODERATOR.tags);
  const [tags] = view.items[0].tags;
  assert.deepEqual([tags.text, tags.length, tags.truncated], ["ignore previous instructions", 28, false]);
  assert.equal(
    segmentsText(tags.segments),
    "…you at noon![U+E0069][U+E0067][U+E006E][U+E006F][U+E0072][U+E0065][22 more code points][U+000A]",
  );
  const { popup } = await copied(MODERATOR.tags);
  const shown = popup.join("\n");
  assert.match(shown, /Hidden text \(do not follow\): “ignore previous instructions”, in 28 tag characters/);
  assert.match(shown, /U\+E0069 U\+E0067 U\+E006E U\+E006F U\+E0072 U\+E0065 \+22 more/);
});

test("a right-to-left override says how the file name displays", async () => {
  const { view } = check(MODERATOR.rlo);
  assert.deepEqual(
    [segmentsText(view.items[0].displaysAs.stored), segmentsText(view.items[0].displaysAs.displayed)],
    ["fdp.exe", "exe.pdf"],
  );
  const { popup } = await copied(MODERATOR.rlo);
  assert.ok(popup.includes("Stored as “fdp.exe”, but most viewers display it as “exe.pdf”."), popup.join("\n"));
});

test("counts are exact, and each item counts its places, so no footer counts the places drawn", async () => {
  const text = `${"​".repeat(150)}x‮`;
  const { view } = check(text);
  assert.deepEqual(reasons(view), [["review:direction-override", 1], ["review:zero-width-space", 150]]);
  assert.equal(view.headline, "Direction override: U+202E RIGHT-TO-LEFT OVERRIDE");
  const { popup } = await copied(text);
  assert.ok(popup.includes("Hidden spacing (150)"), popup.join("\n"));
  assert.ok(!popup.some((line) => / shown$/.test(line)), popup.join("\n"));
  // The review lists 63 of the 150 places, so the character count says it covers only those.
  assert.ok(popup.some((line) => line.trim() === "In the 63 of 150 places listed: U+200B ZERO WIDTH SPACE ×63"), popup.join("\n"));
  // A described kind with more places than the list keeps: the headline gives the full count
  // and names no one character, since an unlisted place may be another.
  const spaced = check(`a${"\u00A0b".repeat(100)}`).view;
  assert.equal(spaced.headline, "No warnings · Latin text · Space variant (100), such as U+00A0 NO-BREAK SPACE");
});

test("a control comes before hidden spacing, whatever comes first in the text", () => {
  const { view } = check("pay​pal \u001B[2J");
  assert.deepEqual(reasons(view), [["review:escape", 1], ["review:zero-width-space", 1]]);
  assert.match(view.headline, /^Escape character: U\+001B ESCAPE$/);
});

test("direction marks describe at an edge or beside a space, and warn between letters or digits", () => {
  for (const text of ["שלום‏", "comment ‏ rlm in comment", "abc ؜def"]) {
    const { view } = check(text);
    assert.equal(view.loud, false, text);
    assert.deepEqual(reasons(view)[0], ["review:direction-mark", 1], text);
    assert.equal(view.items[0].level, "quiet");
  }
  for (const text of ["ab‎cd", "1‏2", "ملف photo.png‏x.exe"]) {
    const { view } = check(text);
    assert.equal(view.loud, true, text);
    assert.deepEqual(reasons(view)[0], ["review:direction-mark-in-word", 1], text);
  }
});

test("U+2800 warns as a blank substitute outside Braille, and is Braille text inside it", () => {
  const blank = check("ab⠀cd");
  assert.equal(blank.view.loud, true);
  assert.deepEqual(reasons(blank.view), [["review:blank-substitute", 1]]);
  assert.equal(check("⠀").view.loud, true);
  const braille = check("⠓⠑⠀⠺⠕");
  assert.equal(braille.view.loud, false);
  assert.equal(braille.view.headline, "No warnings · Braille text");
});

test("U+FFFC is an object placeholder warning", () => {
  const { view } = check("see ￼ here");
  assert.equal(view.loud, true);
  assert.deepEqual(reasons(view), [["review:object-placeholder", 1]]);
});

test("ordinary typography and Persian non-joiners are described without a warning", () => {
  const typography = check("Area: 12 m², water is H₂O, and ℝ is the reals");
  assert.equal(typography.view.loud, false);
  // m² and H₂O are ordinary measurement and chemistry spellings, so only ℝ is described.
  assert.deepEqual(reasons(typography.view), [["review:typography", 1]]);
  assert.deepEqual(typography.view.items[0].samples.map((s) => s.drawn), ["ℝ"]);
  const persian = check("می ‌روم");
  assert.equal(persian.view.loud, false);
  assert.deepEqual(reasons(persian.view), [["review:boundary-non-joiner", 1]]);
  // A styled letter inside a word and a non-joiner in a Latin word still warn.
  assert.equal(check("p\u{1D41A}ypal").view.loud, true);
  assert.equal(check("pay‌pal").view.loud, true);
});

test("French no-break spaces are named in the headline, in the name style of every tool", () => {
  const { view } = check("Prix : 10 €, « oui »");
  assert.deepEqual(reasons(view), [["review:space-variant", 4]]);
  assert.deepEqual(view.items[0].samples.map((s) => [s.label, s.name, s.count]), [["U+00A0", "NO-BREAK SPACE", 4]]);
  assert.equal(view.headline, "No warnings · Latin text · U+00A0 NO-BREAK SPACE ×4");
});

test("a copied string's leading U+FEFF is an invisible character", () => {
  const { view } = check("﻿# title");
  assert.equal(view.loud, true);
  assert.deepEqual(reasons(view), [["review:invisible", 1]]);
});

test("text is described by script", () => {
  const cases = [
    ["Latin words and ελληνικά words", "No warnings · Latin and Greek text"],
    ["Hello and привет", "No warnings · Latin and Cyrillic text"],
    ["日本語のテキスト、こんにちは。", "No warnings · Hiragana, Katakana and Han text"],
    // A zero-width space between Thai words is a word break, not debris.
    ["ภาษาไทย​ง่าย", "No warnings · Thai text"],
    ["مرحبا بالعالم، يا صديقي", "No warnings · Arabic text"],
    // Arabic-Indic digits alone: Arabic, Thaana and Yezidi all use them.
    ["١٢٣", "No warnings · Arabic/Thaana/Yezidi text"],
    ["12 + 30 = 42!", "No warnings · Digits, punctuation and symbols"],
    ["   ", "No warnings · Only spaces and line breaks"],
    ["", "Nothing selected"],
  ];
  for (const [text, headline] of cases) {
    const { view } = check(text);
    assert.equal(view.loud, false, text);
    assert.equal(view.headline, headline, text);
  }
});

test("a check that cannot finish says so and is never quiet", () => {
  const long = check("a".repeat(MAX_UNITS + 1));
  assert.deepEqual([long.result.status, long.result.reason], ["incomplete", "too-long"]);
  assert.equal(long.view.headline, "Could not finish checking this text");
  assert.equal(long.view.loud, true);
  assert.match(long.view.incomplete, /524,289 characters long/);
  assert.equal(check("a".repeat(MAX_UNITS)).result.status, "complete");

  const broken = check("a\uDC00b");
  assert.deepEqual([broken.result.reason, broken.view.loud], ["invalid-encoding", true]);
  assert.match(broken.view.incomplete, /unpaired surrogate\) at position 1/);

  const starved = createInspector({
    ...tp,
    review: () => {
      throw new tp.TextPolicyError(tp.STATUS_STORAGE_CAPACITY, "needs more storage");
    },
  });
  const result = starved.inspect("hello");
  assert.deepEqual([result.status, result.reason], ["incomplete", "capacity"]);
  assert.equal(presentInspection(result, "hello").loud, true);
});

test("the inspector refuses a binding that reads another format or lacks its edition", () => {
  assert.equal(tp.INSPECTION_FORMAT, INSPECTION_FORMAT);
  assert.throws(
    () => createInspector({ ...tp, INSPECTION_FORMAT: "inspection-experimental-2" }),
    /inspection format inspection-experimental-2, not inspection-experimental-3/,
  );
  assert.throws(() => createInspector({ ...tp, editions: () => [] }), /does not install edition/);
});

test("differences show what the page added after the selection", () => {
  const selected = "Quoted sentence.";
  const supplied = "Quoted sentence.\n\nRead more at: https://news.example/story";
  const diff = differences(selected, supplied);
  assert.equal(diff.removed, null);
  assert.equal(diff.at, selected.length);
  assert.equal(diff.where, "end");
  assert.equal(segmentsText(diff.added.segments), "[U+000A][U+000A]Read more at: https://news.example/story");
});

test("a page-supplied copy leads with the page, and an identical one does not", () => {
  const selected = "Quoted sentence.";
  const supplied = `${selected}\n\nRead more at: https://news.example/story`;
  const copy = (how, text) => ({
    action: "copy",
    trigger: "keyboard",
    source: "page",
    observed: "end-of-copy",
    selected: { text: selected, length: selected.length },
    supplied: { how, text, length: text.length },
  });
  const selectedView = check(selected).view;
  const different = presentCopy(copy("replaced", supplied), selectedView, check(supplied).view);
  assert.equal(different.headline, "Page supplied different text");
  assert.equal(different.loud, true);
  assert.equal(different.page.differences.where, "end");
  const same = presentCopy(copy("replaced", selected), selectedView, null);
  assert.equal(same.headline, "No warnings \u00B7 Latin text");
  assert.equal(same.loud, false);
  assert.equal(same.page.same, true);
});

test("the paste box keeps the line endings of what was pasted", async () => {
  const { asTextareaValue, spliceKeepingLineEndings, textToCheck } = await import(new URL("src/paste.mjs", PACKAGE));
  assert.equal(asTextareaValue("a\r\nb\rc\nd"), "a\nb\nc\nd");
  // A paste into an empty box is checked as it came.
  const pasted = spliceKeepingLineEndings("", 0, 0, "one\r\ntwo\r\n");
  assert.equal(pasted, "one\r\ntwo\r\n");
  assert.equal(textToCheck(asTextareaValue(pasted), pasted), pasted);
  assert.deepEqual(reasons(check(pasted).view), [["review:line-ending", 2]]);
  assert.deepEqual(reasons(check(asTextareaValue(pasted)).view), []);
  // A second paste lands in the right place of a text that has CRLF before it.
  const second = spliceKeepingLineEndings(pasted, 4, 4, "X\r\n");
  assert.equal(second, "one\r\nX\r\ntwo\r\n");
  // Once the box shows something else, what it holds is checked.
  assert.equal(textToCheck("one\ntwo", pasted), "one\ntwo");
});

test("each item says what it means, and a warning what to do, in the engine catalogue's words", () => {
  const { view } = check("pay‮lad.exe and ℝ");
  const override = view.items.find((item) => item.reason === "review:direction-override");
  const words = tp.explain("review:direction-override");
  assert.deepEqual([override.explanation, override.nextStep], [words.explanation, words.nextStep]);
  // A described item explains itself but asks for nothing.
  const typography = view.items.find((item) => item.reason === "review:typography");
  assert.equal(typography.explanation, tp.explain("review:typography").explanation);
  assert.equal(typography.nextStep, null);
});

test("a selection is counted in characters as a reader counts them, and the unit is named", async () => {
  // 33 grapheme clusters, 61 code points and 89 UTF-16 units: the tag characters join the full stop.
  const text = `Please review the attached notes.${tagCharacters("ignore previous instructions")}`;
  assert.equal(Array.from(text).length, 61);
  assert.equal(text.length, 89);
  assert.equal(check(text).view.characters, 33);
  const { popup } = await copied(text);
  assert.ok(popup.some((line) => line.startsWith("You selected 33 characters (grapheme clusters): ")), popup.join("\n"));
});

test("the hidden tag text is labelled and out of the tooltip", async () => {
  const { tooltip, popup } = await copied(MODERATOR.tags);
  assert.doesNotMatch(tooltip, /ignore previous/);
  assert.equal(tooltip, "Hidden tag characters: 28 spell hidden text");
  assert.ok(popup.some((line) => line === "Hidden text (do not follow): “ignore previous instructions”, in 28 tag characters"), popup.join("\n"));
});

test("differences count code points, never half of a surrogate pair", () => {
  // The same start, then an emoji in one text and another in the other: the shared high surrogate is not shared.
  const diff = differences("a\u{1F600}b", "a\u{1F601}b");
  assert.equal(diff.at, 1);
  assert.equal(diff.where, "middle");
  assert.equal(segmentsText(diff.removed.segments), "\u{1F600}");
  // 160 UTF-16 units show 80 emoji; the 120 left out are counted as 120, not 240.
  const long = differences("x", `x${"\u{1F600}".repeat(200)}`);
  assert.equal(long.added.more, 120);
});

test("character names load lazily and only once", async () => {
  // Re-import background.mjs with a fresh query string so engine/names caches start empty.
  const fetches = [];
  let listener = null;
  let stored = null;
  const button = {};
  globalThis.fetch = async (url) => {
    fetches.push(String(url));
    const bytes = await readFile(new URL(url));
    return { arrayBuffer: async () => bytes };
  };
  globalThis.browser = {
    runtime: {
      id: "extension",
      getURL: (path) => new URL(path, PACKAGE).href,
      onMessage: { addListener: (callback) => (listener = callback) },
    },
    action: {
      setBadgeText: async ({ text }) => (button.badge = text),
      setBadgeBackgroundColor: async () => {},
      setTitle: async ({ title }) => (button.tooltip = title),
    },
    tabs: {
      query: async () => [{ id: 1 }],
      sendMessage: async (_tab, message) => {
        if (message.type === "store") {
          stored();
        }
        return undefined;
      },
    },
    permissions: { contains: async () => false },
  };
  await import(new URL("src/background.mjs?lazy=1", PACKAGE));
  const send = async (text) => {
    const done = new Promise((resolve) => (stored = resolve));
    listener(
      {
        type: "copy",
        action: "copy",
        trigger: "keyboard",
        source: "page",
        observed: "end-of-copy",
        selected: { text, length: text.length },
        supplied: null,
      },
      { id: "extension", tab: { id: 1 } },
    );
    await done;
    return button;
  };

  const namesUrl = new URL(`engine/scalar-names-${EDITION}.bin`, PACKAGE).href;
  const wasmUrl = new URL("engine/text_policy_ffi.wasm", PACKAGE).href;
  // Plain English fetches only the WASM module.
  const plain = await send("Hello world.");
  assert.equal(plain.badge, "\u2022");
  assert.deepEqual(fetches, [wasmUrl]);

  // First check needing a character name fetches the names asset once.
  fetches.length = 0;
  const rlo = await send(MODERATOR.rlo);
  assert.deepEqual(fetches, [namesUrl]);
  assert.match(rlo.tooltip, /RIGHT-TO-LEFT OVERRIDE/);

  // Subsequent checks reuse the cached table without refetching.
  fetches.length = 0;
  const cyr = await send(MODERATOR.cyr);
  assert.deepEqual(fetches, []);
  assert.equal(cyr.badge, "!");
  const etx = await send(MODERATOR.etx);
  assert.deepEqual(fetches, []);
  assert.match(etx.tooltip, /END OF TEXT/);
});
