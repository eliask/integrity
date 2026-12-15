/**
 * Embeddable marked-text editor & overlay part (`.itd-part.itd-marked-text`).
 *
 * Keeps a single stable `<textarea>` DOM node across all live evaluations and
 * policy changes so caret, selection, scroll position, Undo history, and IME
 * composition survive uninterrupted. Intercepts `paste` before insertion and
 * supports read-only inline bad-byte badges (`a[FF]b`) for malformed inputs.
 */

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

function layoutNonOverlappingPins(measuredItems, stageWidth) {
  const MIN_PIN_GAP = 18;
  const EDGE_PAD = 10;
  const maxX = Math.max(EDGE_PAD, stageWidth - EDGE_PAD);

  const sorted = [...measuredItems].sort(
    (a, b) =>
      a.glyphTop - b.glyphTop ||
      a.rawPinX - b.rawPinX ||
      a.marker.displayStart - b.marker.displayStart,
  );
  const lines = [];
  for (const item of sorted) {
    const curLine = lines[lines.length - 1];
    if (!curLine || Math.abs(item.glyphTop - curLine[0].glyphTop) > 14) {
      lines.push([item]);
    } else {
      curLine.push(item);
    }
  }

  for (const lineItems of lines) {
    lineItems.sort(
      (a, b) => a.rawPinX - b.rawPinX || a.marker.displayStart - b.marker.displayStart,
    );
    const clusters = [];
    for (const item of lineItems) {
      const prevCluster = clusters[clusters.length - 1];
      if (!prevCluster) {
        clusters.push([item]);
        continue;
      }
      const prevLast = prevCluster[prevCluster.length - 1];
      const expectedSpan = prevCluster.length * MIN_PIN_GAP;
      if (
        item.rawPinX - prevLast.rawPinX < MIN_PIN_GAP ||
        item.rawPinX - prevCluster[0].rawPinX < expectedSpan
      ) {
        prevCluster.push(item);
      } else {
        clusters.push([item]);
      }
    }

    for (const cluster of clusters) {
      const mean = cluster.reduce((sum, it) => sum + it.rawPinX, 0) / cluster.length;
      const halfSpan = ((cluster.length - 1) * MIN_PIN_GAP) / 2;
      const startX = Math.max(
        EDGE_PAD,
        Math.min(mean - halfSpan, maxX - (cluster.length - 1) * MIN_PIN_GAP),
      );
      for (let i = 0; i < cluster.length; i += 1) {
        cluster[i].displayX = Math.max(EDGE_PAD, Math.min(startX + i * MIN_PIN_GAP, maxX));
      }
    }

    for (let i = 1; i < lineItems.length; i += 1) {
      if (lineItems[i].displayX - lineItems[i - 1].displayX < MIN_PIN_GAP) {
        lineItems[i].displayX = Math.min(maxX, lineItems[i - 1].displayX + MIN_PIN_GAP);
      }
    }
    for (let i = lineItems.length - 2; i >= 0; i -= 1) {
      if (lineItems[i + 1].displayX - lineItems[i].displayX < MIN_PIN_GAP) {
        lineItems[i].displayX = Math.max(EDGE_PAD, lineItems[i + 1].displayX - MIN_PIN_GAP);
      }
    }
  }

  return measuredItems;
}

export function createMarkedTextView(container, callbacks = {}) {
  const editable = callbacks.editable !== false;
  const showControls = callbacks.showControls !== false;
  const examples = callbacks.examples ?? [];

  let latestVm = null;
  let hoveredMarkerId = null;
  let lastMeasured = [];
  let lastStageRect = null;
  let lastPointerWasTouch = false;
  let lastExternalSourceKey = null;
  let suppressNextInput = false;
  let isComposing = false;
  let disposed = false;

  // DOM nodes (created once; editable <textarea> never recreated)
  let selExample = null;
  let customOpt = null;
  let fileInput = null;
  let openFileBtn = null;
  let sourceBadge = null;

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
      disabled: true,
      hidden: true,
      textContent: "Custom text",
    });
    selExample.appendChild(customOpt);
    for (const ex of examples) {
      selExample.appendChild(el("option", { value: ex.id, textContent: ex.title }));
    }
    selExample.addEventListener("change", () => {
      if (selExample.value && selExample.value !== "__custom__") {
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
        openFileBtn,
        fileInput,
      ),
    );
    root.appendChild(header);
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
        placeholder: "Type, paste, or open a file to inspect…",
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

  const detectCaretLineIndex = () => {
    if (!textInput || !latestVm?.lines || latestVm.lines.length <= 1) return;
    const pos = textInput.selectionStart ?? 0;
    const idx = latestVm.lines.findIndex(
      (ln) => pos >= ln.displayStart && pos <= ln.displayEnd,
    );
    if (idx >= 0 && idx !== latestVm.activeLine?.index) {
      callbacks.onSetActiveLine?.(idx, true);
    }
  };

  if (textInput) {
    textInput.addEventListener("compositionstart", () => {
      isComposing = true;
    });
    textInput.addEventListener("compositionend", () => {
      isComposing = false;
      if (suppressNextInput) return;
      syncMirrorAndHeight(textInput.value);
      callbacks.onInputText?.(textInput.value, { fromComposition: true });
    });
    textInput.addEventListener("input", () => {
      if (suppressNextInput) return;
      syncMirrorAndHeight(textInput.value);
      callbacks.onInputText?.(textInput.value, { isComposing });
    });
    textInput.addEventListener("paste", (ev) => {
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
      suppressNextInput = false;
      syncMirrorAndHeight(textInput.value);
      callbacks.onInterceptedPaste?.({
        rawPasted,
        displayStart: selStart,
        displayEnd: selEnd,
      });
    });
    textInput.addEventListener("scroll", () => {
      syncMirrorAndHeight(textInput.value);
      renderOverlayAndBands(latestVm);
    });
    textInput.addEventListener("keyup", detectCaretLineIndex);
    textInput.addEventListener("mouseup", detectCaretLineIndex);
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

    // Walk backward on current line (e.g. collapsed ZWSP or CRLF at line end)
    let k = start;
    while (k > 0 && text[k - 1] !== "\n") {
      const r = document.createRange();
      r.setStart(mirrorTextNode, k - 1);
      r.setEnd(mirrorTextNode, k);
      const b = r.getBoundingClientRect();
      if (b.height > 0 && b.width > 0.5) {
        const pinX = b.right - stageRect.left;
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

    // Line start / index 0 (e.g. U+202E at start of line)
    let f = end;
    while (f < textLen && text[f] !== "\n") {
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
        const pinX = (lb.width > 0 ? lb.left : b.left) - stageRect.left;
        return {
          marker,
          rawPinX: Math.max(10, pinX),
          displayX: Math.max(10, pinX),
          glyphTop: b.top,
          glyphBottom: b.bottom,
          spanBox: null,
        };
      }
      f += 1;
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

  function syncPinActiveState() {
    const pins = markerOverlay.querySelectorAll("button.itd-text-marker");
    for (const pin of pins) {
      const markerId = pin.getAttribute("data-marker-id");
      const isActive =
        markerId === latestVm?.selectedMarker?.id || markerId === hoveredMarkerId;
      pin.classList.toggle("is-active", isActive);
    }
  }

  function renderTooltip() {
    if (!hoveredMarkerId || !lastStageRect || !lastMeasured.length) {
      tooltipLayer.replaceChildren();
      return;
    }
    const hoveredEntry = lastMeasured.find((e) => e.marker.id === hoveredMarkerId) ?? null;
    if (!hoveredEntry) {
      tooltipLayer.replaceChildren();
      return;
    }
    const m = hoveredEntry.marker;
    const tooltipNode = el(
      "div",
      { className: `itd-marker-tooltip is-${m.kind}` },
      el("span", { textContent: `${m.token} · ${m.label}` }),
    );
    tooltipNode.style.left = "0px";
    tooltipNode.style.top = "0px";
    tooltipLayer.replaceChildren(tooltipNode);

    const ttRect = tooltipNode.getBoundingClientRect();
    const topLocal = hoveredEntry.glyphTop - lastStageRect.top;
    const bottomLocal = hoveredEntry.glyphBottom - lastStageRect.top;
    const desiredTop =
      topLocal >= ttRect.height + 6 ? topLocal - ttRect.height - 4 : bottomLocal + 12;
    const desiredLeft = hoveredEntry.displayX - ttRect.width / 2;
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

    const measured = [];
    for (const marker of vm.markers) {
      if (marker.inDisplayWindow === false) continue;
      const pos = measureMarkerPosition(marker, stageRect, vm);
      if (pos) measured.push(pos);
    }

    layoutNonOverlappingPins(measured, stageRect.width);
    lastMeasured = measured;
    lastStageRect = stageRect;

    const pinNodes = [];

    for (const entry of measured) {
      const { marker, displayX, glyphTop, glyphBottom, spanBox } = entry;
      const isSelected = vm.selectedMarker?.id === marker.id;
      const isHovered = hoveredMarkerId === marker.id;
      const isActive = isSelected || isHovered;

      if (spanBox) {
        const hl = el("span", { className: `itd-span-highlight-box is-${marker.kind}` });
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

      const pin = el(
        "button",
        {
          type: "button",
          className: `itd-text-marker is-${marker.kind}${isActive ? " is-active" : ""}`,
          "aria-label": `${marker.label} (${marker.codePointHex})`,
          "aria-expanded": String(isSelected),
          "data-marker-id": marker.id,
          onClick: () => callbacks.onSelectMarker?.(marker.id),
        },
        el("span", { className: "itd-text-marker-line" }),
        el("span", { className: "itd-text-marker-pip" }),
      );
      pin.style.left = `${Math.round(displayX - 8)}px`;
      pin.style.top = `${pinTop}px`;
      pin.style.height = `${pinHeight}px`;

      pin.addEventListener("pointerenter", (ev) => {
        if (ev.pointerType === "touch") return;
        lastPointerWasTouch = false;
        if (hoveredMarkerId !== marker.id) {
          hoveredMarkerId = marker.id;
          syncPinActiveState();
          renderTooltip();
        }
      });
      pin.addEventListener("pointerleave", (ev) => {
        if (ev.pointerType === "touch") return;
        if (hoveredMarkerId === marker.id) {
          hoveredMarkerId = null;
          syncPinActiveState();
          renderTooltip();
        }
      });
      pin.addEventListener("pointerdown", (ev) => {
        lastPointerWasTouch = ev.pointerType === "touch";
        if (lastPointerWasTouch) {
          hoveredMarkerId = null;
          syncPinActiveState();
          renderTooltip();
        }
      });
      pin.addEventListener("focus", () => {
        if (lastPointerWasTouch) return;
        if (hoveredMarkerId !== marker.id) {
          hoveredMarkerId = marker.id;
          syncPinActiveState();
          renderTooltip();
        }
      });
      pin.addEventListener("blur", () => {
        if (hoveredMarkerId === marker.id) {
          hoveredMarkerId = null;
          syncPinActiveState();
          renderTooltip();
        }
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
      markedList.replaceChildren(
        el("span", { className: "itd-marked-list-label", textContent: "Checking text…" }),
      );
      return;
    }

    if (vm.markedGroups.length === 0) {
      markedList.replaceChildren(
        el("span", {
          className: "itd-marked-list-label",
          textContent: vm.emptyMarkedLabel ?? "Inspection did not finish scanning characters",
        }),
      );
      return;
    }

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
      const labelText = group.count > 1 ? `${group.label} ×${group.count}` : group.label;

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

    activeLineReveal.hidden = false;
    const tokenNodes = segs.map((seg) => {
      if (seg.kind === "text") {
        return el("span", { className: "itd-reveal-text-run", textContent: seg.text });
      }
      const isSelected = vm.selectedMarker?.id === seg.markerId;
      return el("button", {
        type: "button",
        className: `itd-reveal-token is-${seg.markerKind}`,
        textContent: seg.token,
        "aria-label": `${seg.label} (${seg.codePointHex})`,
        "aria-expanded": String(isSelected),
        onClick: () => callbacks.onSelectMarker?.(seg.markerId),
      });
    });

    activeLineReveal.replaceChildren(
      el("span", { className: "itd-active-line-label", textContent: vm.activeLine.label }),
      el("div", { className: "itd-active-line-tokens" }, ...tokenNodes),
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
    const summaryChildren = [
      el(
        "span",
        { className: "itd-scope-item" },
        el("strong", { textContent: "Accepted: " }),
        sb.acceptedText,
      ),
      el(
        "span",
        { className: "itd-scope-item" },
        el("strong", { textContent: "Evaluated: " }),
        sb.evaluatedText,
      ),
      el(
        "span",
        { className: "itd-scope-item" },
        el("strong", { textContent: "Displayed: " }),
        sb.displayedText,
      ),
    ];
    const barChildren = [el("div", { className: "itd-scope-summary" }, ...summaryChildren)];
    if (sb.isWindowed) {
      barChildren.push(
        el(
          "div",
          { className: "itd-scope-nav" },
          el("button", {
            type: "button",
            className: "itd-btn-compact",
            "data-role": "window-prev",
            disabled: !sb.canPrevWindow,
            textContent: "Previous window",
            onClick: () => callbacks.onWindowChange?.(sb.prevWindowStart),
          }),
          el("button", {
            type: "button",
            className: "itd-btn-compact",
            "data-role": "window-next",
            disabled: !sb.canNextWindow,
            textContent: "Next window",
            onClick: () => callbacks.onWindowChange?.(sb.nextWindowStart),
          }),
        ),
      );
    }
    scopeBar.replaceChildren(...barChildren);
  }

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

    const noteText = vm.sourceMap.hasMalformation
      ? "Invalid bytes or unpaired surrogates are shown as inline hex badges."
      : vm.sourceMap.hasFoldedClusters
        ? "Repeated mark or jamo sequences are folded to keep display responsive; the full exact text is still evaluated."
        : "Showing a bounded window of the text to keep display responsive; the full exact text is still evaluated.";

    const actions = editable
      ? el(
          "div",
          { className: "itd-malformed-actions" },
          el("span", {
            className: "itd-malformed-note",
            textContent: noteText,
          }),
          el("button", {
            type: "button",
            className: "itd-btn-secondary",
            "data-role": "clear-malformed",
            textContent: "Clear to type",
            onClick: () => {
              if (textInput) {
                textInput.value = "";
              }
              callbacks.onInputText?.("", { fromClear: true });
              requestAnimationFrame(() => textInput?.focus());
            },
          }),
        )
      : null;

    malformedStage.replaceChildren(
      el("div", { className: "itd-bad-text-runs", "data-role": "malformed-text" }, ...nodes),
      actions,
    );
  }

  return {
    element: root,
    getTextInput: () => textInput,

    update(vm) {
      latestVm = vm;
      if (!vm) return;

      if (selExample) {
        if (vm.exampleId) {
          selExample.value = vm.exampleId;
        } else {
          customOpt.textContent =
            vm.inputSource?.kind === "file"
              ? `File: ${vm.inputSource.filename || "uploaded"}`
              : vm.inputSource?.kind === "pasted"
                ? "Pasted text"
                : "Custom text";
          selExample.value = "__custom__";
        }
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
      root.removeEventListener("dragover", onDragOver);
      root.removeEventListener("drop", onDrop);
      root.removeEventListener("keydown", onRootKeyDown);
      root.replaceChildren();
    },
  };
}
