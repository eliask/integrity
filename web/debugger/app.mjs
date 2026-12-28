/**
 * text-policy debugger — Increment C host shell & re-exported parts.
 *
 * Mounts container-scoped UI parts over a shared engine client. Also exports the
 * embeddable part constructors so other pages can mount independent instances.
 */

import {
  CURATED_EXAMPLES,
  createDebuggerSession,
  getSharedEngineClient,
} from "./parts/engine-session.mjs";
import { createCleaningView } from "./parts/cleaning-view.mjs";
import { createCharacterDetailView } from "./parts/character-detail-view.mjs";
import { createDecisionView } from "./parts/decision-view.mjs";
import { createMarkedTextView } from "./parts/marked-text-view.mjs";
import { createPolicyPanelView } from "./parts/policy-panel-view.mjs";
import { createReviewView } from "./parts/review-view.mjs";

export {
  CURATED_EXAMPLES,
  createCharacterDetailView,
  createCleaningView,
  createDebuggerSession,
  createDecisionView,
  createMarkedTextView,
  createPolicyPanelView,
  createReviewView,
  getSharedEngineClient,
};

/** How long a copy button says it copied, and how long it says the browser refused. */
const COPIED_MS = 2000;
const COPY_FAILED_MS = 8000;

/** Puts text on the clipboard; whether it got there. */
async function writeClipboard(text) {
  try {
    if (typeof navigator === "undefined" || !navigator.clipboard?.writeText) return false;
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

export function mountDebuggerPage(rootEl, options = {}) {
  if (!rootEl) {
    throw new Error("mountDebuggerPage requires a host root element");
  }
  const slot = (name) => rootEl.querySelector(`[data-slot="${name}"]`);

  const client = options.client ?? getSharedEngineClient(options);
  let copiedTimer = null;
  let cleanCopiedTimer = null;
  let disposed = false;

  const session = createDebuggerSession({
    client,
    sessionId: options.sessionId,
    baseFieldId: options.baseFieldId,
    initialExampleId: options.initialExampleId,
    initialText: options.initialText,
    initialRuleOverrides: options.initialRuleOverrides,
    initialPolicyString: options.initialPolicyString,
    initialFragment: options.initialFragment,
    coreOptionsOverride: options.coreOptionsOverride,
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
    onFileEncoding: (encoding) => {
      void session.setFileEncoding(encoding);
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

  // A host page without the slot shows no inspection region.
  const reviewSlot = slot("review");
  const review = reviewSlot
    ? createReviewView(reviewSlot, {
        onSelectMarker: (markerId, opts) => {
          session.selectMarker(markerId, opts);
        },
      })
    : null;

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
    onSelectViolation: (item) => {
      session.selectViolation(item.index, {
        markerId: item.markerId,
        lineIndex: item.lineIndex ?? undefined,
      });
    },
    onCopyAccepted: async (text) => {
      if (!text) return;
      const copied = await writeClipboard(text);
      session.setCopied(copied ? true : "failed");
      if (copiedTimer) clearTimeout(copiedTimer);
      copiedTimer = setTimeout(() => {
        if (!disposed) session.setCopied(false);
      }, copied ? COPIED_MS : COPY_FAILED_MS);
    },
  });

  // A host page without the slot offers no cleaning.
  const cleaningSlot = slot("cleaning");
  const cleaning = cleaningSlot
    ? createCleaningView(cleaningSlot, {
        onToggleStep: (stepId, checked) => {
          void session.setCleanStep(stepId, checked);
        },
        onSelectMarker: (markerId, opts) => {
          session.selectMarker(markerId, opts);
        },
        onCopy: async (text) => {
          const copied = await writeClipboard(text);
          session.setCleanCopied(copied ? true : "failed");
          if (cleanCopiedTimer) clearTimeout(cleanCopiedTimer);
          cleanCopiedTimer = setTimeout(() => {
            if (!disposed) session.setCleanCopied(false);
          }, copied ? COPIED_MS : COPY_FAILED_MS);
        },
      })
    : null;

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
      onLimitsChange: (limits) => {
        void session.setLimits(limits);
      },
      onCopyPolicyString: () => {
        const pinned = session.getViewModel().policyPanel?.policyString;
        return pinned ? writeClipboard(pinned) : false;
      },
      // The link names the policy only, never the text.
      onCopyPageLink: () => {
        const pinned = session.getViewModel().policyPanel?.policyString;
        return pinned ? writeClipboard(`${location.href.split("#")[0]}#${pinned}`) : false;
      },
    },
  );
  // The full rule list spans the page below both columns. A host without this
  // slot keeps it inside the "Other rules" disclosure.
  slot("other-rules")?.replaceChildren(policyPanel.otherRulesElement);
  slot("policy-string")?.replaceChildren(policyPanel.policyStringElement);

  const footerSlot = slot("footer");

  const renderVm = (vm) => {
    markedText.update(vm);
    review?.update(vm);
    characterDetail.update(vm);
    decision.update(vm);
    cleaning?.update(vm);
    policyPanel.update(vm);
    if (footerSlot) {
      footerSlot.textContent = vm.aboutLine;
    }
  };

  const unsubscribe = session.subscribe(renderVm);
  renderVm(session.getViewModel());
  // The first action on a fresh page is a paste, so the editor has the focus.
  if (options.editable !== false) markedText.getTextInput()?.focus({ preventScroll: true });
  // The policy controls come before the editor in tab order; the skip link passes them. It is a
  // button, since a #-link would replace the policy the page link names.
  rootEl.querySelector("[data-skip-to-text]")?.addEventListener("click", () => markedText.getTextInput()?.focus());

  return {
    session,
    parts: { markedText, review, characterDetail, decision, cleaning, policyPanel },
    init: () => session.init(),
    dispose() {
      disposed = true;
      if (copiedTimer) clearTimeout(copiedTimer);
      if (cleanCopiedTimer) clearTimeout(cleanCopiedTimer);
      unsubscribe();
      markedText.destroy();
      review?.destroy();
      characterDetail.destroy();
      decision.destroy();
      cleaning?.destroy();
      policyPanel.destroy();
      session.dispose();
    },
  };
}

/**
 * The policy string in the page's URL fragment: the raw text after `#`, without form or
 * percent decoding, which would turn `+` into a space. Empty when the link names no policy.
 */
function readPolicyFragment() {
  return location.hash.slice(1);
}

/**
 * Keeps the page link naming the applied policy. Each new pinned string replaces the
 * fragment in place; a refused link stays in the address bar until the policy changes.
 * Editing the fragment applies the policy it names.
 */
function bindPolicyFragment(session) {
  let shown = null;
  // Until the page has read its link, a link it has not applied yet must stay in the address bar.
  let linkRead = false;
  const sync = ({ force = false } = {}) => {
    const src = session.getState().inputSource;
    const panel = session.getViewModel().policyPanel;
    const caseMatches =
      src?.kind === "case" &&
      typeof src.id === "string" &&
      (src.expectedPolicyPinned
        ? panel?.fieldActive && panel?.policyString === src.expectedPolicyPinned
        : !panel?.fieldActive && !panel?.linkError);
    const unknownCase = src?.kind === "unknown-case" && typeof src.id === "string";

    if (caseMatches) {
      const target = `case=${src.id}`;
      const key = `case:${src.id}`;
      if (key === shown && !force) return;
      shown = key;
      if (readPolicyFragment() !== target) {
        history.replaceState(history.state, "", `#${target}`);
      }
      return;
    }
    if (unknownCase) {
      const key = `unknown-case:${src.id}`;
      if (key === shown && !force) return;
      shown = key;
      return;
    }

    // With no field policy chosen the link names none, so the address is the page's own.
    const pinned = panel?.fieldActive ? (panel.policyString ?? null) : null;
    // A refusal that clears, as Reset does, changes what the link should hold too.
    const key = pinned ?? (panel?.linkError ? "refused" : "none");
    if (key === shown && !force) return;
    shown = key;
    if (pinned && readPolicyFragment() !== pinned) {
      history.replaceState(history.state, "", `#${pinned}`);
    } else if (!pinned && linkRead && !panel?.linkError && readPolicyFragment() !== "") {
      history.replaceState(history.state, "", `${location.pathname}${location.search}`);
    }
  };
  session.subscribe(() => sync());
  window.addEventListener("hashchange", async () => {
    const raw = readPolicyFragment();
    if (raw === shown || (raw.startsWith("case=") && `case:${raw.slice(5)}` === shown)) return;
    await session.applyFragment(raw);
    sync({ force: true });
  });
  return {
    /** The page has applied, or refused, the link it opened with. */
    linkRead() {
      linkRead = true;
      sync({ force: true });
    },
  };
}

if (typeof document !== "undefined" && !globalThis.__INTEGRITY_DISABLE_AUTOBOOT__) {
  const rootEl = document.querySelector("[data-debugger-root]");
  if (rootEl) {
    const app = mountDebuggerPage(rootEl, { initialFragment: readPolicyFragment() });
    const fragment = bindPolicyFragment(app.session);
    void app.init().then(() => fragment.linkRead());
  }
}
