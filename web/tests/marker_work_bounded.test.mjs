// Non-browser verification of per-layout-pass marker range counting using the real
// createMarkedTextView and the same COUNTERS/assertions that marker_work_bounded_browser.test.mjs
// injects into Chromium.
import test from "node:test";
import assert from "node:assert/strict";
import vm from "node:vm";

import {
  COUNTERS,
  MARKER_CAP,
  PER_PASS_BOUND,
  RESET_COUNTERS,
  TEXTS,
  assertNoGrowthWithText,
  assertPassWorkBounded,
} from "./marker_work.mjs";
import { createMarkedTextView } from "../debugger/parts/marked-text-view.mjs";

const ZERO_WIDTH = new Set([0x200b, 0x202e]);

function installFakeDom() {
  class FakeNode {
    constructor(nodeType, textContent = "") {
      this.nodeType = nodeType;
      this.textContent = textContent;
      this.children = [];
      this.parentNode = null;
    }
    appendChild(child) {
      this.children.push(child);
      child.parentNode = this;
      return child;
    }
    append(...nodes) {
      for (const node of nodes) {
        if (typeof node === "string") {
          this.appendChild(new FakeNode(3, node));
        } else if (node) {
          this.appendChild(node);
        }
      }
    }
    contains(target) {
      if (target === this) return true;
      return this.children.some((child) => child.contains?.(target));
    }
  }

  class FakeElement extends FakeNode {
    constructor(tagName) {
      super(1, "");
      this.tagName = String(tagName).toUpperCase();
      this.attributes = new Map();
      this.style = {};
      this.className = "";
      this.hidden = false;
      this.disabled = false;
      this.value = "";
      this.scrollLeft = 0;
      this.scrollTop = 0;
      this.scrollHeight = 44;
      this.clientHeight = 44;
      this.options = [];
      this.classList = { toggle() {} };
    }
    setAttribute(name, value) {
      this.attributes.set(name, String(value));
    }
    getAttribute(name) {
      return this.attributes.get(name) ?? null;
    }
    addEventListener() {}
    removeEventListener() {}
    replaceChildren(...nodes) {
      this.children = [];
      this.append(...nodes);
    }
    querySelectorAll() {
      return [];
    }
    querySelector() {
      return null;
    }
    getBoundingClientRect() {
      return { left: 0, top: 0, right: 600, bottom: 44, width: 600, height: 44 };
    }
  }

  class FakeRange {
    constructor() {
      this.node = null;
      this.start = 0;
      this.end = 0;
    }
    setStart(node, offset) {
      this.node = node;
      this.start = offset;
    }
    setEnd(node, offset) {
      this.node = node;
      this.end = offset;
    }
    selectNode(node) {
      this.node = node;
      this.start = 0;
      this.end = String(node.textContent ?? "").length;
    }
    getBoundingClientRect() {
      const slice = String(this.node?.textContent ?? "").slice(this.start, this.end);
      let width = 0;
      for (const ch of slice) {
        if (!ZERO_WIDTH.has(ch.codePointAt(0))) width += 8;
      }
      return { left: 0, top: 0, right: width, bottom: 20, width, height: 20 };
    }
  }

  class FakeDocument {
    createElement(tag) {
      return new FakeElement(tag);
    }
    createTextNode(text) {
      return new FakeNode(3, text);
    }
    createRange() {
      return new FakeRange();
    }
    addEventListener() {}
    removeEventListener() {}
    activeElement = null;
  }

  const fakeWindow = {
    addEventListener() {},
    removeEventListener() {},
  };
  const fakeDocument = new FakeDocument();
  const saved = {
    window: globalThis.window,
    document: globalThis.document,
    Document: globalThis.Document,
    Range: globalThis.Range,
    Element: globalThis.Element,
    Node: globalThis.Node,
  };
  globalThis.window = fakeWindow;
  globalThis.document = fakeDocument;
  globalThis.Document = FakeDocument;
  globalThis.Range = FakeRange;
  globalThis.Element = FakeElement;
  globalThis.Node = FakeNode;
  vm.runInThisContext(COUNTERS);

  return {
    container: new FakeElement("div"),
    restore() {
      for (const [key, value] of Object.entries(saved)) {
        if (value === undefined) delete globalThis[key];
        else globalThis[key] = value;
      }
    },
  };
}

function makeViewModel(name, text) {
  const markers = [];
  for (let i = 0; i < text.length && markers.length < MARKER_CAP; i += 1) {
    if (!ZERO_WIDTH.has(text.codePointAt(i))) continue;
    const id = `m-${markers.length}`;
    markers.push({
      id,
      kind: "refuse",
      token: text[i] === "\u200B" ? "ZWSP" : "RLO",
      label: name,
      codePointHex: text[i] === "\u200B" ? "U+200B" : "U+202E",
      nativeStart: i,
      nativeEnd: i + 1,
      displayStart: i,
      displayEnd: i + 1,
      inDisplayWindow: true,
    });
  }
  return {
    phase: "ready",
    sourceKey: `${name}-${text.length}`,
    sourceText: text,
    sourceMap: { isTextareaLossless: true, displaySegments: [] },
    markers,
    markedGroups: [],
    emptyMarkedLabel: null,
    selectedMarker: null,
    activeLine: { index: 0, totalLines: 1, utf16Start: 0, utf16End: text.length, segments: [], label: "" },
    lines: [{ displayStart: 0, displayEnd: text.length }],
    scopeBar: null,
  };
}

test("per-pass range counts stay bounded and ignore extra layout passes", () => {
  const env = installFakeDom();
  const view = createMarkedTextView(env.container, { editable: false, showControls: false });
  try {
    for (const [name, make] of Object.entries(TEXTS)) {
      const perPass = [];
      for (const [n, passes] of [
        [1200, 2],
        [6000, 3],
      ]) {
        vm.runInThisContext(RESET_COUNTERS);
        const text = make(n);
        const model = makeViewModel(name, text);
        for (let p = 0; p < passes; p += 1) {
          view.update(model);
        }
        const ranges = globalThis.window.__ranges;
        assert.equal(ranges.passes.length, passes, `${name}, ${n} characters`);
        // For "one long word", each pass measures 64 markers * 2 = 128, so 2 vs 3 passes gives
        // 256 vs 384 totals — the exact load-dependent ratio that broke the old test.
        if (name === "one long word with hidden characters in it") {
          assert.equal(ranges.measured, passes * 128);
        }
        perPass.push(assertPassWorkBounded(name, n, ranges));
      }
      assertNoGrowthWithText(name, perPass[0], perPass[1]);
    }
  } finally {
    view.destroy();
    env.restore();
  }
});

test("per-pass assertions catch growth with text and unattributed range work", () => {
  assert.throws(
    () =>
      assertNoGrowthWithText(
        "regression",
        { measured: 1200, created: 1200 },
        { measured: 6000, created: 6000 },
      ),
    /1200 measurements per pass for 1,200 characters, 6000 for 6,000/,
  );
  assert.throws(
    () =>
      assertPassWorkBounded("overflow", 6000, {
        created: PER_PASS_BOUND + 1,
        measured: PER_PASS_BOUND + 1,
        passCreated: 0,
        passMeasured: 0,
        passes: [{ created: PER_PASS_BOUND + 1, measured: PER_PASS_BOUND + 1 }],
      }),
    /over/,
  );
  assert.throws(
    () =>
      assertPassWorkBounded("unattributed", 1200, {
        created: 129,
        measured: 129,
        passCreated: 1,
        passMeasured: 1,
        passes: [{ created: 128, measured: 128 }],
      }),
    /outside a marker layout pass/,
  );
});
