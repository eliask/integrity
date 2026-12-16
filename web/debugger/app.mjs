/**
 * Integrity text-policy debugger — Increment C host shell & re-exported parts.
 *
 * Mounts container-scoped UI parts over a shared engine client. Also exports the
 * embeddable part constructors so other pages can mount independent instances.
 */

import {
  CURATED_EXAMPLES,
  INCREMENT_B_EXAMPLES,
  createDebuggerSession,
  disposeSharedEngineClient,
  getSharedEngineClient,
} from "./parts/engine-session.mjs";
import { createCharacterDetailView } from "./parts/character-detail-view.mjs";
import { createDecisionView } from "./parts/decision-view.mjs";
import { createMarkedTextView } from "./parts/marked-text-view.mjs";
import { createPolicyPanelView } from "./parts/policy-panel-view.mjs";

export {
  CURATED_EXAMPLES,
  INCREMENT_B_EXAMPLES,
  createCharacterDetailView,
  createDebuggerSession,
  createDecisionView,
  createMarkedTextView,
  createPolicyPanelView,
  disposeSharedEngineClient,
  getSharedEngineClient,
};

export function mountDebuggerPage(rootEl, options = {}) {
  if (!rootEl) {
    throw new Error("mountDebuggerPage requires a host root element");
  }
  const slot = (name) => rootEl.querySelector(`[data-slot="${name}"]`);

  const client = options.client ?? getSharedEngineClient(options);
  let copiedTimer = null;
  let disposed = false;

  const session = createDebuggerSession({
    client,
    sessionId: options.sessionId,
    baseFieldId: options.baseFieldId ?? "prose@1",
    initialExampleId: options.initialExampleId ?? CURATED_EXAMPLES[0].id,
    initialText: options.initialText,
    initialRuleOverrides: options.initialRuleOverrides,
    coreBudgetOverride: options.coreBudgetOverride,
    buildMeta: options.buildMeta,
  });

  const markedText = createMarkedTextView(slot("marked-text"), {
    editable: options.editable !== false,
    showControls: options.showControls !== false,
    examples: CURATED_EXAMPLES,
    onSelectExample: (id) => {
      void session.selectExample(id);
    },
    onSelectCustom: () => {
      const ta = markedText.getTextInput();
      if (ta) {
        ta.value = "";
      }
      void session.setTypedText("");
      if (typeof requestAnimationFrame === "function") {
        requestAnimationFrame(() => markedText.getTextInput()?.focus());
      }
    },
    onInputText: (text) => {
      void session.setTypedText(text);
    },
    onInterceptedPaste: (payload) => {
      void session.applyInterceptedPaste(payload);
    },
    onOpenFile: (file) => {
      void session.loadFile(file);
    },
    onSelectMarker: (markerId, opts) => {
      session.selectMarker(markerId, opts);
    },
    onSetActiveLine: (lineIndex, preserveSelection) => {
      session.setActiveLine(lineIndex, preserveSelection);
    },
    onClearSelection: () => {
      session.clearSelection();
    },
    onWindowChange: (windowStart) => {
      void session.setDisplayWindow(windowStart);
    },
  });

  const characterDetail = createCharacterDetailView(slot("character-detail"), {
    onSelectMarker: (markerId, opts) => {
      session.selectMarker(markerId, opts);
    },
    onClose: () => {
      session.clearSelection();
    },
  });

  const decision = createDecisionView(slot("decision"), {
    onJumpToRefusal: (loc) => {
      session.selectMarker(loc.markerId, {
        forceSelect: true,
        lineIndex: loc.lineIndex,
      });
    },
    onCopyAccepted: async (text) => {
      if (!text) return;
      try {
        if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
          await navigator.clipboard.writeText(text);
        }
        session.setCopied(true);
        if (copiedTimer) clearTimeout(copiedTimer);
        copiedTimer = setTimeout(() => {
          if (!disposed) session.setCopied(false);
        }, 2000);
      } catch {
        session.setCopied(false);
      }
    },
  });

  const policyPanel = createPolicyPanelView(
    {
      headContainer: slot("policy-head"),
      rulesContainer: slot("policy-rules"),
    },
    {
      onFieldChange: (fieldId) => {
        void session.selectFieldProfile(fieldId);
      },
      onRepertoireModeChange: (mode) => {
        void session.setRepertoireMode(mode);
      },
      onTogglePack: (packId, checked) => {
        void session.togglePack(packId, checked);
      },
      onRuleActionChange: (ruleId, nextAction) => {
        void session.setRuleAction(ruleId, nextAction);
      },
      onResetPolicy: () => {
        void session.resetPolicy();
      },
    },
  );
  // The full rule list spans the page below both columns. A host without this
  // slot keeps it inside the "Other rules" disclosure.
  slot("other-rules")?.replaceChildren(policyPanel.otherRulesElement);

  const footerSlot = slot("footer");

  const renderVm = (vm) => {
    markedText.update(vm);
    characterDetail.update(vm);
    decision.update(vm);
    policyPanel.update(vm);
    if (footerSlot) {
      footerSlot.textContent = vm.aboutLine;
    }
  };

  const unsubscribe = session.subscribe(renderVm);
  renderVm(session.getViewModel());

  return {
    session,
    parts: { markedText, characterDetail, decision, policyPanel },
    init: () => session.init(),
    dispose() {
      disposed = true;
      if (copiedTimer) clearTimeout(copiedTimer);
      unsubscribe();
      markedText.destroy();
      characterDetail.destroy();
      decision.destroy();
      policyPanel.destroy();
      session.dispose();
    },
  };
}

if (typeof document !== "undefined" && !globalThis.__INTEGRITY_DISABLE_AUTOBOOT__) {
  const rootEl = document.querySelector("[data-debugger-root]");
  if (rootEl) {
    const app = mountDebuggerPage(rootEl);
    void app.init();
  }
}
