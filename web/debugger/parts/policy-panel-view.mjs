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

import { formatDocReference, LIMIT_UNIT_CHOICES } from "../present.mjs";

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

// A button that copies and then says so for a moment. The callback returns whether it copied.
function copyButton(label, role, copy) {
  const button = el("button", {
    type: "button",
    className: "itd-btn-secondary",
    "data-role": role,
    textContent: label,
  });
  let timer = null;
  button.addEventListener("click", async () => {
    const ok = await copy();
    button.textContent = ok ? "Copied" : "Could not copy";
    clearTimeout(timer);
    timer = setTimeout(() => {
      button.textContent = label;
    }, 2000);
  });
  return button;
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
      "aria-label": "Choose a field policy",
    },
    el("p", { className: "itd-eyebrow", textContent: "Choose a field policy" }),
  );
  const headBody = el("div", { "data-role": "policy-head-body" });
  // The length control and the reset bar sit outside the part that is rebuilt on every update, so
  // a number being typed keeps its focus.
  const headFoot = el("div", { "data-role": "policy-head-foot" });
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

  const lengthUnit = el(
    "select",
    { className: "itd-length-unit", "data-role": "length-unit", "aria-label": "Length unit" },
    ...LIMIT_UNIT_CHOICES.map((u) => el("option", { value: u.id, textContent: u.label })),
  );
  const lengthInput = (role, label) =>
    el("input", {
      type: "text",
      inputMode: "numeric",
      autocomplete: "off",
      className: "itd-length-input",
      "data-role": role,
      "aria-label": label,
      placeholder: "none",
    });
  const lengthMin = lengthInput("length-min", "Minimum length");
  const lengthMax = lengthInput("length-max", "Maximum length");
  const lengthHint = el("p", { className: "itd-length-hint", "data-role": "length-hint" });
  const lengthError = el("p", {
    className: "itd-repertoire-error",
    "data-role": "length-error",
    role: "alert",
    hidden: true,
  });
  const lengthOther = el("p", { className: "itd-length-hint", "data-role": "length-other", hidden: true });
  const lengthRoot = el(
    "div",
    { className: "itd-length-box", "data-role": "length-control", hidden: true },
    el(
      "div",
      { className: "itd-length-row" },
      el("span", { className: "itd-sub-eyebrow", textContent: "Length" }),
      el("label", { className: "itd-length-field" }, el("span", { textContent: "min" }), lengthMin),
      el("label", { className: "itd-length-field" }, el("span", { textContent: "max" }), lengthMax),
      el("label", { className: "itd-length-field itd-length-unit-field" }, lengthUnit),
    ),
    lengthHint,
    lengthOther,
    lengthError,
  );
  // The unit last chosen, kept while neither bound is set.
  let chosenUnit = LIMIT_UNIT_CHOICES[0].id;
  const parseBound = (input) => {
    const raw = input.value.trim();
    if (raw === "") return { value: null };
    if (!/^\d{1,15}$/.test(raw)) return { error: "Lengths are whole numbers, such as 1." };
    return { value: Number(raw) };
  };
  const applyLength = () => {
    const min = parseBound(lengthMin);
    const max = parseBound(lengthMax);
    const error =
      min.error ?? max.error ??
      (min.value !== null && max.value !== null && min.value > max.value
        ? "The minimum is above the maximum."
        : null);
    lengthError.hidden = error === null;
    lengthError.textContent = error ?? "";
    if (error) return;
    chosenUnit = lengthUnit.value;
    const bounds = {};
    if (min.value !== null) bounds.min = min.value;
    if (max.value !== null) bounds.max = max.value;
    callbacks.onLimitsChange?.(Object.keys(bounds).length > 0 ? { [chosenUnit]: bounds } : {});
  };
  for (const node of [lengthMin, lengthMax]) node.addEventListener("input", applyLength);
  lengthUnit.addEventListener("change", applyLength);
  const syncLength = (limits) => {
    if (!limits) {
      lengthRoot.hidden = true;
      return;
    }
    lengthRoot.hidden = false;
    if (limits.unit) chosenUnit = limits.unit;
    lengthUnit.value = chosenUnit;
    // Keep what is being typed; show the policy's numbers otherwise.
    const show = (input, value) => {
      const current = parseBound(input);
      if (document.activeElement === input && (current.error || current.value === value)) return;
      input.value = value === null ? "" : String(value);
    };
    show(lengthMin, limits.min);
    show(lengthMax, limits.max);
    // The unit's explanation appears once a limit counts in it.
    lengthHint.hidden = !limits.unit;
    lengthHint.textContent = LIMIT_UNIT_CHOICES.find((u) => u.id === chosenUnit)?.hint ?? "";
    lengthOther.hidden = !limits.otherUnits;
    lengthOther.textContent = limits.otherUnits
      ? "The policy also limits other units; changing the length here replaces those limits."
      : "";
  };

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
  const appliedParts = el(
    "dl",
    { className: "itd-applied-parts" },
    appliedRepertoire.row,
    appliedLength.row,
    appliedBom.row,
    appliedEdition.row,
  );
  const copyStringButton = copyButton("Copy string", "copy-policy-string", () => callbacks.onCopyPolicyString?.());
  const copyLinkButton = copyButton("Copy link", "copy-page-link", () => callbacks.onCopyPageLink?.());
  const appliedCommand = el("p", { className: "itd-applied-command", "data-role": "policy-command" });
  const policyStringRoot = el(
    "section",
    {
      className: "itd-part itd-policy-string",
      "data-part": "policy-string",
      "aria-label": "Field policy",
      hidden: true,
    },
    el(
      "div",
      { className: "itd-applied-head" },
      el("p", { className: "itd-eyebrow", textContent: "Field policy" }),
      el(
        "div",
        { className: "itd-copy-row" },
        copyStringButton,
        copyLinkButton,
      ),
    ),
    appliedLabel,
    appliedNote,
    appliedParts,
    policyStringCode,
    appliedCommand,
    el(
      "p",
      { className: "itd-policy-string-note" },
      "The page link keeps it too. Both name the Unicode edition, the character data the policy checks with.",
    ),
  );
  headRoot.append(lengthRoot, headFoot, policyStringRoot);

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
        headFoot.replaceChildren();
        lengthRoot.hidden = true;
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
            className: `itd-seg-btn${!isPackMode && !panel.linkError ? " is-selected" : ""}`,
            "data-role": "repertoire-mode-btn",
            "data-mode": "unrestricted",
            "aria-pressed": String(!isPackMode && !panel.linkError),
            textContent: "Any writing system",
            onClick: () => {
              if (isPackMode || panel.linkError) callbacks.onRepertoireModeChange?.("unrestricted");
            },
          }),
          el("button", {
            type: "button",
            className: `itd-seg-btn${isPackMode && !panel.linkError ? " is-selected" : ""}`,
            "data-role": "repertoire-mode-btn",
            "data-mode": "pack-union",
            "aria-pressed": String(isPackMode && !panel.linkError),
            textContent: "Selected packs",
            onClick: () => {
              if (!isPackMode || panel.linkError) callbacks.onRepertoireModeChange?.("pack-union");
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
        packList.appendChild(
          el("p", {
            className: "itd-pack-note",
            "data-role": "pack-limit-note",
            textContent:
              "A pack allows every letter of its writing system. It does not stop a look-alike inside one system, such as a dotless i (U+0131) in a Latin name.",
          })
        );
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

      const footChildren = [];
      if (panel.canReset && panel.diffSummary) {
        footChildren.push(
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
      headFoot.replaceChildren(...footChildren);
      syncLength(panel.limits);

      const applied = panel.applied;
      // An incomplete selection is no policy: nothing stale is shown and nothing can be copied.
      const incomplete = panel.policyIncomplete;
      policyStringRoot.hidden = !applied && !incomplete;
      policyStringRoot.classList.toggle("is-incomplete", Boolean(incomplete));
      copyStringButton.disabled = !applied;
      copyLinkButton.disabled = !applied;
      appliedLabel.textContent = incomplete ? "No valid policy" : (applied?.label ?? "");
      appliedNote.textContent = incomplete ?? applied?.labelNote ?? "";
      appliedNote.hidden = !incomplete && !applied?.labelNote;
      appliedParts.hidden = !applied;
      policyStringCode.hidden = !applied;
      appliedCommand.hidden = !applied?.command;
      appliedCommand.replaceChildren(
        ...(applied?.command
          ? ["Equivalent command: ", el("code", { className: "itd-policy-code", textContent: applied.command })]
          : []),
      );
      appliedRepertoire.value.textContent = applied?.repertoire ?? "";
      if (Array.isArray(applied?.repertoireWarnings) && applied.repertoireWarnings.length > 0) {
        const warnText = applied.repertoireWarnings.map((w) => w.message).join("; ");
        appliedRepertoire.value.appendChild(
          el("span", {
            className: "itd-repertoire-error",
            "data-role": "repertoire-warnings",
            textContent: ` Warning: ${warnText}`,
          }),
        );
      }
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
