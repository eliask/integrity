/**
 * Integrity text-policy debugger — Increment A coordinator & region renderers.
 *
 * Pure vanilla ES module using the existing WASM Protocol 0.1 worker pipeline.
 * All visible state derives monotonically from the state reducer in `state.mjs`,
 * keeping the continuous source text node stable across updates.
 */

import { createSpecimen } from "../shared/specimen.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { deriveBudgetPolicyForSpecimen } from "./budget.mjs";
import { EvaluationController } from "./evaluation.mjs";
import { PolicyComposerController } from "./policy.mjs";
import {
  createInitialState,
  deriveFirstScreenViewModel,
  reduce,
} from "./state.mjs";

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: true });

export const DEFAULT_INCREMENT_A_EXAMPLE = Object.freeze({
  id: "zwsp-inside-word",
  title: "Example: Zero-width space inside a word",
  text: "note\u200Bbook",
});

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
    } else if (key.startsWith("aria-")) {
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

export class DebuggerApp {
  constructor(options = {}) {
    this.client = new DebuggerWorkerClient({
      workerUrl: options.workerUrl ?? new URL("./worker.mjs", import.meta.url).href,
      workerFactory: options.workerFactory,
      watchdogTimeoutMs: options.watchdogTimeoutMs ?? 10000,
    });
    this.evalController = new EvaluationController(this.client);
    this.policyComposer = null;
    this.capabilities = null;
    this.buildMeta = options.buildMeta ?? null;

    this.state = createInitialState();
    this.latestVm = deriveFirstScreenViewModel(this.state);
    this.sourceTextNode = null;
    this.mountedSourceKey = null;
    this.resizeObserver = null;
    this.copiedTimer = null;

    this.dom = this.#bindDom();
    this.#bindResizeObservers();
  }

  #bindDom() {
    const req = (id) => document.getElementById(id);
    return {
      exampleLabel: req("example-label"),
      textStage: req("text-stage"),
      sourceText: req("source-text"),
      markerOverlay: req("marker-overlay"),
      markedList: req("marked-list"),
      characterDetail: req("character-detail"),
      regionResult: req("region-result"),
      policyHeadBody: req("policy-head-body"),
      policyRulesBody: req("policy-rules-body"),
      regionFooter: req("region-footer"),
    };
  }

  #bindResizeObservers() {
    if (typeof ResizeObserver === "function" && this.dom.textStage) {
      this.resizeObserver = new ResizeObserver(() => {
        this.#renderOverlayMarkers(this.latestVm);
      });
      this.resizeObserver.observe(this.dom.textStage);
    }
    if (typeof window !== "undefined") {
      this.#onWindowResize = () => this.#renderOverlayMarkers(this.latestVm);
      window.addEventListener("resize", this.#onWindowResize);
    }
    if (typeof document !== "undefined" && document.fonts?.ready) {
      document.fonts.ready.then(() => {
        if (!this.#disposed) {
          this.#renderOverlayMarkers(this.latestVm);
        }
      });
    }
  }

  #onWindowResize = null;
  #disposed = false;

  #dispatch(action) {
    this.state = reduce(this.state, action);
    this.latestVm = deriveFirstScreenViewModel(this.state);
    this.#renderAll(this.latestVm);
  }

  async init() {
    if (!this.buildMeta && typeof fetch === "function") {
      try {
        const resp = await fetch("./build-meta.json", { cache: "no-store" });
        if (resp.ok) {
          this.buildMeta = await resp.json();
        }
      } catch {
        this.buildMeta = null;
      }
    }

    const cap = await this.client.runPrimary({ op: "capabilities" });
    if (cap.host.kind !== "finished" || cap.response?.status !== "ok") {
      this.#dispatch({
        type: "EVAL_FAILED",
        evalSeq: this.state.evalSeq,
        message: "The text checker failed to start in this browser.",
      });
      return;
    }

    this.capabilities = cap.response.operation.capabilities;
    this.#dispatch({
      type: "BOOTSTRAP_READY",
      editionId: this.capabilities.provider?.edition?.id ?? null,
    });

    this.policyComposer = new PolicyComposerController(this.capabilities.catalogue);
    this.policyComposer.selectNamedFieldPreset("prose@1", {
      repertoire: { mode: "unrestricted" },
      rules: {},
      limits: {},
    });
    const compiled = await this.policyComposer.compile({ client: this.client });
    if (!compiled?.compiled || !this.policyComposer.lastCompiledPolicy) {
      this.#dispatch({
        type: "EVAL_FAILED",
        evalSeq: this.state.evalSeq,
        message: "Could not prepare the default field policy.",
      });
      return;
    }

    await this.#evaluateExample(DEFAULT_INCREMENT_A_EXAMPLE);
  }

  async #evaluateExample(example) {
    const bytes = utf8Encoder.encode(example.text);
    const specimen = createSpecimen({
      id: example.id,
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "preset",
      data: bytes,
    });
    const policy = this.policyComposer.lastCompiledPolicy;
    const evalSeq = this.state.evalSeq + 1;

    this.#dispatch({
      type: "EVAL_STARTED",
      evalSeq,
      example,
      specimen,
      sourceText: example.text,
      policy,
    });

    const coreBudget = deriveBudgetPolicyForSpecimen(specimen).recommendedBudget;
    const settled = await this.evalController.evaluate({
      specimen,
      interpretation: specimen.defaultInterpretation,
      policy,
      provider: this.capabilities.provider,
      trigger: "manual",
      coreBudget,
    });

    const evaluationVm = settled.viewModel;
    let acceptedText = null;
    if (evaluationVm?.verdictKind === "pass" && evaluationVm.acceptedOutput?.value) {
      acceptedText = await this.#readAcceptedText(settled, evaluationVm);
    }

    const anatomyFrame = await this.#fetchAnatomyFrame(specimen);

    this.#dispatch({
      type: "EVAL_SETTLED",
      evalSeq,
      policy,
      evaluationVm,
      anatomyFrame,
      acceptedText,
    });
  }

  async #readAcceptedText(settled, evaluationVm) {
    const val = evaluationVm.acceptedOutput.value;
    const residentId = val.content?.chunks?.[0]?.buffer?.id ?? null;
    let outBytes =
      settled.outboundBuffers?.find((b) => b.id === residentId)?.bytes ?? null;

    if (!outBytes && evaluationVm.bindings?.runId) {
      const len = val.available_ranges?.[0]?.end ?? 0;
      const rv = await this.client.runSecondary({
        op: "read-value",
        run: {
          run: evaluationVm.bindings.runId,
          worker_epoch: evaluationVm.bindings.workerEpoch,
        },
        value: val.id,
        range: {
          value: val.id,
          space: val.primary_space,
          start: 0,
          end: len,
        },
        query: "q-accepted-text",
        budget: {
          work: "65536",
          retained_bytes: "262144",
          serialized_bytes: "262144",
          events: 0,
          page_items: 16,
        },
      });
      if (rv.host.kind === "finished" && rv.outboundBuffers?.length > 0) {
        outBytes = rv.outboundBuffers[0].bytes;
      }
    }

    if (!outBytes) return null;
    return utf8Decoder.decode(outBytes);
  }

  async #fetchAnatomyFrame(specimen) {
    const settled = await this.client.runSecondary({
      op: "inspect-range",
      key: {
        run: `anat-${this.client.workerEpoch}-${this.state.evalSeq}`,
        worker_epoch: this.client.workerEpoch,
        specimen: { id: specimen.id, revision: specimen.revision },
        interpretation: specimen.defaultInterpretation,
        provider: this.capabilities.provider,
        analysis_options: {},
      },
      range: {
        value: `val-${specimen.id}-r${specimen.revision}-orig`,
        space: `space-${specimen.id}-r${specimen.revision}-orig`,
        start: 0,
        end: specimen.length,
      },
      query: `q-anat-${this.state.evalSeq}`,
      lenses: ["anatomy", "grapheme", "nfc"],
      budget: {
        work: "262144",
        retained_bytes: "1048576",
        serialized_bytes: "262144",
        events: 0,
        page_items: 64,
      },
    });
    if (settled.host.kind === "finished" && settled.response?.status === "ok") {
      return settled.response.operation.frame;
    }
    return null;
  }

  #renderAll(vm) {
    if (this.dom.exampleLabel) {
      this.dom.exampleLabel.textContent = vm.exampleTitle || "Inspected text";
    }
    this.#renderSourceText(vm);
    this.#renderOverlayMarkers(vm);
    this.#renderMarkedList(vm);
    this.#renderCharacterDetail(vm);
    this.#renderResultRegion(vm);
    this.#renderPolicyRegions(vm);
    this.#renderFooter(vm);
  }

  #renderSourceText(vm) {
    if (!this.dom.sourceText) return;
    if (this.mountedSourceKey !== vm.sourceKey || !this.sourceTextNode) {
      const node = document.createTextNode(vm.sourceText);
      this.dom.sourceText.replaceChildren(node);
      this.sourceTextNode = node;
      this.mountedSourceKey = vm.sourceKey;
    }
  }

  #renderOverlayMarkers(vm) {
    const overlay = this.dom.markerOverlay;
    const stage = this.dom.textStage;
    if (!overlay || !stage) return;

    if (!vm.markers.length || !this.sourceTextNode || typeof document.createRange !== "function") {
      overlay.replaceChildren();
      return;
    }

    const stageRect = stage.getBoundingClientRect();
    const lineRect = this.dom.sourceText.getBoundingClientRect();
    if (stageRect.width <= 0 || lineRect.width <= 0) {
      overlay.replaceChildren();
      return;
    }

    const fragmentNodes = [];
    for (const marker of vm.markers) {
      const pos = this.#measureMarkerPosition(marker, stageRect, lineRect);
      if (!pos) continue;

      const isSelected = vm.selectedMarker?.id === marker.id;
      const pinLine = el("span", { className: "marker-pin-line" });
      pinLine.style.left = `${Math.round(pos.pinX)}px`;
      pinLine.style.top = `${Math.round(pos.pinTop)}px`;
      pinLine.style.height = `${Math.round(pos.pinHeight)}px`;

      const caret = el("span", { className: "marker-caret" });
      caret.style.left = `${Math.round(pos.pinX)}px`;
      caret.style.top = `${Math.round(pos.caretTop)}px`;

      const pill = el("button", {
        type: "button",
        className: "text-marker",
        textContent: marker.label,
        "aria-label": `${marker.label} (${marker.codePointHex})`,
        "aria-expanded": String(isSelected),
        onClick: () => this.#dispatch({ type: "SELECT_MARKER", markerId: marker.id }),
      });
      pill.style.left = "0px";
      pill.style.top = `${Math.round(pos.pillTop)}px`;

      fragmentNodes.push({ pinLine, caret, pill, pinX: pos.pinX });
    }

    overlay.replaceChildren(...fragmentNodes.flatMap((n) => [n.pinLine, n.caret, n.pill]));

    for (const item of fragmentNodes) {
      const pillWidth = item.pill.getBoundingClientRect().width;
      const desired = item.pinX - pillWidth / 2;
      const maxLeft = Math.max(8, stageRect.width - pillWidth - 8);
      const clamped = Math.max(8, Math.min(desired, maxLeft));
      item.pill.style.left = `${Math.round(clamped)}px`;
    }
  }

  #measureMarkerPosition(marker, stageRect, lineRect) {
    const textLen = this.sourceTextNode.textContent.length;
    const start = Math.max(0, Math.min(marker.utf16Start, textLen));
    const end = Math.max(start, Math.min(marker.utf16End, textLen));

    const range = document.createRange();
    range.setStart(this.sourceTextNode, start);
    range.setEnd(this.sourceTextNode, end);
    const rect = range.getBoundingClientRect();

    let pinX = null;
    let glyphTop = lineRect.top;
    let glyphBottom = lineRect.bottom;

    if (rect.height > 0 && rect.left > 0) {
      pinX = (rect.left + rect.right) / 2 - stageRect.left;
      glyphTop = rect.top;
      glyphBottom = rect.bottom;
    } else if (start > 0) {
      const beforeRange = document.createRange();
      beforeRange.setStart(this.sourceTextNode, Math.max(0, start - 1));
      beforeRange.setEnd(this.sourceTextNode, start);
      const beforeRect = beforeRange.getBoundingClientRect();
      if (beforeRect.height > 0) {
        pinX = beforeRect.right - stageRect.left;
        glyphTop = beforeRect.top;
        glyphBottom = beforeRect.bottom;
      }
    }

    if (pinX === null) {
      pinX = lineRect.left - stageRect.left;
    }

    const pinTop = Math.max(6, glyphTop - stageRect.top);
    const bottomLocal = glyphBottom - stageRect.top;
    const caretTop = bottomLocal + 4;
    const pinHeight = Math.max(16, caretTop - pinTop);
    const pillTop = caretTop + 6;
    return { pinX, pinTop, pinHeight, caretTop, pillTop };
  }

  #renderMarkedList(vm) {
    const container = this.dom.markedList;
    if (!container) return;

    if (vm.phase === "loading" || vm.phase === "checking") {
      container.replaceChildren(
        el("span", { className: "marked-list-label", textContent: "Checking text…" }),
      );
      return;
    }

    if (vm.markers.length === 0) {
      container.replaceChildren(
        el("span", { className: "marked-list-label", textContent: "No marked characters" }),
      );
      return;
    }

    const items = [el("span", { className: "marked-list-label", textContent: "Marked in text:" })];
    for (const marker of vm.markers) {
      const isSelected = vm.selectedMarker?.id === marker.id;
      items.push(
        el(
          "button",
          {
            type: "button",
            className: "marked-item-btn",
            "aria-expanded": String(isSelected),
            onClick: () => this.#dispatch({ type: "SELECT_MARKER", markerId: marker.id }),
          },
          el("span", { className: "code-chip", textContent: marker.token }),
          marker.label,
        ),
      );
    }
    container.replaceChildren(...items);
  }

  #renderCharacterDetail(vm) {
    const box = this.dom.characterDetail;
    if (!box) return;

    const sel = vm.selectedMarker;
    if (!sel) {
      box.hidden = true;
      box.replaceChildren();
      return;
    }

    const cells = sel.neighbors.map((n) =>
      el(
        "div",
        { className: `neighbor-cell ${n.role === "target" ? "is-target" : ""}` },
        el(
          "div",
          { className: "neighbor-glyph" },
          n.isInvisible ? el("span", { className: "code-chip", textContent: n.glyphOrToken }) : n.glyphOrToken,
        ),
        el("div", { className: "neighbor-cp", textContent: n.codePointHex }),
        el("div", { className: "neighbor-bytes", textContent: `UTF-8 ${n.utf8Hex}` }),
      ),
    );

    box.hidden = false;
    box.replaceChildren(
      el(
        "div",
        { className: "detail-header" },
        el("h3", { className: "detail-title", textContent: sel.label }),
        el("span", { className: "detail-codepoint", textContent: sel.codePointHex }),
      ),
      sel.gloss ? el("p", { className: "detail-gloss", textContent: sel.gloss }) : null,
      el("div", { className: "neighbor-strip" }, ...cells),
      el("p", {
        className: "rule-desc",
        textContent: `${sel.contextSentence} Removed by ${sel.ruleTitle}.`,
      }),
    );
  }

  #renderResultRegion(vm) {
    const container = this.dom.regionResult;
    if (!container) return;

    const dec = vm.decision;
    const pillClass = dec.kind === "pass" ? "verdict-pill is-pass" : "verdict-pill is-checking";
    const children = [
      el(
        "div",
        { className: "result-header" },
        el("span", { className: pillClass, textContent: dec.heading }),
      ),
      el("p", { className: "result-summary", textContent: dec.summary }),
    ];

    if (dec.showStoredPreview) {
      const beforeNode = el("div", { className: "diff-value" });
      for (const seg of dec.beforeSegments) {
        if (seg.kind === "token") {
          beforeNode.appendChild(
            el("span", { className: "code-chip", textContent: seg.token }),
          );
        } else {
          beforeNode.appendChild(document.createTextNode(seg.text));
        }
      }

      const copyBtn = el("button", {
        type: "button",
        id: "btn-copy-accepted",
        className: "btn-secondary",
        textContent: vm.copiedFeedback ? "Copied" : "Copy accepted text",
        onClick: () => this.#copyAcceptedText(dec.afterText),
      });

      children.push(
        el(
          "div",
          { className: "diff-grid" },
          el("span", { className: "diff-label", textContent: "Before" }),
          beforeNode,
          el("span", { className: "diff-label", textContent: "Stored text" }),
          el(
            "div",
            { className: "diff-after-row" },
            el("span", { className: "diff-value", id: "stored-text-value", textContent: dec.afterText }),
            dec.canCopyAccepted ? copyBtn : null,
          ),
        ),
      );
    }

    container.replaceChildren(...children);
  }

  #renderPolicyRegions(vm) {
    if (this.dom.policyHeadBody) {
      this.dom.policyHeadBody.replaceChildren(
        el("p", { className: "field-name", textContent: vm.policyPanel.fieldName }),
        el("p", { className: "field-summary", textContent: vm.policyPanel.fieldSummary }),
      );
    }

    if (this.dom.policyRulesBody) {
      if (vm.policyPanel.affectedRules.length === 0) {
        this.dom.policyRulesBody.replaceChildren(
          el("p", {
            className: "rule-desc",
            textContent: vm.phase === "ready" ? "No rule modified this text." : "Checking active rules…",
          }),
        );
      } else {
        const rows = vm.policyPanel.affectedRules.map((rule) =>
          el(
            "article",
            { className: "rule-row" },
            el(
              "div",
              { className: "rule-row-head" },
              el("h2", { className: "rule-title", textContent: rule.title }),
              el("span", {
                className: "rule-action-label",
                textContent: `Action: ${rule.actionWord.toLowerCase()}`,
              }),
            ),
            el("p", { className: "rule-desc", textContent: rule.description }),
            el("p", { className: "rule-effect", textContent: rule.effectLine }),
          ),
        );
        this.dom.policyRulesBody.replaceChildren(...rows);
      }
    }
  }

  #renderFooter(vm) {
    if (this.dom.regionFooter) {
      this.dom.regionFooter.textContent = vm.aboutLine;
    }
  }

  async #copyAcceptedText(text) {
    if (!text) return;
    try {
      if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
      }
      this.#dispatch({ type: "SET_COPIED", copied: true });
      if (this.copiedTimer) clearTimeout(this.copiedTimer);
      this.copiedTimer = setTimeout(() => {
        if (!this.#disposed) {
          this.#dispatch({ type: "SET_COPIED", copied: false });
        }
      }, 2000);
    } catch {
      this.#dispatch({ type: "SET_COPIED", copied: false });
    }
  }

  dispose() {
    this.#disposed = true;
    if (this.copiedTimer) clearTimeout(this.copiedTimer);
    if (this.resizeObserver) this.resizeObserver.disconnect();
    if (typeof window !== "undefined" && this.#onWindowResize) {
      window.removeEventListener("resize", this.#onWindowResize);
    }
    this.client.dispose();
  }
}

if (typeof document !== "undefined" && !globalThis.__INTEGRITY_DISABLE_AUTOBOOT__) {
  const app = new DebuggerApp();
  app.init();
}
