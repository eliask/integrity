/**
 * Embeddable policy-panel part (`.itd-part.itd-policy-head` + `.itd-part.itd-policy-rules`).
 *
 * Accepts either one unified container OR `{ headContainer, rulesContainer }` so
 * host pages can place the field profile above/beside the text independently.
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

export function createPolicyPanelView(target, callbacks = {}) {
  const singleContainer =
    target && typeof target.appendChild === "function" ? target : null;
  const headContainer = singleContainer ? el("div") : target.headContainer;
  const rulesContainer = singleContainer ? el("div") : target.rulesContainer;

  const headRoot = el(
    "section",
    {
      className: "itd-part itd-policy-head",
      "data-part": "policy-head",
      "aria-label": "Field policy",
    },
    el("p", { className: "itd-eyebrow", textContent: "Field policy" }),
  );
  const headBody = el("div", { "data-role": "policy-head-body" });
  headRoot.appendChild(headBody);

  const rulesRoot = el(
    "section",
    {
      className: "itd-part itd-policy-rules",
      "data-part": "policy-rules",
      "aria-label": "Affects this text",
    },
    el("p", { className: "itd-eyebrow", textContent: "Affects this text" }),
  );
  const rulesBody = el("div", { "data-role": "policy-rules-body" });
  rulesRoot.appendChild(rulesBody);

  if (singleContainer) {
    const stack = el("div", { className: "itd-policy-stack" }, headRoot, rulesRoot);
    singleContainer.replaceChildren(stack);
  } else {
    headContainer.replaceChildren(headRoot);
    rulesContainer.replaceChildren(rulesRoot);
  }

  return {
    headElement: headRoot,
    rulesElement: rulesRoot,

    update(vm) {
      const panel = vm?.policyPanel;
      if (!panel) {
        headBody.replaceChildren();
        rulesBody.replaceChildren();
        return;
      }

      const headChildren = [
        el("p", { className: "itd-field-name", textContent: panel.fieldName }),
        el("p", { className: "itd-field-summary", textContent: panel.fieldSummary }),
      ];
      if (panel.canReset && panel.diffSummary) {
        headChildren.push(
          el(
            "div",
            { className: "itd-policy-diff-bar" },
            el("p", {
              className: "itd-policy-diff-text",
              "data-role": "policy-diff-text",
              textContent: panel.diffSummary,
            }),
            el("button", {
              type: "button",
              className: "itd-btn-secondary",
              "data-role": "reset-policy",
              textContent: "Reset",
              onClick: () => callbacks.onResetPolicy?.(),
            }),
          ),
        );
      }
      headBody.replaceChildren(...headChildren);

      if (panel.affectedRules.length === 0) {
        rulesBody.replaceChildren(
          el("p", {
            className: "itd-rule-desc",
            "data-role": "policy-empty-reason",
            textContent:
              panel.emptyReason ??
              (vm.phase === "loading" || vm.phase === "checking"
                ? "Checking active rules…"
                : "Inspection did not complete, so whether rules matched is not known."),
          }),
        );
        return;
      }

      const rows = panel.affectedRules.map((rule) => {
        const select = el(
          "select",
          {
            className: "itd-rule-action-select",
            "aria-label": `Action for ${rule.title}`,
            "data-rule-id": rule.id,
            onChange: (ev) => {
              callbacks.onRuleActionChange?.(rule.id, ev.target.value);
            },
          },
          ...rule.allowedActions.map((opt) =>
            el("option", { value: opt.value, textContent: opt.label }),
          ),
        );
        select.value = rule.currentAction;

        return el(
          "article",
          { className: "itd-rule-row", "data-rule-row": rule.id },
          el(
            "div",
            { className: "itd-rule-row-head" },
            el("h2", { className: "itd-rule-title", textContent: rule.title }),
            select,
          ),
          el("p", { className: "itd-rule-desc", textContent: rule.description }),
          el("p", { className: "itd-rule-effect", textContent: rule.effectLine }),
        );
      });

      const listChildren = [el("div", { className: "itd-policy-rules-list" }, ...rows)];
      if (panel.incompleteNotice) {
        listChildren.push(
          el("p", {
            className: "itd-rule-desc",
            "data-role": "policy-incomplete-note",
            textContent: panel.incompleteNotice,
          }),
        );
      }
      rulesBody.replaceChildren(...listChildren);
    },

    destroy() {
      headRoot.replaceChildren();
      rulesRoot.replaceChildren();
    },
  };
}
