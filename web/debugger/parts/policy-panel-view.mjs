/**
 * Embeddable policy-panel part (`.itd-part.itd-policy-head` + `.itd-part.itd-policy-rules`
 * + `.itd-part.itd-policy-other-rules`).
 *
 * Accepts either one unified container OR `{ headContainer, rulesContainer }` so
 * host pages can place the field profile above/beside the text independently.
 *
 * The full rule list (`otherRulesElement`) starts inside the "Other rules" disclosure.
 * A host may move it anywhere, such as a full-width area below its columns; the
 * disclosure still opens and closes it there.
 *
 * The applied policy (`policyStringElement`): its label, each part, and the policy string. It
 * starts at the end of the field policy. A host may move it, for example below the rules on a
 * narrow screen, where it would otherwise push the inspected text down.
 */

import { formatDocReference } from "../present.mjs";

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

// Each piece up to a separator wraps as a unit, so a long string breaks between sections,
// packs and settings rather than inside an ID. Copying still gives the exact string.
function policyStringNodes(policyString) {
  if (!policyString) return [];
  return policyString
    .split(/(?<=[:,+])/)
    .map((piece) => el("span", { className: "itd-policy-string-piece", textContent: piece }));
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
  const otherRulesSummaryEl = el("summary", {
    className: "itd-other-rules-summary",
    "aria-expanded": "false",
    textContent: "Other rules",
  });
  const otherRulesDetails = el(
    "details",
    { className: "itd-other-rules", "data-role": "other-rules", hidden: true },
    otherRulesSummaryEl,
  );
  const otherRulesGrid = el("div", { className: "itd-rule-grid" });
  const otherRulesRoot = el(
    "section",
    {
      className: "itd-part itd-policy-other-rules",
      "data-part": "policy-other-rules",
      "aria-label": "Other rules",
      hidden: true,
    },
    el("p", { className: "itd-eyebrow", textContent: "Other rules" }),
    otherRulesGrid,
  );
  // Element reflection links the toggle to the list wherever the host puts it, without ids.
  otherRulesSummaryEl.ariaControlsElements = [otherRulesRoot];
  otherRulesDetails.append(otherRulesRoot);
  const syncOtherRules = () => {
    otherRulesSummaryEl.setAttribute("aria-expanded", String(otherRulesDetails.open));
    otherRulesRoot.hidden = otherRulesDetails.hidden || !otherRulesDetails.open;
  };
  otherRulesDetails.addEventListener("toggle", syncOtherRules);
  rulesRoot.append(rulesBody, otherRulesDetails);

  const policyStringCode = el("code", { className: "itd-policy-string-code", "data-role": "policy-string" });
  const appliedLabel = el("p", { className: "itd-applied-label", "data-role": "policy-label" });
  const appliedNote = el("p", { className: "itd-applied-note", "data-role": "policy-label-note" });
  const appliedPart = (term, role) => {
    const value = el("dd", { "data-role": role });
    return { row: el("div", { className: "itd-applied-row" }, el("dt", { textContent: term }), value), value };
  };
  const appliedRepertoire = appliedPart("Allowed characters", "policy-repertoire");
  const appliedLength = appliedPart("Length", "policy-limits");
  const appliedBom = appliedPart("Byte-order mark", "policy-bom");
  const appliedEdition = appliedPart("Unicode edition", "policy-edition");
  const policyStringRoot = el(
    "section",
    {
      className: "itd-part itd-policy-string",
      "data-part": "policy-string",
      "aria-label": "Applied policy",
      hidden: true,
    },
    el("p", { className: "itd-eyebrow", textContent: "Applied policy" }),
    appliedLabel,
    appliedNote,
    el(
      "dl",
      { className: "itd-applied-parts" },
      appliedRepertoire.row,
      appliedLength.row,
      appliedBom.row,
      appliedEdition.row,
    ),
    policyStringCode,
    el(
      "p",
      { className: "itd-policy-string-note" },
      "Pass it to ",
      el("code", { className: "itd-policy-code", textContent: "text-inspect --policy-string" }),
      " to check files with this exact policy. The page link keeps it too. Both name the Unicode edition, the character data the policy checks with, so they give the same result wherever that edition is installed.",
    ),
  );
  headRoot.append(policyStringRoot);

  const openDisclosures = new Set();

  function renderExamplesDisclosure(disclosureKey, summaryLabel, docTarget, examples, definition = null) {
    if (!docTarget && !definition && (!examples || examples.length === 0)) return null;
    const details = el("details", {
      className: "itd-doc-disclosure",
      "data-disclosure-key": disclosureKey,
    });
    if (openDisclosures.has(disclosureKey)) {
      details.open = true;
    }
    details.addEventListener("toggle", () => {
      if (details.open) openDisclosures.add(disclosureKey);
      else openDisclosures.delete(disclosureKey);
    });
    details.appendChild(
      el("summary", { className: "itd-doc-summary", textContent: summaryLabel }),
    );
    const body = el("div", { className: "itd-doc-body" });
    if (definition) {
      body.appendChild(
        el("p", { className: "itd-doc-definition" }, el("strong", { textContent: "Matches: " }), definition),
      );
    }
    if (examples && examples.length > 0) {
      const list = el("ul", { className: "itd-doc-examples" });
      for (const ex of examples) {
        const badgeClass =
          ex.verdict === "pass" ? "itd-ex-outcome is-pass" : "itd-ex-outcome is-refuse";
        const verdictWord = ex.verdict === "pass" ? "Admits" : "Refuses";
        const itemChildren = [
          el("div", { className: "itd-ex-head" },
            el("span", { className: badgeClass, textContent: verdictWord }),
            el("span", { className: "itd-ex-label", textContent: ex.label }),
          ),
          el("div", { className: "itd-ex-sample" },
            el("code", { className: "itd-ex-code", textContent: ex.snippet }),
            ...(ex.verdict === "pass" && ex.acceptedSnippet && ex.acceptedSnippet !== ex.snippet
              ? [
                  el("span", { className: "itd-ex-arrow", textContent: " → " }),
                  el("code", { className: "itd-ex-code", textContent: ex.acceptedSnippet }),
                ]
              : []),
          ),
        ];
        if (ex.note) {
          itemChildren.push(el("p", { className: "itd-ex-note", textContent: ex.note }));
        }
        list.appendChild(el("li", { className: "itd-doc-example-item" }, ...itemChildren));
      }
      body.appendChild(list);
    }
    if (docTarget) {
      const ref = formatDocReference(docTarget);
      if (ref) {
        body.appendChild(
          el(
            "p",
            { className: "itd-doc-ref-line" },
            "Documentation: ",
            el("a", {
              className: "itd-doc-link",
              href: ref.url,
              target: "_blank",
              rel: "noopener noreferrer",
              textContent: ref.label,
            }),
          ),
        );
      }
    }
    details.appendChild(body);
    return details;
  }

  function renderRuleRow(rule) {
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

    const children = [
      el(
        "div",
        { className: "itd-rule-row-head" },
        el("h2", { className: "itd-rule-title", textContent: rule.title }),
        select,
      ),
    ];
    children.push(el("p", { className: "itd-rule-desc", textContent: rule.summary }));
    if (rule.repairNote) {
      children.push(el("p", { className: "itd-rule-desc itd-rule-repair", textContent: rule.repairNote }));
    }
    children.push(el("p", { className: "itd-rule-effect", textContent: rule.effectLine }));
    const disclosure = renderExamplesDisclosure(
      `rule:${rule.id}`,
      "Examples & docs",
      rule.docTarget,
      rule.examples,
      rule.description,
    );
    if (disclosure) {
      children.push(disclosure);
    }

    return el("article", { className: "itd-rule-row", "data-rule-row": rule.id }, ...children);
  }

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
    otherRulesElement: otherRulesRoot,
    policyStringElement: policyStringRoot,

    update(vm) {
      const panel = vm?.policyPanel;
      if (!panel) {
        headBody.replaceChildren();
        policyStringRoot.hidden = true;
        rulesBody.replaceChildren();
        otherRulesDetails.hidden = true;
        syncOtherRules();
        return;
      }

      // 1. Named field profiles selector (`prose@1` / `label@1`)
      const activeField =
        panel.fields?.find((f) => f.selected) ??
        ({
          id: panel.fieldId,
          title: panel.fieldName,
          summary: panel.fieldSummary,
          docTarget: panel.fieldDocTarget,
          examples: [],
        });

      const fieldButtons = (panel.fields ?? []).map((f) =>
        el("button", {
          type: "button",
          className: `itd-seg-btn${f.selected ? " is-selected" : ""}`,
          "data-role": "field-btn",
          "data-field-id": f.id,
          "aria-pressed": String(f.selected),
          textContent: f.title,
          onClick: () => {
            if (!f.selected) {
              callbacks.onFieldChange?.(f.id);
            }
          },
        }),
      );

      const headChildren = [];
      const resetButton = () =>
        el("button", {
          type: "button",
          className: "itd-btn-secondary",
          "data-role": "reset-policy",
          textContent: "Reset",
          onClick: () => callbacks.onResetPolicy?.(),
        });
      if (panel.linkError) {
        const { message, part, editions } = panel.linkError;
        const code = (text) => el("code", { className: "itd-policy-code", textContent: text });
        headChildren.push(
          el(
            "div",
            { className: "itd-link-error", "data-role": "policy-link-error", role: "alert" },
            el("p", {
              className: "itd-link-error-title",
              textContent: "The policy in this page's link was not applied.",
            }),
            el(
              "p",
              { className: "itd-link-error-reason", "data-role": "policy-link-error-reason" },
              message,
              ...(part ? [" At: ", code(part)] : []),
            ),
            // A link from a debugger with another edition: which this one has, and where to go.
            editions?.length > 0
              ? el(
                  "p",
                  { className: "itd-link-error-reason", "data-role": "policy-link-error-editions" },
                  editions.length === 1 ? "This debugger has only edition " : "This debugger has only editions ",
                  ...editions.flatMap((id, i) => (i === 0 ? [code(id)] : [" and ", code(id)])),
                  ". To check text with the link's edition, open the link in a debugger that has it.",
                )
              : null,
            el(
              "div",
              { className: "itd-link-error-foot" },
              el("p", { textContent: "Nothing is checked until you change the policy or press Reset." }),
              resetButton(),
            ),
          ),
        );
      }
      if (fieldButtons.length > 0) {
        headChildren.push(
          el(
            "div",
            {
              className: "itd-segmented",
              "data-role": "field-selector",
              role: "group",
              "aria-label": "Field profile",
            },
            ...fieldButtons,
          ),
        );
      } else {
        headChildren.push(el("p", { className: "itd-field-name", textContent: panel.fieldName }));
      }
      headChildren.push(
        el("p", { className: "itd-field-summary", textContent: panel.fieldSummary }),
      );
      const fieldDisclosure = renderExamplesDisclosure(
        `field:${activeField.id}`,
        "Profile assumptions & examples",
        activeField.docTarget,
        activeField.examples,
      );
      if (fieldDisclosure) {
        headChildren.push(fieldDisclosure);
      }

      // 2. Allowed characters (writing-system packs, shown only when selected)
      const rep = panel.repertoire ?? { mode: "unrestricted", packs: [] };
      const isPackMode = rep.mode === "pack-union";
      const repSection = el(
        "div",
        { className: "itd-repertoire-box", "data-role": "repertoire-control" },
        el("p", { className: "itd-sub-eyebrow", textContent: "Allowed characters" }),
        el(
          "div",
          {
            className: "itd-segmented",
            role: "group",
            "aria-label": "Allowed characters mode",
          },
          el("button", {
            type: "button",
            className: `itd-seg-btn${!isPackMode ? " is-selected" : ""}`,
            "data-role": "repertoire-mode-btn",
            "data-mode": "unrestricted",
            "aria-pressed": String(!isPackMode),
            textContent: "Any writing system",
            onClick: () => {
              if (isPackMode) callbacks.onRepertoireModeChange?.("unrestricted");
            },
          }),
          el("button", {
            type: "button",
            className: `itd-seg-btn${isPackMode ? " is-selected" : ""}`,
            "data-role": "repertoire-mode-btn",
            "data-mode": "pack-union",
            "aria-pressed": String(isPackMode),
            textContent: "Selected packs",
            onClick: () => {
              if (!isPackMode) callbacks.onRepertoireModeChange?.("pack-union");
            },
          }),
        ),
      );

      const packList = el("div", {
        className: "itd-pack-list",
        "data-role": "pack-list",
        hidden: !isPackMode,
      });
      if (isPackMode) {
        packList.appendChild(
          el("p", {
            className: "itd-pack-note",
            textContent: "Packs restrict letters, spellings, punctuation, and symbols:",
          }),
        );
        for (const p of rep.packs ?? []) {
          const cb = el("input", {
            type: "checkbox",
            className: "itd-pack-checkbox",
            "data-role": "pack-checkbox",
            "data-pack-id": p.id,
          });
          cb.checked = Boolean(p.checked);
          cb.addEventListener("change", () => {
            callbacks.onTogglePack?.(p.id, cb.checked);
          });
          packList.appendChild(
            el(
              "label",
              { className: "itd-pack-item" },
              cb,
              el(
                "span",
                { className: "itd-pack-text" },
                el("span", { className: "itd-pack-label", textContent: p.shortLabel }),
                el("span", { className: "itd-pack-summary", textContent: p.summary }),
              ),
            ),
          );
        }
        const packExamples = (rep.packs ?? []).flatMap((p) =>
          p.checked ? (p.examples ?? []) : [],
        );
        const packDisclosure = renderExamplesDisclosure(
          "packs:details",
          "Pack examples & docs",
          rep.docTarget,
          packExamples.slice(0, 4),
        );
        if (packDisclosure) {
          packList.appendChild(packDisclosure);
        }
      }
      repSection.appendChild(packList);

      if (rep.errorMessage) {
        repSection.appendChild(
          el("p", {
            className: "itd-repertoire-error",
            "data-role": "repertoire-error",
            role: "alert",
            textContent: rep.errorMessage,
          }),
        );
      }
      headChildren.push(repSection);

      if (panel.canReset && panel.diffSummary) {
        headChildren.push(
          el(
            "div",
            { className: "itd-policy-diff-bar" },
            el(
              "div",
              { className: "itd-policy-diff-body" },
              el("p", {
                className: "itd-policy-diff-text",
                "data-role": "policy-diff-text",
                textContent: panel.diffSummary,
              }),
            ),
            panel.linkError ? null : resetButton(),
          ),
        );
      }

      headBody.replaceChildren(...headChildren);

      const applied = panel.applied;
      policyStringRoot.hidden = !applied;
      appliedLabel.textContent = applied?.label ?? "";
      appliedNote.textContent = applied?.labelNote ?? "";
      appliedNote.hidden = !applied?.labelNote;
      appliedRepertoire.value.textContent = applied?.repertoire ?? "";
      appliedLength.value.textContent = applied?.length ?? "";
      appliedBom.value.textContent = applied?.bom ?? "";
      appliedEdition.value.textContent = applied?.edition ?? "";
      if ((applied?.pinned ?? "") !== policyStringCode.textContent) {
        policyStringCode.replaceChildren(...policyStringNodes(applied?.pinned ?? ""));
      }

      // 3. "Affects this text" rules + repertoire refusal explanation, in one list
      const affectedRows = panel.affectedRules.map(renderRuleRow);
      if (panel.repertoireRefused) {
        affectedRows.unshift(
          el(
            "article",
            { className: "itd-rule-row", "data-role": "repertoire-affected-row" },
            el(
              "div",
              { className: "itd-rule-row-head" },
              el("h2", { className: "itd-rule-title", textContent: "Allowed characters" }),
            ),
            el("p", {
              className: "itd-rule-desc",
              textContent:
                "Selected writing-system packs allow only their listed letters, canonical spellings, and shared punctuation or symbols.",
            }),
            el("p", {
              className: "itd-rule-effect",
              textContent: panel.repertoireEffectLine,
            }),
          ),
        );
      }

      if (affectedRows.length === 0) {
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
      } else {
        const listChildren = [el("div", { className: "itd-policy-rules-list" }, ...affectedRows)];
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
      }

      // 4. "Other rules" (persistent <details> so live toggles preserve open state)
      const otherList = panel.otherRules ?? [];
      if (otherList.length > 0 && vm.phase !== "loading") {
        otherRulesDetails.hidden = false;
        otherRulesSummaryEl.textContent = `Other rules (${otherList.length})`;
        otherRulesGrid.replaceChildren(...otherList.map(renderRuleRow));
      } else {
        otherRulesDetails.hidden = true;
        otherRulesGrid.replaceChildren();
      }
      syncOtherRules();
    },

    destroy() {
      openDisclosures.clear();
      headRoot.replaceChildren();
      rulesRoot.replaceChildren();
      otherRulesRoot.remove();
      policyStringRoot.remove();
    },
  };
}
