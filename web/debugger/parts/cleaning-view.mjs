/**
 * Embeddable cleaning part (`.itd-part.itd-cleaning`): the steps a reader can choose to clean a
 * copy of the text, and, live as the text, policy or steps change, what the field policy says of
 * the result, every change in text order, the text itself and a copy button that names what it
 * copies: accepted text only when the policy accepts it, proposed text otherwise.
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
  accepted: "is-pass",
  refused: "is-refuse",
  "not-checked": "is-refuse",
});

export function createCleaningView(container, callbacks = {}) {
  const root = el("section", {
    className: "itd-part itd-cleaning",
    "data-part": "cleaning",
    "aria-label": "Clean a copy",
  });
  const title = el("h2", { className: "itd-eyebrow", textContent: "Clean a copy" });
  const intro = el("p", {
    className: "itd-cleaning-intro",
    textContent: "Choose what to remove or replace. The field policy then checks the whole result.",
  });
  // The steps are built once, so a checkbox keeps its focus while the result below it changes.
  const stepList = el("ol", { className: "itd-cleaning-steps", "data-role": "clean-steps" });
  const fieldset = el(
    "fieldset",
    { className: "itd-cleaning-fieldset" },
    el("legend", { textContent: "Steps, in the order they run" }),
    stepList,
  );
  const result = el("div", {
    className: "itd-cleaning-result",
    "data-role": "clean-result",
    "aria-live": "polite",
  });
  root.append(title, intro, fieldset, result);
  container.replaceChildren(root);

  const boxes = new Map();
  const buildSteps = (steps) => {
    stepList.replaceChildren(
      ...steps.map((step) => {
        const box = el("input", {
          type: "checkbox",
          checked: step.checked,
          "data-role": "clean-step",
          "data-step-id": step.id,
        });
        box.addEventListener("change", () => callbacks.onToggleStep?.(step.id, box.checked));
        boxes.set(step.id, box);
        return el(
          "li",
          { className: "itd-cleaning-step" },
          el(
            "label",
            {},
            box,
            el("span", { textContent: step.label }),
            step.hint ? el("span", { className: "itd-cleaning-hint", textContent: step.hint }) : null,
          ),
        );
      }),
    );
  };

  const changeItem = (change) =>
    el(
      "li",
      {
        className: "itd-cleaning-change",
        "data-role": "clean-change",
        "data-utf16-start": change.utf16Start,
        "data-utf16-end": change.utf16End,
      },
      el(
        "div",
        { className: "itd-cleaning-change-row" },
        el("span", { className: "itd-cleaning-change-text", "data-role": "clean-change-text", textContent: change.text }),
        el("span", { className: "itd-cleaning-where", textContent: change.where }),
        change.markerId
          ? el("button", {
              type: "button",
              className: "itd-btn-compact",
              "data-role": "clean-show",
              textContent: "Show in text",
              onClick: () => callbacks.onSelectMarker?.(change.markerId, { forceSelect: true }),
            })
          : null,
      ),
      change.by ? el("span", { className: "itd-cleaning-by", "data-role": "clean-change-by", textContent: change.by }) : null,
    );

  return {
    element: root,

    update(vm) {
      const c = vm?.cleaning;
      root.hidden = !c;
      if (!c) {
        result.replaceChildren();
        return;
      }
      if (boxes.size !== c.steps.length) buildSteps(c.steps);
      for (const step of c.steps) {
        const box = boxes.get(step.id);
        if (box && box.checked !== step.checked) box.checked = step.checked;
      }

      const children = [
        el(
          "div",
          { className: "itd-result-header" },
          c.policyName
            ? el("span", { className: "itd-decision-policy", textContent: `${c.policyName}:` })
            : null,
          el("span", {
            className: `itd-verdict-pill ${PILL_CLASS[c.status] ?? "is-checking"}`,
            "data-role": "clean-heading",
            textContent: c.heading,
          }),
        ),
      ];
      if (c.summary) {
        children.push(el("p", { className: "itd-result-summary", "data-role": "clean-summary", textContent: c.summary }));
      }
      if (c.reasons.length > 0) {
        children.push(
          el(
            "ul",
            { className: "itd-cleaning-reasons", "data-role": "clean-reasons" },
            ...c.reasons.map((reason) => el("li", { textContent: reason })),
          ),
        );
      }
      for (const [role, note] of [
        ["clean-reasons-note", c.reasonsNote],
        ["clean-checks-note", c.checksNote],
        ["clean-changes-note", c.changesNote],
      ]) {
        if (note) children.push(el("p", { className: "itd-result-note", "data-role": role, textContent: note }));
      }
      if (c.changes.length > 0) {
        children.push(el("ol", { className: "itd-cleaning-changes", "data-role": "clean-changes" }, ...c.changes.map(changeItem)));
      }
      if (c.preview) {
        const p = c.preview;
        children.push(
          el(
            "div",
            { className: `itd-cleaning-preview is-${p.copyKind}` },
            el("span", { className: "itd-diff-label", "data-role": "clean-text-label", textContent: p.label }),
            el("pre", { className: "itd-cleaning-text", "data-role": "clean-text", textContent: p.text }),
            el(
              "div",
              { className: "itd-cleaning-copy-row" },
              el("button", {
                type: "button",
                className: "itd-btn-secondary",
                "data-role": p.copyKind === "accepted" ? "copy-clean-accepted" : "copy-clean-proposed",
                textContent: vm.cleanCopied ? "Copied" : p.copyLabel,
                onClick: () => callbacks.onCopy?.(p.copyText),
              }),
              p.copyNote ? el("span", { className: "itd-result-note", "data-role": "clean-copy-note", textContent: p.copyNote }) : null,
            ),
          ),
        );
      }
      result.replaceChildren(...children);
    },

    destroy() {
      root.replaceChildren();
      container.replaceChildren();
    },
  };
}
