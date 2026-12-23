/**
 * Embeddable character-explanation part (`.itd-part.itd-character-detail`).
 *
 * Mounts strictly inside the provided container, holds no page-global IDs or state,
 * and shows compact code-point breakdown, UTF-8 / conditional UTF-16 bytes, and
 * policy explanation for the currently selected marker.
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
    } else if (key === "onClick" && typeof val === "function") {
      node.addEventListener("click", val);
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

export function createCharacterDetailView(container, callbacks = {}) {
  const root = el("section", {
    className: "itd-part itd-character-detail",
    "data-part": "character-detail",
    "aria-label": "Selected character details",
    hidden: true,
  });
  container.replaceChildren(root);

  const onKeyDown = (ev) => {
    if (ev.key === "Escape") {
      ev.stopPropagation();
      callbacks.onClose?.();
    }
  };
  root.addEventListener("keydown", onKeyDown);

  return {
    element: root,

    update(vm) {
      const sel = vm?.selectedMarker ?? null;
      if (!sel) {
        root.hidden = true;
        root.replaceChildren();
        return;
      }

      const controls = [];
      if (sel.groupCount > 1) {
        controls.push(
          el("span", {
            className: "itd-detail-step-label",
            "data-role": "detail-step-label",
            textContent: `${sel.groupIndex + 1} of ${sel.groupCount}`,
          }),
          el("button", {
            type: "button",
            className: "itd-btn-compact",
            "data-role": "detail-prev",
            "aria-label": "Previous occurrence",
            textContent: "←",
            onClick: () => callbacks.onSelectMarker?.(sel.prevMarkerId, { forceSelect: true }),
          }),
          el("button", {
            type: "button",
            className: "itd-btn-compact",
            "data-role": "detail-next",
            "aria-label": "Next occurrence",
            textContent: "→",
            onClick: () => callbacks.onSelectMarker?.(sel.nextMarkerId, { forceSelect: true }),
          }),
        );
      }
      controls.push(
        el("button", {
          type: "button",
          className: "itd-btn-compact",
          "data-role": "detail-close",
          "aria-label": "Close character details",
          textContent: "×",
          onClick: () => callbacks.onClose?.(sel.id),
        }),
      );

      const cells = sel.neighbors.map((n) => {
        const metaLines = [];
        if (n.isInvalidUnit) {
          const offsetLabel =
            n.unitKind === "utf16-unit"
              ? `at unit ${n.nativeStart.toLocaleString("en-US")}`
              : `at byte ${n.nativeStart.toLocaleString("en-US")}`;
          metaLines.push(
            el("div", {
              className: "itd-neighbor-cp",
              textContent: n.unitKind === "utf16-unit" ? "Unpaired surrogate" : "Invalid byte",
            }),
            el("div", {
              className: "itd-neighbor-bytes",
              textContent: offsetLabel,
            }),
          );
        } else {
          metaLines.push(
            el("div", { className: "itd-neighbor-cp", textContent: n.codePointHex }),
            ...(n.unicodeName
              ? [el("div", { className: "itd-neighbor-name", textContent: n.unicodeName })]
              : []),
            el("div", { className: "itd-neighbor-bytes", textContent: `UTF-8 ${n.utf8Hex}` }),
          );
          if (n.showUtf16 && n.utf16Hex) {
            metaLines.push(
              el("div", { className: "itd-neighbor-bytes", textContent: `UTF-16 ${n.utf16Hex}` }),
            );
          }
          if (sel.showScript && n.scriptLabel) {
            metaLines.push(
              el("div", { className: "itd-neighbor-prop", textContent: `Script: ${n.scriptLabel}` }),
            );
          }
          if (n.isOdd) {
            metaLines.push(
              el("div", { className: "itd-neighbor-odd", textContent: "Odd one out" }),
            );
          }
          if (sel.showCategory && n.categoryLabel) {
            metaLines.push(
              el("div", {
                className: "itd-neighbor-prop",
                textContent: `Category: ${n.categoryLabel}`,
              }),
            );
          }
        }
        return el(
          "div",
          {
            className: `itd-neighbor-cell ${n.role === "target" ? `is-target is-${sel.kind}` : ""}${n.isOdd ? " is-odd" : ""}${sel.oddLetters?.length > 0 && n.role === "target" && !n.isOdd ? " is-same-script" : ""}`,
          },
          el(
            "div",
            { className: "itd-neighbor-glyph" },
            n.isInvisible || n.isInvalidUnit
              ? el("span", {
                  className: `itd-code-chip is-${n.role === "target" ? sel.kind : "structure"}`,
                  textContent: n.glyphOrToken,
                })
              : n.glyphOrToken,
          ),
          ...metaLines,
        );
      });

      const children = [
        el(
          "div",
          { className: "itd-detail-header" },
          el(
            "div",
            { className: "itd-detail-heading-group" },
            el("h3", { className: "itd-detail-title", "data-role": "detail-title", textContent: sel.label }),
            el("span", { className: "itd-detail-codepoint", "data-role": "detail-codepoint", textContent: sel.codePointHex }),
          ),
          el("div", { className: "itd-detail-controls" }, ...controls),
        ),
        el("div", { className: "itd-neighbor-strip" }, ...cells),
      ];
      if (sel.constituents.length === 1 && sel.gloss) {
        children.push(
          el("p", { className: "itd-detail-gloss", "data-role": "detail-gloss", textContent: sel.gloss }),
        );
      }
      children.push(
        el("p", {
          className: "itd-detail-meta-line",
          "data-role": "detail-meta",
          textContent: `${sel.contextSentence} ${sel.policyEffectSentence}`,
        }),
      );
      const opening = root.hidden;
      root.hidden = false;
      root.replaceChildren(...children);
      // A detail that just opened is scrolled into view, so a tap near the bottom of a small
      // screen does not open it below the fold.
      if (opening) root.scrollIntoView?.({ block: "nearest" });
    },

    destroy() {
      root.removeEventListener("keydown", onKeyDown);
      root.replaceChildren();
    },
  };
}
