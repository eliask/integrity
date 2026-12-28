/**
 * Embeddable marked-text editor & overlay part (`.itd-part.itd-marked-text`).
 *
 * Keeps a single stable `<textarea>` DOM node across all live evaluations and
 * policy changes so caret, selection, scroll position, Undo history, and IME
 * composition survive uninterrupted. Intercepts `paste` before insertion and
 * supports read-only inline bad-byte badges (`a[FF]b`) for malformed inputs.
 */

import { lineBaseDirection } from "../present.mjs";

/** A character's label with its code point, unless the label, the engine's name, starts with it. */
function namedWithCode(item) {
  return item.label?.startsWith(item.codePointHex) ? item.label : `${item.label} (${item.codePointHex})`;
}

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, val] of Object.entries(props)) {
    if (val === undefined || val === null) continue;
    if (key === "className") {
      node.className = val;
    } else if (key === "textContent") {
      node.textContent = String(val);
    } else if (key === "hidden") {
      node.hidden = Boolean(val);
    } else if (key === "disabled") {
      node.disabled = Boolean(val);
    } else if (key === "onClick" && typeof val === "function") {
      node.addEventListener("click", val);
    } else if (key === "onChange" && typeof val === "function") {
      node.addEventListener("change", val);
    } else if (key.startsWith("aria-") || key.startsWith("data-")) {
      node.setAttribute(key, String(val));
    } else {
      node[key] = val;
    }
  }
  for (const child of children) {
    if (child === null || child === undefined) continue;
    if (typeof child === "string") {
      node.appendChild(document.createTextNode(child));
    } else {
      node.appendChild(child);
    }
  }
  return node;
}

const BIDI_OPENING_CONTROLS = new Set([0x202a, 0x202b, 0x202d, 0x202e, 0x2066, 0x2067, 0x2068]);
const BIDI_BOUNDARY_CONTROLS = new Set([0x202a, 0x202b, 0x202c, 0x202d, 0x202e, 0x2066, 0x2067, 0x2068, 0x2069]);

// How many characters measureMarkerPosition probes, one DOM measurement each, on either side of a
// marker that has no width of its own. Each measurement costs time in proportion to the text, so
// an unbounded walk made the work per input the marker count (at most 64) times the text length
// squared, and a text of 12,000 zero-width spaces never finished.
const MAX_GLYPH_PROBE = 24;

const KIND_PRIORITY = { refuse: 3, repair: 2, structure: 1 };

function groupMeasuredMarkers(measuredItems) {
  const sorted = [...measuredItems].sort(
    (a, b) =>
      a.glyphTop - b.glyphTop ||
      a.rawPinX - b.rawPinX ||
      a.marker.nativeStart - b.marker.nativeStart,
  );
  const grouped = [];
  for (const item of sorted) {
    if (item.spanBox !== null) {
      grouped.push({
        ...item,
        primaryMarker: item.marker,
        markers: [item.marker],
        kind: item.marker.kind,
      });
      continue;
    }
    const match = grouped.find(
      (g) =>
        g.spanBox === null &&
        Math.abs(g.glyphTop - item.glyphTop) <= 10 &&
        Math.abs(g.rawPinX - item.rawPinX) <= 1.5,
    );
    if (match) {
      match.markers.push(item.marker);
      match.markers.sort((a, b) => a.nativeStart - b.nativeStart || a.nativeEnd - b.nativeEnd);
      match.primaryMarker = match.markers[0];
      if ((KIND_PRIORITY[item.marker.kind] ?? 0) > (KIND_PRIORITY[match.kind] ?? 0)) {
        match.kind = item.marker.kind;
      }
    } else {
      grouped.push({
        ...item,
        primaryMarker: item.marker,
        markers: [item.marker],
        kind: item.marker.kind,
      });
    }
  }
  return grouped;
}

export function createMarkedTextView(container, callbacks = {}) {
  const editable = callbacks.editable !== false;
  const showControls = callbacks.showControls !== false;
  const examples = callbacks.examples ?? [];

  let latestVm = null;
  let hoveredMarkerIds = new Set();
  let lastMeasured = [];
  let lastStageRect = null;
  let lastPointerWasTouch = false;
  let lastExternalSourceKey = null;
  let currentTextareaSelection = null;
  let pendingPasteCaret = null;
  let lastSyncedSelectedMarkerId = null;
  let lastSeenSourceKey = null;
  let suppressNextInput = false;
  let suppressNextSelectionSync = false;
  let isComposing = false;
  let disposed = false;

  // DOM nodes (created once; editable <textarea> never recreated)
  let selExample = null;
  let customOpt = null;
  let fileOpt = null;
  let fileInput = null;
  let openFileBtn = null;
  let sourceBadge = null;
  let encodingPicker = null;
  let encodingSelect = null;
  let encodingHint = null;

  const root = el("section", {
    className: "itd-part itd-marked-text",
    "data-part": "marked-text",
    "aria-label": "Inspected text",
  });
  root.addEventListener("keydown", () => {
    lastPointerWasTouch = false;
  });

  if (showControls) {
    selExample = el("select", {
      className: "itd-example-select",
      "data-role": "example-select",
      "aria-label": "Choose an example",
    });
    customOpt = el("option", {
      value: "__custom__",
      textContent: "Your text",
    });
    fileOpt = el("option", {
      value: "__file__",
      disabled: true,
      hidden: true,
      textContent: "File",
    });
    selExample.appendChild(customOpt);
    selExample.appendChild(fileOpt);
    for (const ex of examples) {
      selExample.appendChild(el("option", { value: ex.id, textContent: ex.title }));
    }
    selExample.addEventListener("change", () => {
      if (selExample.value === "__custom__") {
        callbacks.onSelectCustom?.();
      } else if (selExample.value && selExample.value !== "__file__") {
        callbacks.onSelectExample?.(selExample.value);
      }
    });

    fileInput = el("input", {
      type: "file",
      hidden: true,
      "data-role": "file-input",
      "aria-label": "Open file to inspect",
    });
    fileInput.addEventListener("change", () => {
      const f = fileInput.files?.[0];
      if (f) {
        callbacks.onOpenFile?.(f);
      }
      fileInput.value = "";
    });

    openFileBtn = el("button", {
      type: "button",
      className: "itd-btn-secondary itd-open-file-btn",
      "data-role": "open-file",
      textContent: "Open file",
      onClick: () => fileInput.click(),
    });

    sourceBadge = el("span", {
      className: "itd-source-badge",
      "data-role": "source-badge",
      hidden: true,
    });

    // How an opened file's bytes are read; shown only for a file.
    encodingSelect = el("select", {
      className: "itd-example-select",
      "data-role": "file-encoding",
    });
    encodingSelect.addEventListener("change", () => callbacks.onFileEncoding?.(encodingSelect.value));
    encodingPicker = el(
      "label",
      { className: "itd-example-picker", hidden: true },
      el("span", { className: "itd-example-picker-label", textContent: "File encoding" }),
      encodingSelect,
    );
    encodingHint = el("p", { className: "itd-file-encoding-hint", "data-role": "file-encoding-hint", hidden: true });

    const header = el(
      "div",
      { className: "itd-text-card-header" },
      el(
        "label",
        { className: "itd-example-picker" },
        el("span", { className: "itd-example-picker-label", textContent: "Example" }),
        selExample,
      ),
      el(
        "div",
        { className: "itd-input-actions" },
        sourceBadge,
        encodingPicker,
        openFileBtn,
        fileInput,
      ),
    );
    root.appendChild(header);
    root.appendChild(encodingHint);
  }

  const markedList = el("div", {
    className: "itd-marked-list",
    "data-role": "marked-list",
    "aria-label": "Marked characters in text",
  });

  const scopeBar = el("div", {
    className: "itd-scope-bar",
    "data-role": "scope-bar",
    "aria-label": "Inspection scope",
    hidden: true,
  });

  const bandLayer = el("div", { className: "itd-band-layer", "data-role": "band-layer" });
  const textMirror = el("div", { className: "itd-text-mirror", "data-role": "text-mirror" });
  let mirrorTextNode = document.createTextNode("");
  textMirror.appendChild(mirrorTextNode);

  const textBackdrop = el(
    "div",
    { className: "itd-text-backdrop", "aria-hidden": "true" },
    bandLayer,
    textMirror,
  );

  const textInput = editable
    ? el("textarea", {
        className: "itd-text-input",
        "data-role": "text-input",
        spellcheck: false,
        autocomplete: "off",
        autocapitalize: "off",
        rows: 1,
        placeholder: "Paste text to inspect",
        "aria-label": "Text to inspect",
      })
    : null;

  const malformedStage = el("div", {
    className: "itd-bad-text-view",
    "data-role": "malformed-stage",
    hidden: true,
  });

  const viewport = el(
    "div",
    { className: "itd-text-stage-viewport" },
    textBackdrop,
    textInput,
    malformedStage,
  );

  const markerOverlay = el("div", {
    className: "itd-marker-overlay",
    "data-role": "marker-overlay",
    "aria-label": "Marked character pointers",
  });

  const tooltipLayer = el("div", {
    className: "itd-marker-overlay",
    "aria-hidden": "true",
  });

  const textStage = el(
    "div",
    { className: "itd-text-stage", "data-role": "text-stage" },
    viewport,
    markerOverlay,
    tooltipLayer,
  );

  const activeLineReveal = el("div", {
    className: "itd-active-line-reveal",
    "data-role": "active-line-reveal",
    "aria-label": "Active line in logical order",
    hidden: true,
  });

  root.append(markedList, scopeBar, textStage, activeLineReveal);
  container.replaceChildren(root);

  let malformedNodeRanges = [];

  const syncMirrorAndHeight = (displayStr) => {
    const str = String(displayStr ?? "");
    const padded = str.endsWith("\n") || str.length === 0 ? `${str} ` : str;
    if (mirrorTextNode.textContent !== padded) {
      mirrorTextNode.textContent = padded;
    }
    if (textInput && !textInput.hidden) {
      textBackdrop.style.transform = `translate(${-textInput.scrollLeft}px, ${-textInput.scrollTop}px)`;
      const targetH = Math.min(Math.max(44, textMirror.scrollHeight), 360);
      textInput.style.height = `${targetH}px`;
    } else {
      textBackdrop.style.transform = "translate(0px, 0px)";
    }
  };

  const findLineIndexForDisplayPos = (pos) => {
    if (!latestVm?.lines?.length) return -1;
    const clamped = Math.max(0, Math.min(pos, latestVm.sourceText?.length ?? pos));
    const idx = latestVm.lines.findIndex(
      (ln) => clamped >= ln.displayStart && clamped <= ln.displayEnd,
    );
    return idx >= 0 ? idx : latestVm.lines.length - 1;
  };

  const syncCaretAndSelection = (ev) => {
    if (suppressNextSelectionSync || !textInput || textInput.hidden || !latestVm?.lines?.length) {
      return;
    }
    const rawStart = textInput.selectionStart ?? 0;
    const rawEnd = textInput.selectionEnd ?? rawStart;
    const start = Math.min(rawStart, rawEnd);
    const end = Math.max(rawStart, rawEnd);
    const focusPos = textInput.selectionDirection === "backward" ? start : end;
    if (
      (ev?.type === "selectionchange" || ev?.type === "select") &&
      pendingPasteCaret &&
      start === pendingPasteCaret.start &&
      end === pendingPasteCaret.end
    ) {
      currentTextareaSelection = { start, end, focusPos };
      return;
    }
    pendingPasteCaret = null;
    const prevSel = currentTextareaSelection;
    const selChanged =
      !prevSel ||
      prevSel.start !== start ||
      prevSel.end !== end ||
      prevSel.focusPos !== focusPos;
    currentTextareaSelection = { start, end, focusPos };

    const idx = findLineIndexForDisplayPos(focusPos);
    if (idx >= 0 && idx !== latestVm.activeLine?.index) {
      callbacks.onSetActiveLine?.(idx, true);
    } else if (selChanged) {
      renderActiveLineReveal(latestVm);
    }
  };

  const onDocumentSelectionChange = (ev) => {
    if (typeof document !== "undefined" && document.activeElement === textInput) {
      syncCaretAndSelection(ev);
    }
  };
  let onDocumentPaste = null;
  if (typeof document !== "undefined") {
    document.addEventListener("selectionchange", onDocumentSelectionChange);
  }

  if (textInput) {
    textInput.addEventListener("compositionstart", () => {
      isComposing = true;
    });
    textInput.addEventListener("compositionend", () => {
      isComposing = false;
      if (suppressNextInput) return;
      syncMirrorAndHeight(textInput.value);
      callbacks.onInputText?.(textInput.value, { fromComposition: true });
      syncCaretAndSelection();
    });
    textInput.addEventListener("input", () => {
      if (suppressNextInput) return;
      syncMirrorAndHeight(textInput.value);
      callbacks.onInputText?.(textInput.value, { isComposing });
      syncCaretAndSelection();
    });
    const handlePaste = (ev) => {
      if (!ev.clipboardData || typeof ev.clipboardData.getData !== "function") return;
      const rawPasted = ev.clipboardData.getData("text/plain");
      if (typeof rawPasted !== "string") return;
      ev.preventDefault();
      const selStart = textInput.selectionStart ?? textInput.value.length;
      const selEnd = textInput.selectionEnd ?? selStart;
      const displayInserted = rawPasted.replace(/\r\n|\r/g, "\n");
      const expectedValue =
        textInput.value.slice(0, selStart) +
        displayInserted +
        textInput.value.slice(selEnd);

      suppressNextInput = true;
      suppressNextSelectionSync = true;
      let cleanExec = false;
      try {
        if (typeof document.execCommand === "function") {
          const ok = document.execCommand("insertText", false, displayInserted);
          cleanExec = Boolean(ok && textInput.value === expectedValue);
        }
      } catch {
        cleanExec = false;
      }
      if (!cleanExec) {
        textInput.setRangeText(displayInserted, selStart, selEnd, "end");
      }
      suppressNextSelectionSync = false;
      suppressNextInput = false;
      const pStart = textInput.selectionStart ?? 0;
      const pEnd = textInput.selectionEnd ?? pStart;
      pendingPasteCaret = { start: Math.min(pStart, pEnd), end: Math.max(pStart, pEnd) };
      currentTextareaSelection = { start: pendingPasteCaret.start, end: pendingPasteCaret.end, focusPos: pEnd };
      syncMirrorAndHeight(textInput.value);
      callbacks.onInterceptedPaste?.({
        rawPasted,
        displayStart: selStart,
        displayEnd: selEnd,
      });
    };
    textInput.addEventListener("paste", handlePaste);
    // A paste anywhere on the page, such as on a freshly opened page where nothing has focus,
    // goes into the editor, as if the reader had clicked it first. A paste into another field
    // (a limit box, a select) stays there.
    onDocumentPaste = (ev) => {
      const target = ev.target;
      if (ev.defaultPrevented || target === textInput) return;
      if (target instanceof Element && target.closest("input, textarea, select, [contenteditable]")) return;
      textInput.focus({ preventScroll: true });
      handlePaste(ev);
    };
    document.addEventListener("paste", onDocumentPaste);
    textInput.addEventListener("scroll", () => {
      syncMirrorAndHeight(textInput.value);
      renderOverlayAndBands(latestVm);
    });
    for (const evName of ["selectionchange", "keyup", "mouseup", "select", "click", "focus"]) {
      textInput.addEventListener(evName, syncCaretAndSelection);
    }
  }

  // Drag & drop files
  const onDragOver = (ev) => {
    if (ev.dataTransfer?.types?.includes("Files")) {
      ev.preventDefault();
    }
  };
  const onDrop = (ev) => {
    const file = ev.dataTransfer?.files?.[0];
    if (file) {
      ev.preventDefault();
      callbacks.onOpenFile?.(file);
    }
  };
  root.addEventListener("dragover", onDragOver);
  root.addEventListener("drop", onDrop);

  // Escape closes character selection without interfering with typing
  const onRootKeyDown = (ev) => {
    if (ev.key === "Escape") {
      callbacks.onClearSelection?.();
    }
  };
  root.addEventListener("keydown", onRootKeyDown);

  // Keyboard navigation across marked-list chips
  markedList.addEventListener("keydown", (ev) => {
    if (ev.key !== "ArrowLeft" && ev.key !== "ArrowRight") return;
    const btns = Array.from(markedList.querySelectorAll(".itd-marked-item-btn"));
    const cur = btns.indexOf(document.activeElement);
    if (cur < 0) return;
    ev.preventDefault();
    const nextIdx =
      ev.key === "ArrowRight"
        ? (cur + 1) % btns.length
        : (cur - 1 + btns.length) % btns.length;
    btns[nextIdx]?.focus();
  });

  // Resize + font observers scoped strictly to this view
  let resizeObserver = null;
  if (typeof ResizeObserver === "function") {
    resizeObserver = new ResizeObserver(() => {
      if (!disposed && latestVm) {
        syncMirrorAndHeight(textInput && !textInput.hidden ? textInput.value : latestVm.sourceText);
        renderOverlayAndBands(latestVm);
      }
    });
    resizeObserver.observe(textStage);
  }
  const onWindowResize = () => {
    if (!disposed && latestVm) {
      syncMirrorAndHeight(textInput && !textInput.hidden ? textInput.value : latestVm.sourceText);
      renderOverlayAndBands(latestVm);
    }
  };
  if (typeof window !== "undefined") {
    window.addEventListener("resize", onWindowResize);
  }
  if (typeof document !== "undefined" && document.fonts?.ready) {
    document.fonts.ready.then(() => {
      if (!disposed && latestVm) {
        syncMirrorAndHeight(textInput && !textInput.hidden ? textInput.value : latestVm.sourceText);
        renderOverlayAndBands(latestVm);
      }
    });
  }

  function findDomRangeForMarker(marker, vm) {
    if (typeof document.createRange !== "function") return null;

    if (!vm.sourceMap.isTextareaLossless && malformedNodeRanges.length > 0) {
      for (const entry of malformedNodeRanges) {
        if (entry.nativeStart <= marker.nativeStart && entry.nativeEnd >= marker.nativeEnd) {
          const r = document.createRange();
          if (entry.node.nodeType === Node.TEXT_NODE) {
            const localMap = vm.sourceMap;
            const s = Math.max(
              0,
              Math.min(
                localMap.nativeToDisplayOffset(marker.nativeStart) - entry.displayStart,
                entry.node.textContent.length,
              ),
            );
            const e = Math.max(
              s,
              Math.min(
                localMap.nativeToDisplayOffset(marker.nativeEnd) - entry.displayStart,
                entry.node.textContent.length,
              ),
            );
            r.setStart(entry.node, s);
            r.setEnd(entry.node, e);
          } else {
            r.selectNode(entry.node);
          }
          return r;
        }
      }
      return null;
    }

    const activeLen = vm.sourceText.length;
    const s = Math.max(0, Math.min(marker.displayStart, activeLen));
    const e = Math.max(s, Math.min(marker.displayEnd, activeLen));
    const r = document.createRange();
    r.setStart(mirrorTextNode, s);
    r.setEnd(mirrorTextNode, e);
    return r;
  }

  function measureMarkerPosition(marker, stageRect, vm) {
    const useMalformed = !vm.sourceMap.isTextareaLossless;
    const fallbackRect = (useMalformed ? malformedStage : textMirror).getBoundingClientRect();

    if (useMalformed) {
      const r = findDomRangeForMarker(marker, vm);
      if (r) {
        const rect = r.getBoundingClientRect();
        if (rect.height > 0 && rect.width > 0) {
          return {
            marker,
            rawPinX: (rect.left + rect.right) / 2 - stageRect.left,
            displayX: (rect.left + rect.right) / 2 - stageRect.left,
            glyphTop: rect.top,
            glyphBottom: rect.bottom,
            spanBox: {
              left: rect.left - stageRect.left - 1,
              top: rect.top - stageRect.top - 1,
              width: rect.width + 2,
              height: rect.height + 2,
            },
          };
        }
      }
      return {
        marker,
        rawPinX: Math.max(10, fallbackRect.left - stageRect.left),
        displayX: Math.max(10, fallbackRect.left - stageRect.left),
        glyphTop: fallbackRect.top,
        glyphBottom: fallbackRect.bottom,
        spanBox: null,
      };
    }

    const text = vm.sourceText;
    const textLen = text.length;
    const start = Math.max(0, Math.min(marker.displayStart, textLen));
    const end = Math.max(start, Math.min(marker.displayEnd, textLen));

    const range = document.createRange();
    range.setStart(mirrorTextNode, start);
    range.setEnd(mirrorTextNode, end);
    const rect = range.getBoundingClientRect();

    if (rect.height > 0 && rect.width > 1) {
      return {
        marker,
        rawPinX: (rect.left + rect.right) / 2 - stageRect.left,
        displayX: (rect.left + rect.right) / 2 - stageRect.left,
        glyphTop: rect.top,
        glyphBottom: rect.bottom,
        spanBox: {
          left: rect.left - stageRect.left - 1,
          top: rect.top - stageRect.top - 1,
          width: rect.width + 2,
          height: rect.height + 2,
        },
      };
    }

    // Documented BiDi opening-control anchor: visual left edge of the run it opens
    const targetCp = start < textLen ? text.codePointAt(start) : null;
    if (typeof targetCp === "number" && BIDI_OPENING_CONTROLS.has(targetCp)) {
      let runEnd = end;
      while (runEnd < textLen && text[runEnd] !== "\n") {
        const nextCp = text.codePointAt(runEnd);
        if (typeof nextCp === "number" && BIDI_BOUNDARY_CONTROLS.has(nextCp)) break;
        runEnd += nextCp > 0xffff ? 2 : 1;
      }
      if (runEnd > end) {
        const runRange = document.createRange();
        runRange.setStart(mirrorTextNode, end);
        runRange.setEnd(mirrorTextNode, runEnd);
        const runRect = runRange.getBoundingClientRect();
        if (runRect.height > 0 && runRect.width > 0) {
          const pinX = Math.max(0, runRect.left - stageRect.left);
          return {
            marker,
            rawPinX: pinX,
            displayX: pinX,
            glyphTop: runRect.top,
            glyphBottom: runRect.bottom,
            spanBox: null,
          };
        }
      }
    }

    // Walk backward on current line (e.g. collapsed ZWSP or CRLF at line end)
    let k = start;
    while (k > 0 && text[k - 1] !== "\n" && start - k < MAX_GLYPH_PROBE) {
      const r = document.createRange();
      r.setStart(mirrorTextNode, k - 1);
      r.setEnd(mirrorTextNode, k);
      const b = r.getBoundingClientRect();
      if (b.height > 0 && b.width > 0.5) {
        const pinX = Math.max(0, b.right - stageRect.left);
        return {
          marker,
          rawPinX: pinX,
          displayX: pinX,
          glyphTop: b.top,
          glyphBottom: b.bottom,
          spanBox: null,
        };
      }
      k -= 1;
    }

    // Line start / index 0 (e.g. zero-width mark at start of line)
    let f = end;
    while (f < textLen && text[f] !== "\n" && f - end < MAX_GLYPH_PROBE) {
      const r = document.createRange();
      r.setStart(mirrorTextNode, f);
      r.setEnd(mirrorTextNode, f + 1);
      const b = r.getBoundingClientRect();
      if (b.height > 0 && b.width > 0.5) {
        let lineEnd = f + 1;
        while (lineEnd < textLen && text[lineEnd] !== "\n") lineEnd += 1;
        const lr = document.createRange();
        lr.setStart(mirrorTextNode, f);
        lr.setEnd(mirrorTextNode, lineEnd);
        const lb = lr.getBoundingClientRect();
        const pinX = Math.max(0, (lb.width > 0 ? lb.left : b.left) - stageRect.left);
        return {
          marker,
          rawPinX: pinX,
          displayX: pinX,
          glyphTop: b.top,
          glyphBottom: b.bottom,
          spanBox: null,
        };
      }
      f += 1;
    }

    const fallbackX = Math.max(0, fallbackRect.left - stageRect.left);
    return {
      marker,
      rawPinX: fallbackX,
      displayX: fallbackX,
      glyphTop: fallbackRect.top,
      glyphBottom: fallbackRect.bottom,
      spanBox: null,
    };
  }

  function syncPinActiveState() {
    const selectedId = latestVm?.selectedMarker?.id ?? null;
    for (const pin of markerOverlay.querySelectorAll("button.itd-text-marker")) {
      const idsRaw = pin.getAttribute("data-marker-ids") || pin.getAttribute("data-marker-id") || "";
      const ids = idsRaw ? idsRaw.split(",") : [];
      const isActive = ids.some((id) => id === selectedId || hoveredMarkerIds.has(id));
      pin.classList.toggle("is-active", isActive);
    }
    for (const box of bandLayer.querySelectorAll(".itd-span-highlight-box")) {
      const id = box.getAttribute("data-marker-id");
      box.classList.toggle("is-active", Boolean(id && (id === selectedId || hoveredMarkerIds.has(id))));
    }
    for (const tok of activeLineReveal.querySelectorAll(".itd-reveal-token")) {
      const id = tok.getAttribute("data-marker-id");
      tok.classList.toggle("is-hovered", Boolean(id && hoveredMarkerIds.has(id)));
    }
  }

  function renderTooltip() {
    if (!hoveredMarkerIds.size || !lastStageRect || !lastMeasured.length) {
      tooltipLayer.replaceChildren();
      return;
    }
    const hoveredEntry =
      lastMeasured.find((e) => e.markers.some((m) => hoveredMarkerIds.has(m.id))) ?? null;
    if (!hoveredEntry) {
      tooltipLayer.replaceChildren();
      return;
    }
    const markers = hoveredEntry.markers;
    const text =
      markers.length > 1
        ? `${markers.length} marks: ${markers.map((m) => m.token).join(" + ")}`
        : `${markers[0].token} · ${markers[0].label}`;
    const tooltipNode = el(
      "div",
      { className: `itd-marker-tooltip is-${hoveredEntry.kind}` },
      el("span", { textContent: text }),
    );
    tooltipNode.style.left = "0px";
    tooltipNode.style.top = "0px";
    tooltipLayer.replaceChildren(tooltipNode);

    const ttRect = tooltipNode.getBoundingClientRect();
    const topLocal = hoveredEntry.glyphTop - lastStageRect.top;
    const bottomLocal = hoveredEntry.glyphBottom - lastStageRect.top;
    const desiredTop =
      topLocal >= ttRect.height + 6 ? topLocal - ttRect.height - 4 : bottomLocal + 12;
    const desiredLeft = hoveredEntry.rawPinX - ttRect.width / 2;
    const maxLeft = Math.max(8, lastStageRect.width - ttRect.width - 8);
    tooltipNode.style.left = `${Math.round(Math.max(8, Math.min(desiredLeft, maxLeft)))}px`;
    tooltipNode.style.top = `${Math.round(desiredTop)}px`;
  }

  function renderOverlayAndBands(vm) {
    if (!vm) {
      lastMeasured = [];
      lastStageRect = null;
      bandLayer.replaceChildren();
      markerOverlay.replaceChildren();
      tooltipLayer.replaceChildren();
      return;
    }

    const stageRect = textStage.getBoundingClientRect();
    if (stageRect.width <= 0) {
      lastMeasured = [];
      lastStageRect = null;
      bandLayer.replaceChildren();
      markerOverlay.replaceChildren();
      tooltipLayer.replaceChildren();
      return;
    }

    const backdropRect = textBackdrop.getBoundingClientRect();
    const bandNodes = [];

    if (
      vm.sourceMap.isTextareaLossless &&
      vm.activeLine?.totalLines > 1 &&
      typeof document.createRange === "function"
    ) {
      const len = vm.sourceText.length;
      const s = Math.max(0, Math.min(vm.activeLine.utf16Start, len));
      const e = Math.max(s, Math.min(vm.activeLine.utf16End, len));
      const lr = document.createRange();
      lr.setStart(mirrorTextNode, s);
      lr.setEnd(mirrorTextNode, e);
      const lRect = lr.getBoundingClientRect();
      if (lRect.height > 0) {
        const band = el("div", { className: "itd-active-line-band" });
        band.style.top = `${Math.round(lRect.top - backdropRect.top - 2)}px`;
        band.style.height = `${Math.round(lRect.height + 4)}px`;
        bandNodes.push(band);
      }
    }

    if (!vm.markers.length || typeof document.createRange !== "function") {
      lastMeasured = [];
      lastStageRect = null;
      bandLayer.replaceChildren(...bandNodes);
      markerOverlay.replaceChildren();
      tooltipLayer.replaceChildren();
      return;
    }

    const rawMeasured = [];
    for (const marker of vm.markers) {
      if (marker.inDisplayWindow === false) continue;
      const pos = measureMarkerPosition(marker, stageRect, vm);
      if (pos) rawMeasured.push(pos);
    }

    const grouped = groupMeasuredMarkers(rawMeasured);
    lastMeasured = grouped;
    lastStageRect = stageRect;

    const pinNodes = [];

    for (const entry of grouped) {
      const { primaryMarker, markers, kind, rawPinX, glyphTop, glyphBottom, spanBox } = entry;
      const isSelected = markers.some((m) => vm.selectedMarker?.id === m.id);
      const isHovered = markers.some((m) => hoveredMarkerIds.has(m.id));
      const isActive = isSelected || isHovered;
      const hasBox = Boolean(spanBox);

      if (spanBox) {
        const hl = el("span", {
          className: `itd-span-highlight-box is-${kind}${isActive ? " is-active" : ""}`,
          "data-marker-id": primaryMarker.id,
        });
        hl.style.left = `${Math.round(spanBox.left - (backdropRect.left - stageRect.left))}px`;
        hl.style.top = `${Math.round(spanBox.top - (backdropRect.top - stageRect.top))}px`;
        hl.style.width = `${Math.max(4, Math.round(spanBox.width))}px`;
        hl.style.height = `${Math.max(16, Math.round(spanBox.height))}px`;
        bandNodes.push(hl);
      }

      const pinTop = Math.round(Math.max(4, glyphTop - stageRect.top - 2));
      const pinHeight = Math.round(Math.max(22, glyphBottom - glyphTop + 10));
      if (pinTop + pinHeight < 0 || pinTop > stageRect.height + 2) {
        continue;
      }

      const ariaLabel =
        markers.length > 1
          ? `${markers.length} marks at this boundary: ${markers.map(namedWithCode).join(", ")}`
          : namedWithCode(primaryMarker);

      const pipNode =
        markers.length > 1
          ? el("span", {
              className: "itd-text-marker-pip is-count",
              textContent: String(markers.length),
            })
          : el("span", { className: "itd-text-marker-pip" });

      const pin = el(
        "button",
        {
          type: "button",
          className: `itd-text-marker is-${kind}${hasBox ? " is-boxed" : ""}${isActive ? " is-active" : ""}`,
          "aria-label": ariaLabel,
          "aria-expanded": String(isSelected),
          "data-marker-id": primaryMarker.id,
          "data-marker-ids": markers.map((m) => m.id).join(","),
          "data-boundary-count": String(markers.length),
          onClick: () => callbacks.onSelectMarker?.(primaryMarker.id),
        },
        hasBox ? null : el("span", { className: "itd-text-marker-line" }),
        pipNode,
      );
      pin.style.left = `${rawPinX}px`;
      pin.style.top = `${pinTop}px`;
      pin.style.height = `${pinHeight}px`;

      const entryIds = markers.map((m) => m.id);
      const setEntryHovered = (on) => {
        if (on) {
          hoveredMarkerIds = new Set(entryIds);
        } else {
          const next = new Set(hoveredMarkerIds);
          let removed = false;
          for (const id of entryIds) {
            if (next.delete(id)) removed = true;
          }
          if (!removed) return;
          hoveredMarkerIds = next;
        }
        syncPinActiveState();
        renderTooltip();
      };

      pin.addEventListener("pointerenter", (ev) => {
        if (ev.pointerType === "touch") return;
        lastPointerWasTouch = false;
        setEntryHovered(true);
      });
      pin.addEventListener("pointerleave", (ev) => {
        if (ev.pointerType === "touch") return;
        setEntryHovered(false);
      });
      pin.addEventListener("pointerdown", (ev) => {
        lastPointerWasTouch = ev.pointerType === "touch";
        if (lastPointerWasTouch && hoveredMarkerIds.size) {
          hoveredMarkerIds = new Set();
          syncPinActiveState();
          renderTooltip();
        }
      });
      pin.addEventListener("focus", () => {
        if (lastPointerWasTouch) return;
        setEntryHovered(true);
      });
      pin.addEventListener("blur", () => {
        setEntryHovered(false);
      });

      pinNodes.push(pin);
    }

    const focusedId = markerOverlay.contains(document.activeElement)
      ? document.activeElement?.getAttribute?.("data-marker-id")
      : null;

    bandLayer.replaceChildren(...bandNodes);
    markerOverlay.replaceChildren(...pinNodes);
    if (focusedId) {
      const nextPin = markerOverlay.querySelector(
        `button.itd-text-marker[data-marker-id="${CSS.escape(focusedId)}"]`,
      );
      nextPin?.focus?.({ preventScroll: true });
    }
    renderTooltip();
  }

  function renderMarkedList(vm) {
    if (vm.phase === "loading" || vm.phase === "checking") {
      markedList.hidden = false;
      markedList.replaceChildren(
        el("span", { className: "itd-marked-list-label", textContent: "Checking text…" }),
      );
      return;
    }

    if (vm.markedGroups.length === 0) {
      if (vm.emptyMarkedLabel === null) {
        markedList.hidden = true;
        markedList.replaceChildren();
        return;
      }
      markedList.hidden = false;
      markedList.replaceChildren(
        el("span", {
          className: "itd-marked-list-label",
          textContent: vm.emptyMarkedLabel ?? "Inspection did not finish scanning characters",
        }),
      );
      return;
    }

    markedList.hidden = false;

    const items = [
      el("strong", {
        className: "itd-marked-summary-count",
        textContent: vm.markedCountLabel ?? `${vm.totalMarkedCount} marked:`,
      }),
    ];
    for (const group of vm.markedGroups) {
      const activeIdx = vm.selectedMarker
        ? group.markerIds.indexOf(vm.selectedMarker.id)
        : -1;
      const isSelected = activeIdx >= 0;
      const labelText =
        group.count > 1
          ? `${group.label} ×${group.count}${vm.markedListIsCut ? " shown" : ""}`
          : group.label;

      items.push(
        el(
          "button",
          {
            type: "button",
            className: `itd-marked-item-btn is-${group.kind}`,
            "aria-expanded": String(isSelected),
            "data-group-key": group.key,
            onClick: () => {
              if (!isSelected) {
                callbacks.onSelectMarker?.(group.markerIds[0], { forceSelect: true });
              } else if (group.markerIds.length > 1) {
                const nextId = group.markerIds[(activeIdx + 1) % group.markerIds.length];
                callbacks.onSelectMarker?.(nextId, { forceSelect: true });
              } else {
                callbacks.onSelectMarker?.(group.markerIds[0]);
              }
            },
          },
          el("span", { className: `itd-code-chip is-${group.kind}`, textContent: group.token }),
          labelText,
        ),
      );
    }
    markedList.replaceChildren(...items);
  }

  function renderActiveLineReveal(vm) {
    if (vm.phase === "loading" || vm.phase === "checking" || !vm.activeLine) {
      activeLineReveal.replaceChildren();
      activeLineReveal.hidden = true;
      return;
    }

    const segs = vm.activeLine.segments ?? [];
    const hasTokens = segs.some((s) => s.kind === "token");
    if (!hasTokens && vm.activeLine.totalLines <= 1) {
      activeLineReveal.replaceChildren();
      activeLineReveal.hidden = true;
      return;
    }

    const sel =
      vm.sourceMap.isTextareaLossless &&
      currentTextareaSelection &&
      currentTextareaSelection.end > currentTextareaSelection.start &&
      currentTextareaSelection.start >= vm.activeLine.utf16Start &&
      currentTextareaSelection.end <= vm.activeLine.utf16End
        ? currentTextareaSelection
        : null;

    const pieces = [];
    for (const seg of segs) {
      if (seg.kind === "text") {
        if (
          sel &&
          !seg.isTruncated &&
          typeof seg.displayStart === "number" &&
          typeof seg.displayEnd === "number" &&
          seg.displayEnd - seg.displayStart === seg.text.length &&
          seg.displayEnd > sel.start &&
          seg.displayStart < sel.end
        ) {
          const splitA = Math.max(0, sel.start - seg.displayStart);
          const splitB = Math.min(seg.text.length, sel.end - seg.displayStart);
          if (splitA > 0) {
            pieces.push({
              selected: false,
              node: el("span", { className: "itd-reveal-text-run", textContent: seg.text.slice(0, splitA) }),
            });
          }
          if (splitB > splitA) {
            pieces.push({
              selected: true,
              node: el("span", { className: "itd-reveal-text-run", textContent: seg.text.slice(splitA, splitB) }),
            });
          }
          if (splitB < seg.text.length) {
            pieces.push({
              selected: false,
              node: el("span", { className: "itd-reveal-text-run", textContent: seg.text.slice(splitB) }),
            });
          }
        } else {
          pieces.push({
            selected: false,
            node: el("span", { className: "itd-reveal-text-run", textContent: seg.text }),
          });
        }
        continue;
      }

      const isSelected = vm.selectedMarker?.id === seg.markerId;
      const isHovered = Boolean(seg.markerId && hoveredMarkerIds.has(seg.markerId));
      const inSelection = Boolean(
        sel &&
          typeof seg.displayStart === "number" &&
          typeof seg.displayEnd === "number" &&
          (seg.displayEnd > seg.displayStart
            ? seg.displayEnd > sel.start && seg.displayStart < sel.end
            : sel.start < seg.displayStart && seg.displayStart < sel.end),
      );
      pieces.push({
        selected: inSelection,
        node: el("button", {
          type: "button",
          className: `itd-reveal-token is-${seg.markerKind}${isHovered ? " is-hovered" : ""}`,
          textContent: seg.token,
          "data-marker-id": seg.markerId,
          "aria-label": namedWithCode(seg),
          // The strip repeats the text's own markers, which are the keyboard route to each one.
          tabIndex: -1,
          "aria-expanded": String(isSelected),
          onClick: () => callbacks.onSelectMarker?.(seg.markerId),
        }),
      });
    }

    const tokenNodes = [];
    let activeMark = null;
    for (const p of pieces) {
      if (p.selected) {
        if (!activeMark) {
          activeMark = el("mark", {
            className: "itd-reveal-selection",
            "data-role": "reveal-selection",
          });
          tokenNodes.push(activeMark);
        }
        activeMark.appendChild(p.node);
      } else {
        activeMark = null;
        tokenNodes.push(p.node);
      }
    }

    activeLineReveal.hidden = false;
    activeLineReveal.replaceChildren(
      el("span", { className: "itd-active-line-label", textContent: vm.activeLine.label }),
      el(
        "div",
        { className: "itd-active-line-tokens", dir: lineBaseDirection(vm.sourceText.slice(vm.activeLine.utf16Start, vm.activeLine.utf16End)) },
        ...tokenNodes,
      ),
    );
  }

  function renderScopeBar(vm) {
    const sb = vm.scopeBar;
    if (!sb) {
      scopeBar.replaceChildren();
      scopeBar.hidden = true;
      return;
    }
    scopeBar.hidden = false;
    scopeBar.replaceChildren(
      el("span", { className: "itd-scope-sentence", textContent: sb.text }),
    );
  }

  let prevMalformedScrollTop = 0;

  function renderMalformedStage(vm) {
    const nodes = [];
    const nodeRanges = [];
    for (const seg of vm.sourceMap.displaySegments) {
      if (seg.kind === "text") {
        const tn = document.createTextNode(seg.text);
        nodes.push(tn);
        nodeRanges.push({
          node: tn,
          nativeStart: seg.nativeStart,
          nativeEnd: seg.nativeEnd,
          displayStart: seg.displayStart,
        });
      } else if (seg.kind === "folded-cluster") {
        const ovMarker =
          vm.markers.find((m) => m.nativeStart < seg.nativeEnd && m.nativeEnd > seg.nativeStart) ??
          null;
        const isSelected = ovMarker && vm.selectedMarker?.id === ovMarker.id;
        const badge = el("button", {
          type: "button",
          className: `itd-folded-badge${ovMarker ? ` is-${ovMarker.kind}` : ""}`,
          "data-role": "folded-cluster",
          "aria-expanded": ovMarker ? String(Boolean(isSelected)) : undefined,
          textContent: seg.summaryLabel,
          onClick: ovMarker ? () => callbacks.onSelectMarker?.(ovMarker.id, { forceSelect: true }) : undefined,
        });
        nodes.push(badge);
        nodeRanges.push({
          node: badge,
          nativeStart: seg.nativeStart,
          nativeEnd: seg.nativeEnd,
          displayStart: seg.displayStart,
        });
      } else if (seg.kind === "window-tail") {
        const tailSpan = el("span", {
          className: "itd-window-tail",
          "data-role": "window-tail",
          textContent: seg.text,
        });
        nodes.push(tailSpan);
      } else {
        const ovMarker =
          vm.markers.find((m) => m.nativeStart < seg.nativeEnd && m.nativeEnd > seg.nativeStart) ??
          null;
        const badge = el("span", {
          className: "itd-byte-badge",
          "data-role": "byte-badge",
          textContent: `[${seg.token}]`,
          onClick: ovMarker ? () => callbacks.onSelectMarker?.(ovMarker.id, { forceSelect: true }) : undefined,
        });
        nodes.push(badge);
        nodeRanges.push({
          node: badge,
          nativeStart: seg.nativeStart,
          nativeEnd: seg.nativeEnd,
          displayStart: seg.displayStart,
        });
      }
    }
    malformedNodeRanges = nodeRanges;
    prevMalformedScrollTop = 0;

    const runsEl = el(
      "div",
      { className: "itd-bad-text-runs", "data-role": "malformed-text", tabindex: "0" },
      ...nodes,
    );
    runsEl.addEventListener("click", (ev) => {
      if (ev.target?.closest?.('[data-role="byte-badge"], [data-role="folded-cluster"]')) {
        return;
      }
      if (!latestVm?.lines?.length) return;
      let clickedDispPos = null;
      let caretNode = null;
      let caretOffset = 0;
      if (typeof document.caretPositionFromPoint === "function") {
        const pos = document.caretPositionFromPoint(ev.clientX, ev.clientY);
        if (pos) {
          caretNode = pos.offsetNode;
          caretOffset = pos.offset;
        }
      } else if (typeof document.caretRangeFromPoint === "function") {
        const range = document.caretRangeFromPoint(ev.clientX, ev.clientY);
        if (range) {
          caretNode = range.startContainer;
          caretOffset = range.startOffset;
        }
      }
      if (caretNode) {
        const match = nodeRanges.find(
          (nr) => nr.node === caretNode || nr.node.contains?.(caretNode),
        );
        if (match) {
          clickedDispPos = match.displayStart + (caretNode.nodeType === Node.TEXT_NODE ? caretOffset : 0);
        }
      }
      let targetIdx = -1;
      if (typeof clickedDispPos === "number") {
        targetIdx = latestVm.lines.findIndex(
          (ln) => clickedDispPos >= ln.displayStart && clickedDispPos <= ln.displayEnd,
        );
      }
      if (targetIdx < 0) {
        const rect = runsEl.getBoundingClientRect();
        const relY = Math.max(0, ev.clientY - rect.top + runsEl.scrollTop);
        const lh = parseFloat(getComputedStyle(runsEl).lineHeight) || 24;
        targetIdx = Math.max(0, Math.min(Math.floor(relY / lh), latestVm.lines.length - 1));
      }
      if (targetIdx >= 0 && targetIdx !== latestVm.activeLine?.index) {
        callbacks.onSetActiveLine?.(targetIdx, true);
      }
    });
    if (vm.scopeBar?.isWindowed) {
      runsEl.addEventListener("scroll", () => {
        const sb = latestVm?.scopeBar;
        if (!sb?.isWindowed) return;
        const st = runsEl.scrollTop;
        const goingDown = st > prevMalformedScrollTop;
        const goingUp = st < prevMalformedScrollTop;
        prevMalformedScrollTop = st;
        if (goingDown && st + runsEl.clientHeight >= runsEl.scrollHeight - 24 && sb.canNextWindow) {
          callbacks.onWindowChange?.(Math.max(0, sb.nextWindowStart - 512));
        } else if (goingUp && st <= 16 && sb.canPrevWindow) {
          callbacks.onWindowChange?.(sb.prevWindowStart);
        }
      });
    }

    malformedStage.replaceChildren(runsEl);
  }

  return {
    element: root,
    getTextInput: () => textInput,

    update(vm) {
      latestVm = vm;
      if (!vm) return;

      if (vm.sourceKey !== lastSeenSourceKey) {
        lastSeenSourceKey = vm.sourceKey;
        currentTextareaSelection = null;
        lastSyncedSelectedMarkerId = null;
      }

      if (selExample) {
        if (vm.exampleId) {
          fileOpt.hidden = true;
          selExample.value = vm.exampleId;
        } else if (vm.inputSource?.kind === "file") {
          fileOpt.hidden = false;
          fileOpt.textContent = `File: ${vm.inputSource.filename || "uploaded"}`;
          selExample.value = "__file__";
        } else {
          fileOpt.hidden = true;
          selExample.value = "__custom__";
        }
      }

      if (encodingPicker) {
        const fe = vm.fileEncoding;
        encodingPicker.hidden = !fe;
        if (fe) {
          if (encodingSelect.options.length !== fe.options.length) {
            encodingSelect.replaceChildren(...fe.options.map((o) => el("option", { value: o.id, textContent: o.label })));
          }
          encodingSelect.value = fe.value;
        }
        encodingHint.hidden = !fe?.hint;
        encodingHint.textContent = fe?.hint ?? "";
      }

      if (sourceBadge) {
        if (vm.sourceBadge) {
          sourceBadge.hidden = false;
          sourceBadge.textContent = vm.sourceBadge;
        } else {
          sourceBadge.hidden = true;
          sourceBadge.textContent = "";
        }
      }

      const useMalformed = !vm.sourceMap.isTextareaLossless;
      if (useMalformed) {
        if (textInput) {
          textInput.hidden = true;
          textInput.value = "";
          lastExternalSourceKey = null;
        }
        mirrorTextNode.textContent = "";
        textBackdrop.hidden = true;
        malformedStage.hidden = false;
        renderMalformedStage(vm);
      } else {
        malformedStage.hidden = true;
        malformedStage.replaceChildren();
        malformedNodeRanges = [];
        textBackdrop.hidden = false;
        if (textInput) {
          textInput.hidden = false;
          // NEVER overwrite textarea value during active user typing / IME / self-paste
          const isExternal =
            vm.inputSource?.kind === "example" ||
            vm.inputSource?.kind === "case" ||
            vm.inputSource?.kind === "file" ||
            vm.inputSource?.kind === "initial" ||
            vm.inputSource?.kind === "loading";
          if (isExternal && lastExternalSourceKey !== vm.sourceKey && !isComposing) {
            if (textInput.value !== vm.sourceText) {
              textInput.value = vm.sourceText;
            }
            lastExternalSourceKey = vm.sourceKey;
          }
          syncMirrorAndHeight(textInput.value);
        } else {
          syncMirrorAndHeight(vm.sourceText);
        }
      }

      const selId = vm.selectedMarker?.id ?? null;
      if (selId !== lastSyncedSelectedMarkerId) {
        lastSyncedSelectedMarkerId = selId;
        if (
          selId &&
          !useMalformed &&
          textInput &&
          !textInput.hidden &&
          !isComposing &&
          textInput.value === vm.sourceText &&
          document.activeElement !== textInput
        ) {
          const pos = Math.max(
            0,
            Math.min(vm.selectedMarker.displayStart ?? 0, textInput.value.length),
          );
          suppressNextSelectionSync = true;
          try {
            textInput.setSelectionRange(pos, pos);
          } catch {
            // ignore unsupported selection on detached element
          }
          currentTextareaSelection = { start: pos, end: pos, focusPos: pos };
          suppressNextSelectionSync = false;
        }
      }

      renderMarkedList(vm);
      renderScopeBar(vm);
      renderOverlayAndBands(vm);
      renderActiveLineReveal(vm);
    },

    destroy() {
      disposed = true;
      if (resizeObserver) resizeObserver.disconnect();
      if (typeof window !== "undefined") {
        window.removeEventListener("resize", onWindowResize);
      }
      if (typeof document !== "undefined") {
        document.removeEventListener("selectionchange", onDocumentSelectionChange);
        if (onDocumentPaste) document.removeEventListener("paste", onDocumentPaste);
      }
      root.removeEventListener("dragover", onDragOver);
      root.removeEventListener("drop", onDrop);
      root.removeEventListener("keydown", onRootKeyDown);
      root.replaceChildren();
    },
  };
}
