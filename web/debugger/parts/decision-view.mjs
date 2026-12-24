/**
 * Embeddable decision-explanation part (`.itd-part.itd-decision`).
 *
 * Mounts strictly inside the provided container with zero global IDs or state,
 * displaying verdict pill, refusal jump action, the refusal's other violations (each selectable),
 * before/stored diff, and copy action.
 */

/** Shown beside a copy button when the browser refused the write. */
const COPY_FAILED_NOTE = "The browser did not allow the copy. Select the text above and copy it by hand.";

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

export function createDecisionView(container, callbacks = {}) {
  const root = el("section", {
    className: "itd-part itd-decision",
    "data-part": "decision",
    "aria-live": "polite",
    "aria-label": "Policy decision",
  });
  container.replaceChildren(root);

  return {
    element: root,

    update(vm) {
      const dec = vm?.decision;
      if (!dec) {
        root.replaceChildren();
        return;
      }

      // Green only for text a chosen policy accepts unchanged and the review leaves clear; a
      // repair is shown as a change, and a warning left keeps the pill neutral.
      const pillClass =
        dec.kind === "pass"
          ? !dec.clear
            ? "itd-verdict-pill is-neutral"
            : dec.repaired
              ? "itd-verdict-pill is-repaired"
              : "itd-verdict-pill is-pass"
          : dec.kind === "refuse" || dec.kind === "error"
            ? "itd-verdict-pill is-refuse"
            : "itd-verdict-pill is-checking";

      const headerItems = [
        // What the policy checks, as the engine words it, so no verdict stands without its policy.
        dec.policyName
          ? el("span", {
              className: "itd-decision-policy",
              "data-role": "decision-policy",
              textContent: `${dec.policyName}:`,
            })
          : null,
        el("span", {
          className: pillClass,
          "data-role": "verdict-heading",
          textContent: dec.heading,
        }),
      ];

      if (dec.refusalLocation) {
        headerItems.push(
          el("button", {
            type: "button",
            className: "itd-btn-compact",
            "data-role": "jump-refusal",
            textContent: dec.refusalLocation.label,
            onClick: () => callbacks.onJumpToRefusal?.(dec.refusalLocation),
          }),
        );
      }

      const children = [
        el("div", { className: "itd-result-header" }, ...headerItems),
        dec.gloss ? el("p", { className: "itd-result-note", "data-role": "verdict-gloss", textContent: dec.gloss }) : null,
        el("p", {
          className: "itd-result-summary",
          "data-role": "result-summary",
          textContent: dec.summary,
        }),
      ];

      if (dec.orderNote) {
        children.push(
          el("p", { className: "itd-result-note", "data-role": "result-order-note", textContent: dec.orderNote }),
        );
      }
      if (dec.nextStep) {
        children.push(
          el("p", { className: "itd-result-note", "data-role": "result-next-step", textContent: dec.nextStep }),
        );
      }
      if (dec.overlapSentence) {
        children.push(
          el("p", { className: "itd-result-overlap", "data-role": "result-overlap", textContent: dec.overlapSentence }),
        );
      }
      // The refusal's other violations: selecting one explains it instead.
      const others = dec.otherViolations ?? [];
      if (others.length > 0) {
        children.push(
          el(
            "div",
            { className: "itd-result-others", "data-role": "other-violations" },
            el("p", { className: "itd-result-note", textContent: "Also refused:" }),
            el(
              "ul",
              { className: "itd-violation-list" },
              ...others.map((item) =>
                el(
                  "li",
                  {},
                  el("button", {
                    type: "button",
                    className: "itd-btn-compact itd-violation-btn",
                    "data-role": "select-violation",
                    "data-index": item.index,
                    textContent: item.text,
                    onClick: () => callbacks.onSelectViolation?.(item),
                  }),
                ),
              ),
            ),
          ),
        );
      }
      if (dec.violationsNote) {
        children.push(
          el("p", {
            className: "itd-result-note",
            "data-role": "result-violations-note",
            textContent: dec.violationsNote,
          }),
        );
      }
      if (dec.checksNote) {
        children.push(
          el("p", { className: "itd-result-note", "data-role": "result-checks-note", textContent: dec.checksNote }),
        );
      }
      if (dec.incompleteNotice) {
        children.push(
          el("p", {
            className: "itd-result-note",
            "data-role": "result-incomplete-note",
            textContent: dec.incompleteNotice,
          }),
        );
      }

      if (dec.showStoredPreview) {
        const beforeNode = el("div", { className: "itd-diff-value", "data-role": "before-text" });
        for (const seg of dec.beforeSegments) {
          if (seg.kind === "token") {
            beforeNode.appendChild(
              el("span", { className: "itd-code-chip", title: seg.title, textContent: seg.token }),
            );
          } else {
            beforeNode.appendChild(document.createTextNode(seg.text));
          }
        }

        const copyBtn = el("button", {
          type: "button",
          className: "itd-btn-secondary",
          "data-role": "copy-accepted",
          textContent: vm.copiedFeedback === "failed" ? "Could not copy" : vm.copiedFeedback ? "Copied" : "Copy accepted text",
          onClick: () => callbacks.onCopyAccepted?.(dec.copyText ?? dec.afterText),
        });

        children.push(
          el(
            "div",
            { className: "itd-diff-grid" },
            el("span", { className: "itd-diff-label", textContent: "Before" }),
            beforeNode,
            el("span", { className: "itd-diff-label", textContent: "Text after repairs" }),
            el(
              "div",
              { className: "itd-diff-after-row" },
              el("span", {
                className: "itd-diff-value",
                "data-role": "stored-text",
                textContent: dec.afterText,
              }),
              dec.canCopyAccepted ? copyBtn : null,
              dec.canCopyAccepted && vm.copiedFeedback === "failed"
                ? el("span", { className: "itd-copy-failed", "data-role": "copy-failed", role: "alert", textContent: COPY_FAILED_NOTE })
                : null,
            ),
          ),
        );
      }

      root.replaceChildren(...children.filter(Boolean));
    },

    destroy() {
      root.replaceChildren();
    },
  };
}
