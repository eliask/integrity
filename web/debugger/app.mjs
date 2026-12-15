/**
 * Integrity text-policy debugger — Increment B coordinator & region renderers.
 *
 * Pure vanilla ES module over the existing WASM Protocol 0.1 worker pipeline.
 * Supports four curated examples (ZWSP repair, F01 RLO bidi override, hidden
 * Ctrl+C control, and multi-line dense paste), live single-rule toggles,
 * real secondary alternative probes on refusals, non-overlapping overlay pins,
 * and grouped repeat selection while holding Increment C input editing.
 */

import { createSpecimen, parseRawHex } from "../shared/specimen.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { deriveBudgetPolicyForSpecimen } from "./budget.mjs";
import { EvaluationController, deriveEvaluationViewModel } from "./evaluation.mjs";
import { PolicyComposerController } from "./policy.mjs";
import {
  createInitialState,
  deriveFirstScreenViewModel,
  reduce,
} from "./state.mjs";

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: true });

export const INCREMENT_B_EXAMPLES = Object.freeze([
  Object.freeze({
    id: "zwsp-inside-word",
    title: "Zero-width space inside a word",
    text: "note\u200Bbook",
    bytes: utf8Encoder.encode("note\u200Bbook"),
  }),
  Object.freeze({
    id: "bidi-override-filename",
    title: "Filename with reversed display order",
    text: "\u202Etxt.exe",
    bytes: parseRawHex("e280ae7478742e657865").bytes,
  }),
  Object.freeze({
    id: "hidden-control-copied",
    title: "Hidden control in copied text",
    text: "Report 2026\u0003 final",
    bytes: utf8Encoder.encode("Report 2026\u0003 final"),
  }),
  Object.freeze({
    id: "dense-pasted-excerpt",
    title: "Pasted excerpt with several hidden characters",
    text: [
      "Pasted notes\u00A0from a draft:",
      "Check note\u200Bbook and hand\u00ADbook entries.",
      "Adjacent marks sit in pass\u200B\u2060word, plus key\u200Bword.",
      "Page\u00A04 file: \u202Etxt.exe",
    ].join("\n"),
    bytes: utf8Encoder.encode(
      [
        "Pasted notes\u00A0from a draft:",
        "Check note\u200Bbook and hand\u00ADbook entries.",
        "Adjacent marks sit in pass\u200B\u2060word, plus key\u200Bword.",
        "Page\u00A04 file: \u202Etxt.exe",
      ].join("\n"),
    ),
  }),
]);

const REPORT_OPTIONS_INC_B = Object.freeze({
  counts: true,
  findings: 64,
  observations: 256,
  refused_candidate: true,
  edit_map: true,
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

function layoutNonOverlappingPins(measuredItems, stageWidth) {
  const MIN_PIN_GAP = 18;
  const EDGE_PAD = 10;
  const maxX = Math.max(EDGE_PAD, stageWidth - EDGE_PAD);

  // Bucket into visual lines by glyphTop (14px tolerance covers slight metric diffs)
  const sorted = [...measuredItems].sort(
    (a, b) => a.glyphTop - b.glyphTop || a.rawPinX - b.rawPinX || a.marker.utf16Start - b.marker.utf16Start,
  );
  const lines = [];
  for (const item of sorted) {
    const curLine = lines[lines.length - 1];
    if (!curLine || Math.abs(item.glyphTop - curLine[0].glyphTop) > 14) {
      lines.push([item]);
    } else {
      curLine.push(item);
    }
  }

  for (const lineItems of lines) {
    lineItems.sort((a, b) => a.rawPinX - b.rawPinX || a.marker.utf16Start - b.marker.utf16Start);
    // Group overlapping neighbors and fan centers symmetrically around mean X
    const clusters = [];
    for (const item of lineItems) {
      const prevCluster = clusters[clusters.length - 1];
      if (!prevCluster) {
        clusters.push([item]);
        continue;
      }
      const prevLast = prevCluster[prevCluster.length - 1];
      const expectedSpan = (prevCluster.length) * MIN_PIN_GAP;
      if (item.rawPinX - prevLast.rawPinX < MIN_PIN_GAP || item.rawPinX - prevCluster[0].rawPinX < expectedSpan) {
        prevCluster.push(item);
      } else {
        clusters.push([item]);
      }
    }

    for (const cluster of clusters) {
      const mean = cluster.reduce((sum, it) => sum + it.rawPinX, 0) / cluster.length;
      const halfSpan = ((cluster.length - 1) * MIN_PIN_GAP) / 2;
      let startX = Math.max(EDGE_PAD, Math.min(mean - halfSpan, maxX - (cluster.length - 1) * MIN_PIN_GAP));
      for (let i = 0; i < cluster.length; i += 1) {
        cluster[i].displayX = Math.max(EDGE_PAD, Math.min(startX + i * MIN_PIN_GAP, maxX));
      }
    }

    // Forward & backward monotonic separation pass so neighboring clusters never collide
    for (let i = 1; i < lineItems.length; i += 1) {
      if (lineItems[i].displayX - lineItems[i - 1].displayX < MIN_PIN_GAP) {
        lineItems[i].displayX = Math.min(maxX, lineItems[i - 1].displayX + MIN_PIN_GAP);
      }
    }
    for (let i = lineItems.length - 2; i >= 0; i -= 1) {
      if (lineItems[i + 1].displayX - lineItems[i].displayX < MIN_PIN_GAP) {
        lineItems[i].displayX = Math.max(EDGE_PAD, lineItems[i + 1].displayX - MIN_PIN_GAP);
      }
    }
  }

  return measuredItems;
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
    this.hoveredMarkerId = null;
    this.markerPositions = [];

    this.dom = this.#bindDom();
    this.#populateExamplePicker();
    this.#bindStageInteractions();
    this.#bindResizeObservers();
  }

  #bindDom() {
    const req = (id) => document.getElementById(id);
    return {
      selExample: req("sel-example"),
      textStage: req("text-stage"),
      sourceText: req("source-text"),
      markerOverlay: req("marker-overlay"),
      markedList: req("marked-list"),
      activeLineReveal: req("active-line-reveal"),
      characterDetail: req("character-detail"),
      regionResult: req("region-result"),
      policyHeadBody: req("policy-head-body"),
      policyRulesBody: req("policy-rules-body"),
      regionFooter: req("region-footer"),
    };
  }

  #bindStageInteractions() {
    if (!this.dom.textStage) return;
    this.dom.textStage.addEventListener("click", (ev) => {
      if (ev.target instanceof Element && ev.target.closest(".text-marker")) {
        return;
      }
      const lines = this.latestVm?.lines ?? [];
      if (lines.length <= 1 || !this.sourceTextNode || typeof document.createRange !== "function") {
        return;
      }
      const y = ev.clientY;
      let bestIdx = null;
      let bestDist = Infinity;
      for (const ln of lines) {
        const range = document.createRange();
        const s = Math.max(0, Math.min(ln.utf16Start, this.sourceTextNode.textContent.length));
        const e = Math.max(s, Math.min(ln.utf16End, this.sourceTextNode.textContent.length));
        range.setStart(this.sourceTextNode, s);
        range.setEnd(this.sourceTextNode, e);
        const r = range.getBoundingClientRect();
        if (r.height <= 0) continue;
        const midY = (r.top + r.bottom) / 2;
        const d = Math.abs(y - midY);
        if (d < bestDist) {
          bestDist = d;
          bestIdx = ln.index;
        }
      }
      if (bestIdx !== null) {
        this.#dispatch({ type: "SET_ACTIVE_LINE", lineIndex: bestIdx });
      }
    });
  }

  #populateExamplePicker() {
    if (!this.dom.selExample) return;
    const opts = INCREMENT_B_EXAMPLES.map((ex) =>
      el("option", { value: ex.id, textContent: ex.title }),
    );
    this.dom.selExample.replaceChildren(...opts);
    this.dom.selExample.value = INCREMENT_B_EXAMPLES[0].id;
    this.dom.selExample.addEventListener("change", () => {
      const found = INCREMENT_B_EXAMPLES.find((ex) => ex.id === this.dom.selExample.value);
      if (found) {
        void this.selectExample(found.id);
      }
    });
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

    const baseRules = {};
    for (const row of this.policyComposer.getRuleRows()) {
      baseRules[row.id] = row.currentAction;
    }
    const catalogueRules = {};
    for (const rule of this.capabilities.catalogue.rules) {
      catalogueRules[rule.id] = { supportsRepair: Boolean(rule.supports_repair) };
    }

    this.#dispatch({
      type: "BOOTSTRAP_READY",
      editionId: this.capabilities.provider?.edition?.id ?? null,
      baseFieldId: "prose@1",
      baseRules,
      catalogueRules,
    });

    await this.selectExample(INCREMENT_B_EXAMPLES[0].id);
  }

  async selectExample(exampleId) {
    const example =
      INCREMENT_B_EXAMPLES.find((ex) => ex.id === exampleId) ?? INCREMENT_B_EXAMPLES[0];
    if (this.dom.selExample && this.dom.selExample.value !== example.id) {
      this.dom.selExample.value = example.id;
    }
    const evalSeq = this.state.evalSeq + 1;
    const specimen = createSpecimen({
      id: example.id,
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "preset",
      data: example.bytes,
    });
    this.hoveredMarkerId = null;
    this.#dispatch({
      type: "EVAL_STARTED",
      evalSeq,
      example,
      specimen,
      sourceText: example.text,
      policy: this.policyComposer?.lastCompiledPolicy ?? this.state.policy,
    });
    await this.#runEvaluationForCurrentState(evalSeq, specimen);
  }

  async #onRuleActionChange(ruleId, nextAction) {
    const evalSeq = this.state.evalSeq + 1;
    this.hoveredMarkerId = null;
    this.#dispatch({
      type: "POLICY_RULE_CHANGED",
      evalSeq,
      ruleId,
      nextAction,
    });
    await this.#recompileAndEvaluate(evalSeq);
  }

  async #onResetPolicy() {
    const evalSeq = this.state.evalSeq + 1;
    this.hoveredMarkerId = null;
    this.#dispatch({
      type: "POLICY_RESET",
      evalSeq,
    });
    await this.#recompileAndEvaluate(evalSeq);
  }

  async #recompileAndEvaluate(evalSeq) {
    if (!this.policyComposer) return;
    const overrides = this.state.ruleOverrides;
    this.policyComposer.selectNamedFieldPreset("prose@1", {
      repertoire: { mode: "unrestricted" },
      rules: {},
      limits: {},
    });
    if (Object.keys(overrides).length > 0) {
      for (const [ruleId, defAction] of Object.entries(this.state.baseRules)) {
        this.policyComposer.setRuleAction(ruleId, overrides[ruleId] ?? defAction);
      }
    }
    const compiled = await this.policyComposer.compile({ client: this.client });
    if (evalSeq !== this.state.evalSeq) return;
    if (!compiled?.compiled || !this.policyComposer.lastCompiledPolicy) {
      this.#dispatch({
        type: "EVAL_FAILED",
        evalSeq,
        message: "Could not apply the updated policy rule.",
      });
      return;
    }
    await this.#runEvaluationForCurrentState(evalSeq, this.state.specimen);
  }

  async #runEvaluationForCurrentState(evalSeq, specimen) {
    const policy = this.policyComposer.lastCompiledPolicy;
    const coreBudget = deriveBudgetPolicyForSpecimen(specimen).recommendedBudget;
    const settled = await this.evalController.evaluate({
      specimen,
      interpretation: specimen.defaultInterpretation,
      policy,
      provider: this.capabilities.provider,
      trigger: "manual",
      coreBudget,
      reportOptions: REPORT_OPTIONS_INC_B,
    });
    if (evalSeq !== this.state.evalSeq) return;

    const evaluationVm = settled.viewModel;
    if (!evaluationVm || evaluationVm.status !== "evaluated") {
      this.#dispatch({
        type: "EVAL_FAILED",
        evalSeq,
        message: "Inspection could not finish for this text.",
      });
      return;
    }

    let acceptedText = null;
    if (evaluationVm.verdictKind === "pass" && evaluationVm.acceptedOutput?.value) {
      acceptedText = await this.#readAcceptedText(settled, evaluationVm);
      if (evalSeq !== this.state.evalSeq) return;
    }

    const anatomyFrame = await this.#fetchAnatomyFrame(specimen, evalSeq);
    if (evalSeq !== this.state.evalSeq) return;

    this.#dispatch({
      type: "EVAL_SETTLED",
      evalSeq,
      policy,
      evaluationVm,
      anatomyFrame,
      acceptedText,
    });

    if (
      evaluationVm.verdictKind === "refuse" &&
      evaluationVm.refusalSummary?.target?.kind === "rule"
    ) {
      void this.#runAlternativeRuleProbe(
        specimen,
        evaluationVm.refusalSummary.target.id,
        evalSeq,
      );
    }
  }

  async #runAlternativeRuleProbe(specimen, decidingRuleId, evalSeq) {
    try {
      const altComposer = new PolicyComposerController(this.capabilities.catalogue);
      altComposer.selectNamedFieldPreset("prose@1", {
        repertoire: { mode: "unrestricted" },
        rules: {},
        limits: {},
      });
      const overrides = this.state.ruleOverrides;
      for (const [rid, defAct] of Object.entries(this.state.baseRules)) {
        const effectiveAct = rid === decidingRuleId ? "off" : (overrides[rid] ?? defAct);
        altComposer.setRuleAction(rid, effectiveAct);
      }

      const clientRef = this.client;
      const secondaryClient = {
        get workerEpoch() {
          return clientRef.workerEpoch;
        },
        runPrimary: (op) => clientRef.runSecondary(op),
        registerSpecimen: (s) => clientRef.registerSpecimen(s),
      };
      const compiled = await altComposer.compile({ client: secondaryClient });
      if (evalSeq !== this.state.evalSeq || !compiled?.compiled) return;

      const coreBudget = deriveBudgetPolicyForSpecimen(specimen).recommendedBudget;
      const altSettled = await this.client.runSecondary(
        {
          op: "evaluate",
          key: {
            run: `alt-${this.client.workerEpoch}-${evalSeq}`,
            worker_epoch: this.client.workerEpoch,
            specimen: { id: specimen.id, revision: specimen.revision },
            interpretation: specimen.defaultInterpretation,
            provider: this.capabilities.provider,
            analysis_options: {},
            policy: compiled.policy,
            core_budget: coreBudget,
            report_options: { counts: true, findings: 16, observations: 0, refused_candidate: false, edit_map: false },
          },
        },
        { ignoreCurrentContext: true },
      );
      if (evalSeq !== this.state.evalSeq) return;

      const vm = deriveEvaluationViewModel({
        settled: altSettled,
        expectedContext: {
          specimenId: specimen.id,
          specimenRevision: specimen.revision,
          interpretation: specimen.defaultInterpretation,
          policyDigest: compiled.policy.digest,
          providerBuild: this.capabilities.provider.adapter.build_id,
        },
        policyIsStale: false,
        workerEpoch: this.client.workerEpoch,
      });
      if (!vm || vm.verdictKind === "incomplete" || vm.status !== "evaluated") {
        this.#dispatch({
          type: "ALT_PROBE_SETTLED",
          evalSeq,
          probe: Object.freeze({
            decidingRuleId,
            incomplete: true,
          }),
        });
        return;
      }

      const repairCount = vm.frame?.ledgers?.[0]?.items?.length ?? 0;
      const nextRefusalRuleId =
        vm.verdictKind === "refuse" && vm.refusalSummary?.target?.kind === "rule"
          ? vm.refusalSummary.target.id
          : null;
      this.#dispatch({
        type: "ALT_PROBE_SETTLED",
        evalSeq,
        probe: Object.freeze({
          decidingRuleId,
          verdictKind: vm.verdictKind,
          nextRefusalRuleId,
          repairCount,
          incomplete: false,
        }),
      });
    } catch {
      if (evalSeq !== this.state.evalSeq) return;
      this.#dispatch({
        type: "ALT_PROBE_SETTLED",
        evalSeq,
        probe: Object.freeze({
          decidingRuleId,
          incomplete: true,
        }),
      });
    }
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

  async #fetchAnatomyFrame(specimen, evalSeq) {
    const settled = await this.client.runSecondary({
      op: "inspect-range",
      key: {
        run: `anat-${this.client.workerEpoch}-${evalSeq}`,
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
      query: `q-anat-${evalSeq}`,
      lenses: ["anatomy", "grapheme", "nfc"],
      budget: {
        work: "262144",
        retained_bytes: "1048576",
        serialized_bytes: "262144",
        events: 0,
        page_items: 256,
      },
    });
    if (settled.host.kind === "finished" && settled.response?.status === "ok") {
      return settled.response.operation.frame;
    }
    return null;
  }

  #renderAll(vm) {
    this.#renderSourceText(vm);
    this.#renderOverlayMarkers(vm);
    this.#renderMarkedList(vm);
    this.#renderActiveLineReveal(vm);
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
      this.markerPositions = [];
      overlay.replaceChildren();
      return;
    }

    const stageRect = stage.getBoundingClientRect();
    const lineRect = this.dom.sourceText.getBoundingClientRect();
    if (stageRect.width <= 0 || lineRect.width <= 0) {
      this.markerPositions = [];
      overlay.replaceChildren();
      return;
    }

    const measured = [];
    for (const marker of vm.markers) {
      const pos = this.#measureMarkerPosition(marker, stageRect, lineRect);
      if (pos) measured.push(pos);
    }

    layoutNonOverlappingPins(measured, stageRect.width);
    this.markerPositions = measured;

    const nodes = [];

    if (vm.activeLine?.totalLines > 1) {
      const len = this.sourceTextNode.textContent.length;
      const s = Math.max(0, Math.min(vm.activeLine.utf16Start, len));
      const e = Math.max(s, Math.min(vm.activeLine.utf16End, len));
      const lr = document.createRange();
      lr.setStart(this.sourceTextNode, s);
      lr.setEnd(this.sourceTextNode, e);
      const lRect = lr.getBoundingClientRect();
      if (lRect.height > 0) {
        const band = el("div", { className: "active-line-band" });
        band.style.top = `${Math.round(lRect.top - stageRect.top - 3)}px`;
        band.style.height = `${Math.round(lRect.height + 6)}px`;
        nodes.push(band);
      }
    }

    let hoveredEntry = null;

    for (const entry of measured) {
      const { marker, displayX, glyphTop, glyphBottom, spanBox } = entry;
      const isSelected = vm.selectedMarker?.id === marker.id;
      const isHovered = this.hoveredMarkerId === marker.id;
      const isActive = isSelected || isHovered;
      if (isHovered) {
        hoveredEntry = entry;
      }

      if (spanBox) {
        const hl = el("span", { className: `span-highlight-box is-${marker.kind}` });
        hl.style.left = `${Math.round(spanBox.left)}px`;
        hl.style.top = `${Math.round(spanBox.top)}px`;
        hl.style.width = `${Math.max(4, Math.round(spanBox.width))}px`;
        hl.style.height = `${Math.max(16, Math.round(spanBox.height))}px`;
        nodes.push(hl);
      }

      const pin = el(
        "button",
        {
          type: "button",
          className: `text-marker is-${marker.kind}${isActive ? " is-active" : ""}`,
          "aria-label": `${marker.label} (${marker.codePointHex})`,
          "aria-expanded": String(isSelected),
          "data-marker-id": marker.id,
          onClick: () => this.#dispatch({ type: "SELECT_MARKER", markerId: marker.id }),
        },
        el("span", { className: "text-marker-line" }),
        el("span", { className: "text-marker-pip" }),
      );
      pin.style.left = `${Math.round(displayX - 8)}px`;
      pin.style.top = `${Math.round(Math.max(4, glyphTop - stageRect.top - 2))}px`;
      pin.style.height = `${Math.round(Math.max(22, glyphBottom - glyphTop + 10))}px`;

      pin.addEventListener("mouseenter", () => {
        if (this.hoveredMarkerId !== marker.id) {
          this.hoveredMarkerId = marker.id;
          this.#renderOverlayMarkers(this.latestVm);
        }
      });
      pin.addEventListener("mouseleave", () => {
        if (this.hoveredMarkerId === marker.id) {
          this.hoveredMarkerId = null;
          this.#renderOverlayMarkers(this.latestVm);
        }
      });
      pin.addEventListener("focus", () => {
        if (this.hoveredMarkerId !== marker.id) {
          this.hoveredMarkerId = marker.id;
          this.#renderOverlayMarkers(this.latestVm);
        }
      });
      pin.addEventListener("blur", () => {
        if (this.hoveredMarkerId === marker.id) {
          this.hoveredMarkerId = null;
          this.#renderOverlayMarkers(this.latestVm);
        }
      });

      nodes.push(pin);
    }

    let tooltipNode = null;
    if (hoveredEntry) {
      const m = hoveredEntry.marker;
      tooltipNode = el(
        "div",
        { className: `marker-tooltip is-${m.kind}` },
        el("span", { textContent: `${m.token} · ${m.label}` }),
      );
      tooltipNode.style.left = "0px";
      tooltipNode.style.top = "0px";
      nodes.push(tooltipNode);
    }

    overlay.replaceChildren(...nodes);

    if (tooltipNode && hoveredEntry) {
      const ttRect = tooltipNode.getBoundingClientRect();
      const topLocal = hoveredEntry.glyphTop - stageRect.top;
      const bottomLocal = hoveredEntry.glyphBottom - stageRect.top;
      const desiredTop = topLocal >= ttRect.height + 6 ? topLocal - ttRect.height - 4 : bottomLocal + 12;
      const desiredLeft = hoveredEntry.displayX - ttRect.width / 2;
      const maxLeft = Math.max(8, stageRect.width - ttRect.width - 8);
      tooltipNode.style.left = `${Math.round(Math.max(8, Math.min(desiredLeft, maxLeft)))}px`;
      tooltipNode.style.top = `${Math.round(desiredTop)}px`;
    }
  }

  #measureMarkerPosition(marker, stageRect, lineRect) {
    const text = this.sourceTextNode.textContent;
    const textLen = text.length;
    const start = Math.max(0, Math.min(marker.utf16Start, textLen));
    const end = Math.max(start, Math.min(marker.utf16End, textLen));

    const range = document.createRange();
    range.setStart(this.sourceTextNode, start);
    range.setEnd(this.sourceTextNode, end);
    const rect = range.getBoundingClientRect();

    if (rect.height > 0 && rect.width > 1) {
      return {
        marker,
        rawPinX: (rect.left + rect.right) / 2 - stageRect.left,
        displayX: (rect.left + rect.right) / 2 - stageRect.left,
        glyphTop: rect.top,
        glyphBottom: rect.bottom,
        spanBox: {
          left: rect.left - stageRect.left - 1,
          top: rect.top - stageRect.top - 1,
          width: rect.width + 2,
          height: rect.height + 2,
        },
      };
    }

    // Walk backward along the current line to anchor collapsed zero-width marks cleanly
    let k = start;
    while (k > 0 && text[k - 1] !== "\n") {
      const r = document.createRange();
      r.setStart(this.sourceTextNode, k - 1);
      r.setEnd(this.sourceTextNode, k);
      const b = r.getBoundingClientRect();
      if (b.height > 0 && b.width > 0.5) {
        const pinX = b.right - stageRect.left;
        return {
          marker,
          rawPinX: pinX,
          displayX: pinX,
          glyphTop: b.top,
          glyphBottom: b.bottom,
          spanBox: null,
        };
      }
      k -= 1;
    }

    // Index 0 or start of line (e.g. U+202E at line start): anchor via first non-empty char on that line
    let f = end;
    while (f < textLen && text[f] !== "\n") {
      const r = document.createRange();
      r.setStart(this.sourceTextNode, f);
      r.setEnd(this.sourceTextNode, f + 1);
      const b = r.getBoundingClientRect();
      if (b.height > 0 && b.width > 0.5) {
        // Measure whole remaining line segment to find visual left edge (safe under bidi reversal!)
        let lineEnd = f + 1;
        while (lineEnd < textLen && text[lineEnd] !== "\n") lineEnd += 1;
        const lr = document.createRange();
        lr.setStart(this.sourceTextNode, f);
        lr.setEnd(this.sourceTextNode, lineEnd);
        const lb = lr.getBoundingClientRect();
        const pinX = (lb.width > 0 ? lb.left : b.left) - stageRect.left;
        return {
          marker,
          rawPinX: Math.max(10, pinX),
          displayX: Math.max(10, pinX),
          glyphTop: b.top,
          glyphBottom: b.bottom,
          spanBox: null,
        };
      }
      f += 1;
    }

    return {
      marker,
      rawPinX: Math.max(10, lineRect.left - stageRect.left),
      displayX: Math.max(10, lineRect.left - stageRect.left),
      glyphTop: lineRect.top,
      glyphBottom: lineRect.bottom,
      spanBox: null,
    };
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

    if (vm.markedGroups.length === 0) {
      container.replaceChildren(
        el("span", { className: "marked-list-label", textContent: "No marked characters" }),
      );
      return;
    }

    const items = [
      el("strong", {
        className: "marked-summary-count",
        textContent: `${vm.totalMarkedCount} marked:`,
      }),
    ];
    for (const group of vm.markedGroups) {
      const activeIdx = vm.selectedMarker
        ? group.markerIds.indexOf(vm.selectedMarker.id)
        : -1;
      const isSelected = activeIdx >= 0;
      const labelText = group.count > 1 ? `${group.label} ×${group.count}` : group.label;

      items.push(
        el(
          "button",
          {
            type: "button",
            className: `marked-item-btn is-${group.kind}`,
            "aria-expanded": String(isSelected),
            "data-group-key": group.key,
            onClick: () => {
              if (!isSelected) {
                this.#dispatch({ type: "SELECT_MARKER", markerId: group.markerIds[0], forceSelect: true });
              } else if (group.markerIds.length > 1) {
                const nextId = group.markerIds[(activeIdx + 1) % group.markerIds.length];
                this.#dispatch({ type: "SELECT_MARKER", markerId: nextId, forceSelect: true });
              } else {
                this.#dispatch({ type: "SELECT_MARKER", markerId: group.markerIds[0] });
              }
            },
          },
          el("span", { className: `code-chip is-${group.kind}`, textContent: group.token }),
          labelText,
        ),
      );
    }
    container.replaceChildren(...items);
  }

  #renderActiveLineReveal(vm) {
    const box = this.dom.activeLineReveal;
    if (!box) return;

    if (vm.phase === "loading" || vm.phase === "checking" || !vm.activeLine) {
      box.replaceChildren();
      box.hidden = true;
      return;
    }

    const segs = vm.activeLine.segments ?? [];
    const hasTokens = segs.some((s) => s.kind === "token");
    if (!hasTokens && vm.activeLine.totalLines <= 1) {
      box.replaceChildren();
      box.hidden = true;
      return;
    }

    box.hidden = false;
    const tokenNodes = segs.map((seg) => {
      if (seg.kind === "text") {
        return el("span", { className: "reveal-text-run", textContent: seg.text });
      }
      const isSelected = vm.selectedMarker?.id === seg.markerId;
      return el("button", {
        type: "button",
        className: `reveal-token is-${seg.markerKind}`,
        textContent: seg.token,
        "aria-label": `${seg.label} (${seg.codePointHex})`,
        "aria-expanded": String(isSelected),
        onClick: () => this.#dispatch({ type: "SELECT_MARKER", markerId: seg.markerId }),
      });
    });

    box.replaceChildren(
      el("span", { className: "active-line-label", textContent: vm.activeLine.label }),
      el("div", { className: "active-line-tokens" }, ...tokenNodes),
    );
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

    const controls = [];
    if (sel.groupCount > 1) {
      controls.push(
        el("span", {
          className: "detail-step-label",
          textContent: `${sel.groupIndex + 1} of ${sel.groupCount}`,
        }),
        el("button", {
          type: "button",
          className: "btn-compact",
          "aria-label": "Previous occurrence",
          textContent: "←",
          onClick: () => this.#dispatch({ type: "SELECT_MARKER", markerId: sel.prevMarkerId, forceSelect: true }),
        }),
        el("button", {
          type: "button",
          className: "btn-compact",
          "aria-label": "Next occurrence",
          textContent: "→",
          onClick: () => this.#dispatch({ type: "SELECT_MARKER", markerId: sel.nextMarkerId, forceSelect: true }),
        }),
      );
    }
    controls.push(
      el("button", {
        type: "button",
        className: "btn-compact",
        "aria-label": "Close character details",
        textContent: "×",
        onClick: () => this.#dispatch({ type: "SELECT_MARKER", markerId: sel.id }),
      }),
    );

    const cells = sel.neighbors.map((n) =>
      el(
        "div",
        { className: `neighbor-cell ${n.role === "target" ? `is-target is-${sel.kind}` : ""}` },
        el(
          "div",
          { className: "neighbor-glyph" },
          n.isInvisible
            ? el("span", { className: `code-chip is-${n.role === "target" ? sel.kind : "structure"}`, textContent: n.glyphOrToken })
            : n.glyphOrToken,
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
        el(
          "div",
          { className: "detail-heading-group" },
          el("h3", { className: "detail-title", textContent: sel.label }),
          el("span", { className: "detail-codepoint", textContent: sel.codePointHex }),
        ),
        el("div", { className: "detail-controls" }, ...controls),
      ),
      el("div", { className: "neighbor-strip" }, ...cells),
      el("p", {
        className: "detail-meta-line",
        textContent: `${sel.contextSentence} ${sel.policyEffectSentence}`,
      }),
    );
  }

  #renderResultRegion(vm) {
    const container = this.dom.regionResult;
    if (!container) return;

    const dec = vm.decision;
    const pillClass =
      dec.kind === "pass"
        ? "verdict-pill is-pass"
        : dec.kind === "refuse"
          ? "verdict-pill is-refuse"
          : "verdict-pill is-checking";
    const headerItems = [el("span", { className: pillClass, textContent: dec.heading })];
    if (dec.refusalLocation) {
      headerItems.push(
        el("button", {
          type: "button",
          id: "btn-jump-refusal",
          className: "btn-compact",
          textContent: dec.refusalLocation.label,
          onClick: () =>
            this.#dispatch({
              type: "SELECT_MARKER",
              markerId: dec.refusalLocation.markerId,
              forceSelect: true,
              lineIndex: dec.refusalLocation.lineIndex,
            }),
        }),
      );
    }

    const children = [
      el("div", { className: "result-header" }, ...headerItems),
      el("p", { className: "result-summary", textContent: dec.summary }),
    ];

    if (dec.orderNote) {
      children.push(el("p", { className: "result-note", textContent: dec.orderNote }));
    }
    if (dec.overlapSentence) {
      children.push(el("p", { className: "result-overlap", textContent: dec.overlapSentence }));
    }
    if (dec.incompleteNotice) {
      children.push(el("p", { className: "result-note", textContent: dec.incompleteNotice }));
    }
    if (dec.alternativeSentence) {
      children.push(el("p", { className: "result-alternative", textContent: dec.alternativeSentence }));
    }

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
      const headChildren = [
        el("p", { className: "field-name", textContent: vm.policyPanel.fieldName }),
        el("p", { className: "field-summary", textContent: vm.policyPanel.fieldSummary }),
      ];
      if (vm.policyPanel.canReset && vm.policyPanel.diffSummary) {
        headChildren.push(
          el(
            "div",
            { className: "policy-diff-bar" },
            el("p", { className: "policy-diff-text", textContent: vm.policyPanel.diffSummary }),
            el("button", {
              type: "button",
              id: "btn-reset-policy",
              className: "btn-secondary",
              textContent: "Reset",
              onClick: () => { void this.#onResetPolicy(); },
            }),
          ),
        );
      }
      this.dom.policyHeadBody.replaceChildren(...headChildren);
    }

    if (this.dom.policyRulesBody) {
      if (vm.policyPanel.affectedRules.length === 0) {
        this.dom.policyRulesBody.replaceChildren(
          el("p", {
            className: "rule-desc",
            textContent: vm.phase === "ready" ? "No rule matched or changed this text." : "Checking active rules…",
          }),
        );
      } else {
        const rows = vm.policyPanel.affectedRules.map((rule) => {
          const select = el(
            "select",
            {
              className: "rule-action-select",
              "aria-label": `Action for ${rule.title}`,
              "data-rule-id": rule.id,
              onChange: (ev) => {
                void this.#onRuleActionChange(rule.id, ev.target.value);
              },
            },
            ...rule.allowedActions.map((opt) =>
              el("option", { value: opt.value, textContent: opt.label }),
            ),
          );
          select.value = rule.currentAction;

          return el(
            "article",
            { className: "rule-row", "data-rule-row": rule.id },
            el(
              "div",
              { className: "rule-row-head" },
              el("h2", { className: "rule-title", textContent: rule.title }),
              select,
            ),
            el("p", { className: "rule-desc", textContent: rule.description }),
            el("p", { className: "rule-effect", textContent: rule.effectLine }),
          );
        });
        this.dom.policyRulesBody.replaceChildren(
          el("div", { className: "policy-rules-list" }, ...rows),
        );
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
