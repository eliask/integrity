/**
 * Embeddable inspection part (`.itd-part.itd-review`): the review@1 answer to "what in this text
 * deserves attention?", shown before any field policy. A headline, one row per kind of warning
 * with its count and first location, and what the text has that is only described.
 *
 * Mounts strictly inside the provided container with zero global IDs or state.
 */

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, val] of Object.entries(props)) {
    if (val === undefined || val === null) continue;
    if (key === "className") {
      node.className = val;
    } else if (key === "textContent") {
      node.textContent = String(val);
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
    node.appendChild(typeof child === "string" ? document.createTextNode(child) : child);
  }
  return node;
}

const PILL_CLASS = Object.freeze({
  attention: "is-attention",
  clear: "is-clear",
  empty: "is-clear",
});

export function createReviewView(container, callbacks = {}) {
  const root = el("section", {
    className: "itd-part itd-review",
    "data-part": "review",
    "aria-live": "polite",
    "aria-label": "Inspection",
  });
  container.replaceChildren(root);

  const warningRow = (row) => {
    const head = el(
      "div",
      { className: "itd-review-row" },
      el("span", { className: "itd-review-label", textContent: row.label }),
      el("span", { className: "itd-review-count", "data-role": "review-count", textContent: row.count }),
      row.where ? el("span", { className: "itd-review-where", textContent: row.where }) : null,
      row.what ? el("span", { className: "itd-review-what", textContent: row.what }) : null,
      row.markerId
        ? el("button", {
            type: "button",
            className: "itd-btn-compact",
            "data-role": "review-show",
            textContent: "Show in text",
            onClick: () => callbacks.onSelectMarker?.(row.markerId, { forceSelect: true }),
          })
        : null,
    );
    const word = row.word
      ? el(
          "p",
          { className: "itd-review-word", "data-role": "review-word", dir: "ltr" },
          ...row.word.map((seg) =>
            seg.odd ? el("mark", { className: "itd-review-odd", textContent: seg.text }) : seg.text,
          ),
        )
      : null;
    return el(
      "li",
      { className: "itd-review-item", "data-role": "review-warning", "data-reason": row.reason },
      head,
      word,
      ...row.detailLines.map((line) =>
        el("p", { className: "itd-review-note", "data-role": "review-note", textContent: line }),
      ),
      row.explanation
        ? el("p", { className: "itd-review-explain", "data-role": "review-explanation", textContent: row.explanation })
        : null,
      row.nextStep
        ? el(
            "p",
            { className: "itd-review-next", "data-role": "review-next-step" },
            el("strong", { textContent: "What to do: " }),
            row.nextStep,
          )
        : null,
    );
  };

  return {
    element: root,

    update(vm) {
      const review = vm?.review;
      if (!review) {
        root.replaceChildren();
        return;
      }
      const pill = PILL_CLASS[review.outcome] ?? (review.status === "checking" ? "is-checking" : "is-unfinished");
      const children = [
        el(
          "div",
          { className: "itd-review-header" },
          el("span", {
            className: `itd-review-pill ${pill}`,
            "data-role": "review-headline",
            textContent: review.headline,
          }),
        ),
      ];
      if (review.detail) {
        children.push(el("p", { className: "itd-review-detail", "data-role": "review-detail", textContent: review.detail }));
      }
      if (review.warnings.length > 0) {
        children.push(
          el("ul", { className: "itd-review-list", "data-role": "review-warnings" }, ...review.warnings.map(warningRow)),
        );
      }
      if (review.shownNote) {
        children.push(el("p", { className: "itd-review-shown", "data-role": "review-shown", textContent: review.shownNote }));
      }
      for (const described of review.descriptions) {
        children.push(
          el(
            "p",
            { className: "itd-review-described", "data-role": "review-described" },
            el("strong", { textContent: `${described.name}:` }),
            ` ${described.text}`,
          ),
        );
      }
      root.replaceChildren(...children);
    },

    destroy() {
      root.replaceChildren();
      container.replaceChildren();
    },
  };
}
