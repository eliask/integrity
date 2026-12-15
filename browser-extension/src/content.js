"use strict";
// Content script, isolated world, every frame, from document_start.
//
// On each trusted copy or cut it snapshots the selection (the selected range of a text field,
// or the page selection) before the page's handlers run, then looks at the event once they
// have run: a cancelled event with its own data means the page supplied the copy; a changed
// selection means the browser copied something else. It never reads the clipboard and never
// writes the text into the page.
//
// The top frame also keeps the latest checked copy for the popup, so nothing is stored
// anywhere else and it is gone when the page goes.
(() => {
  // The longest text sent for checking, in UTF-16 code units. Equal to MAX_UNITS in inspect.mjs.
  const MAX_UNITS = 524288;
  // How recently a copy shortcut or the context menu must have been used to count as the trigger.
  const KEY_TRIGGER_MS = 1000;
  const MENU_TRIGGER_MS = 60000;
  // Stored data types reported when a page supplies a copy without plain text.
  const TYPES_KEPT = 8;

  let gesture = null;
  let pending = null;
  let latest = null;

  addEventListener(
    "keydown",
    (event) => {
      const key = String(event.key).toLowerCase();
      const shortcut = (event.ctrlKey || event.metaKey) && !event.altKey && (key === "c" || key === "x" || key === "insert");
      const shiftDelete = event.shiftKey && key === "delete";
      if (event.isTrusted && (shortcut || shiftDelete)) {
        gesture = { kind: "keyboard", at: performance.now() };
      }
    },
    true,
  );
  addEventListener(
    "contextmenu",
    (event) => {
      if (event.isTrusted) {
        gesture = { kind: "menu", at: performance.now() };
      }
    },
    true,
  );

  function takeTrigger() {
    const last = gesture;
    gesture = null;
    if (!last) {
      return "other";
    }
    const age = performance.now() - last.at;
    return age <= (last.kind === "keyboard" ? KEY_TRIGGER_MS : MENU_TRIGGER_MS) ? last.kind : "other";
  }

  function deepActiveElement() {
    let element = document.activeElement;
    for (;;) {
      const root = element && (element.openOrClosedShadowRoot || element.shadowRoot);
      if (!root || !root.activeElement) {
        return element;
      }
      element = root.activeElement;
    }
  }

  function readSelection() {
    const element = deepActiveElement();
    if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement) {
      if (element.type === "password") {
        return { source: "password", text: null };
      }
      const source = element instanceof HTMLInputElement ? "input" : "textarea";
      const { selectionStart: start, selectionEnd: end } = element;
      return { source, text: start === null || end === null ? null : element.value.slice(start, end) };
    }
    const selection = getSelection();
    return { source: "page", text: selection ? selection.toString() : "" };
  }

  function bounded(text) {
    if (text === null) {
      return { text: null, length: null };
    }
    return { text: text.length > MAX_UNITS ? null : text, length: text.length };
  }

  function onCopyStart(event) {
    if (!event.isTrusted) {
      return; // A copy event a script dispatched itself copies nothing.
    }
    const selected = readSelection();
    if (selected.source === "password") {
      pending = null;
      return;
    }
    const current = { type: event.type, stamp: event.timeStamp, event, selected, trigger: takeTrigger(), end: null };
    pending = current;
    // Move the end listener behind every bubble listener the page added before this copy.
    removeEventListener(event.type, onCopyEnd, false);
    addEventListener(event.type, onCopyEnd, false);
    setTimeout(() => finish(current), 0);
  }

  function onCopyEnd(event) {
    const current = pending;
    if (current && current.end === null && current.type === event.type && current.stamp === event.timeStamp) {
      current.end = observeEnd(event, true);
    }
  }

  function observeEnd(event, inDispatch) {
    if (event.defaultPrevented) {
      if (!inDispatch) {
        return { prevented: true, seen: false };
      }
      const data = event.clipboardData;
      const types = data ? Array.from(data.types).slice(0, TYPES_KEPT) : [];
      const text = types.includes("text/plain") ? data.getData("text/plain") : null;
      return { prevented: true, seen: true, types, text };
    }
    return { prevented: false, seen: inDispatch, selectionNow: readSelection().text };
  }

  function finish(current) {
    if (pending === current) {
      pending = null;
    }
    // If the end listener never ran, a page handler stopped the event on its way.
    const end = current.end ?? observeEnd(current.event, false);
    let supplied = null;
    if (end.prevented && !end.seen) {
      supplied = { how: "replaced-unseen" };
    } else if (end.prevented && end.text !== null) {
      supplied = { how: "replaced", ...bounded(end.text) };
    } else if (end.prevented) {
      supplied = { how: end.types.length > 0 ? "replaced-without-text" : "cancelled", types: end.types };
    } else if (end.selectionNow !== current.selected.text) {
      supplied = { how: "selection-changed", ...bounded(end.selectionNow) };
    }
    browser.runtime
      .sendMessage({
        type: "copy",
        action: current.type,
        trigger: current.trigger,
        source: current.selected.source,
        observed: end.seen ? "end-of-copy" : "after-copy",
        selected: bounded(current.selected.text),
        supplied,
      })
      .catch(() => {});
  }

  addEventListener("copy", onCopyStart, true);
  addEventListener("cut", onCopyStart, true);
  addEventListener("copy", onCopyEnd, false);
  addEventListener("cut", onCopyEnd, false);

  if (window === window.top) {
    browser.runtime.onMessage.addListener((message, sender) => {
      if (sender.id !== browser.runtime.id || !message || typeof message !== "object") {
        return undefined;
      }
      if (message.type === "store") {
        latest = message.view;
        return undefined;
      }
      if (message.type === "latest") {
        return Promise.resolve({ view: latest });
      }
      return undefined;
    });
  }
})();
