// Background event page: checks copies reported by the content script and text pasted into
// the popup, sets the toolbar badge, and hands the latest view to the tab's top frame.
// Text is held only while it is checked; nothing is logged or written to storage.
import { decodeScalarNamesTable } from "../engine/scalar-names.mjs";
import { loadTextPolicy } from "../engine/text-policy.mjs";
import { createInspector, EDITION, MAX_UNITS, tooLongResult } from "./inspect.mjs";
import { needsScalarNames, presentCopy, presentInspection } from "./present.mjs";

const ACTIONS = new Set(["copy", "cut"]);
const TRIGGERS = new Set(["keyboard", "menu", "other"]);
const SOURCES = new Set(["page", "input", "textarea"]);
const OBSERVED = new Set(["end-of-copy", "after-copy"]);
const SUPPLIED = new Set(["replaced", "selection-changed", "replaced-without-text", "replaced-unseen", "cancelled"]);
const BADGE = {
  loud: { text: "!", color: "#c50042" },
  quiet: { text: "•", color: "#5b5b66" },
};

let engine = null;
let namesTable = null;

function loadEngine() {
  engine ??= (async () => {
    const wasm = await fetch(browser.runtime.getURL("engine/text_policy_ffi.wasm")).then((response) => response.arrayBuffer());
    return createInspector(await loadTextPolicy(wasm));
  })();
  return engine;
}

function loadNames() {
  namesTable ??= (async () => {
    const buf = await fetch(browser.runtime.getURL(`engine/scalar-names-${EDITION}.bin`)).then((response) =>
      response.arrayBuffer(),
    );
    return decodeScalarNamesTable(new Uint8Array(buf));
  })();
  return namesTable;
}

/** A {text, length} pair from the content script: text is null when unreadable or over the cap. */
function validText(value) {
  if (!value || typeof value !== "object") {
    return false;
  }
  const { text, length } = value;
  if (text === null) {
    return length === null || (Number.isSafeInteger(length) && length > MAX_UNITS);
  }
  return typeof text === "string" && text.length <= MAX_UNITS && length === text.length;
}

function validCopy(message) {
  if (
    !ACTIONS.has(message.action) ||
    !TRIGGERS.has(message.trigger) ||
    !SOURCES.has(message.source) ||
    !OBSERVED.has(message.observed) ||
    !validText(message.selected)
  ) {
    return false;
  }
  const supplied = message.supplied;
  if (supplied === null) {
    return true;
  }
  if (!supplied || typeof supplied !== "object" || !SUPPLIED.has(supplied.how)) {
    return false;
  }
  if (supplied.how === "replaced" || supplied.how === "selection-changed") {
    return validText(supplied);
  }
  if (supplied.how === "replaced-without-text") {
    return Array.isArray(supplied.types) && supplied.types.length <= 8 && supplied.types.every((t) => typeof t === "string" && t.length <= 100);
  }
  return true;
}

async function inspectText({ text, length }) {
  const inspector = await loadEngine();
  if (text === null && length === null) {
    return null;
  }
  const result = text === null ? tooLongResult(length) : inspector.inspect(text);
  const lookupName = needsScalarNames(result) ? ((table) => (cp) => table.nameOf(cp))(await loadNames()) : undefined;
  return presentInspection(result, text ?? "", { lookupName });
}

async function handleCopy(message, sender) {
  const selectedView = await inspectText(message.selected);
  const supplied = message.supplied;
  let suppliedView = null;
  if (supplied && (supplied.how === "replaced" || supplied.how === "selection-changed") && supplied.text !== message.selected.text) {
    suppliedView = await inspectText(supplied);
  }
  const view = presentCopy(message, selectedView, suppliedView);
  const tabId = sender.tab.id;
  const badge = view.loud ? BADGE.loud : BADGE.quiet;
  await Promise.all([
    browser.action.setBadgeText({ tabId, text: badge.text }),
    browser.action.setBadgeBackgroundColor({ tabId, color: badge.color }),
    browser.action.setTitle({ tabId, title: view.headline }),
    browser.tabs.sendMessage(tabId, { type: "store", view }, { frameId: 0 }).catch(() => {}),
  ]);
  if (view.loud && (await browser.permissions.contains({ permissions: ["notifications"] }))) {
    await browser.notifications.create(`copy-${tabId}`, {
      type: "basic",
      title: "Copied text check",
      message: view.headline,
    });
  }
}

browser.runtime.onMessage.addListener((message, sender) => {
  if (sender.id !== browser.runtime.id || !message || typeof message !== "object") {
    return undefined;
  }
  if (message.type === "copy" && sender.tab && validCopy(message)) {
    handleCopy(message, sender).catch(() => {});
    return undefined;
  }
  // The popup's paste box. Only the extension's own pages have an extension URL.
  if (message.type === "check" && sender.url?.startsWith(browser.runtime.getURL("")) && typeof message.text === "string") {
    const text = message.text;
    return inspectText(text.length > MAX_UNITS ? { text: null, length: text.length } : { text, length: text.length });
  }
  return undefined;
});
