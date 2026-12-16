/**
 * Shared engine client & per-instance debugger session controller.
 *
 * Pure ES module (zero direct DOM construction). Allows any host page to mount
 * one or many independent debugger part sets sharing a single WebAssembly worker.
 */

import {
  createSpecimen,
  parseRawHex,
  readBoundedFile,
  SpecimenError,
} from "../../shared/specimen.mjs";
import { DebuggerWorkerClient } from "../../shared/worker-client.mjs";
import { deriveBudgetPolicyForSpecimen } from "../budget.mjs";
import { deriveEvaluationViewModel } from "../evaluation.mjs";
import { PolicyComposerController } from "../policy.mjs";
import {
  detectEncodingFromBytes,
  spliceBackingUnits,
  stringToUtf16Units,
} from "../source-map.mjs";
import {
  catalogueStateFromProtocol,
  createInitialState,
  deriveFirstScreenViewModel,
  reduce,
} from "../state.mjs";

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: true });

export const CURATED_EXAMPLES = Object.freeze([
  Object.freeze({
    id: "zwsp-inside-word",
    title: "Zero-width space inside a word",
    text: "note\u200Bbook",
    bytes: utf8Encoder.encode("note\u200Bbook"),
  }),
  Object.freeze({
    id: "hidden-control-copied",
    title: "Hidden control in copied text",
    text: "Report 2026\u0003 final",
    bytes: utf8Encoder.encode("Report 2026\u0003 final"),
  }),
  Object.freeze({
    id: "bidi-override-filename",
    title: "Filename with reversed display order",
    text: "\u202Etxt.exe",
    bytes: parseRawHex("e280ae7478742e657865").bytes,
  }),
  Object.freeze({
    id: "decomposed-accent",
    title: "One accented letter with two spellings",
    text: "caf\u00E9 vs cafe\u0301",
    bytes: utf8Encoder.encode("caf\u00E9 vs cafe\u0301"),
  }),
  Object.freeze({
    id: "mixed-script-spoof",
    title: "Latin word containing a Cyrillic letter",
    text: "p\u0430ypal",
    bytes: utf8Encoder.encode("p\u0430ypal"),
  }),
  Object.freeze({
    id: "malformed-utf8-bytes",
    title: "Malformed UTF-8 byte sequence",
    kind: "bytes",
    declaredEncoding: "utf-8",
    text: null,
    bytes: parseRawHex("61ff62c328").bytes,
  }),
  Object.freeze({
    id: "emoji-in-text",
    title: "Emoji sequence in prose",
    text: "Status \u{1F600} and family \u{1F469}\u200D\u{1F469}\u200D\u{1F467}\u200D\u{1F466} (\u{1F1EB}\u{1F1EE})",
    bytes: utf8Encoder.encode(
      "Status \u{1F600} and family \u{1F469}\u200D\u{1F469}\u200D\u{1F467}\u200D\u{1F466} (\u{1F1EB}\u{1F1EE})",
    ),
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

export const INCREMENT_B_EXAMPLES = CURATED_EXAMPLES;

const REPORT_OPTIONS_DEFAULT = Object.freeze({
  counts: true,
  findings: 64,
  observations: 256,
  exclude_plain_whitespace: true,
  refused_candidate: true,
  edit_map: true,
});

const SHARED_META = new WeakMap();
let sharedClientSingleton = null;
let sessionSeqCounter = 0;

function getMeta(client) {
  let meta = SHARED_META.get(client);
  if (!meta) {
    meta = {
      queue: Promise.resolve(),
      capabilitiesPromise: null,
      capabilities: null,
    };
    SHARED_META.set(client, meta);
  }
  return meta;
}

/**
 * Serializes low-level WASM requests across independent UI sessions sharing one
 * worker so neither instance cancels or supersedes the other's worker queue slot.
 */
function enqueueWorkerTask(client, fn) {
  const meta = getMeta(client);
  const run = meta.queue.then(fn, fn);
  meta.queue = run.catch(() => {});
  return run;
}

async function ensureCapabilities(client) {
  const meta = getMeta(client);
  if (!meta.capabilitiesPromise) {
    meta.capabilitiesPromise = enqueueWorkerTask(client, async () => {
      const cap = await client.runSecondary(
        { op: "capabilities" },
        { ignoreCurrentContext: true },
      );
      if (cap.host.kind !== "finished" || cap.response?.status !== "ok") {
        throw new Error("The text checker failed to start in this browser.");
      }
      meta.capabilities = cap.response.operation.capabilities;
      return meta.capabilities;
    });
  }
  return meta.capabilitiesPromise;
}

export function getSharedEngineClient(options = {}) {
  if (!sharedClientSingleton) {
    sharedClientSingleton = new DebuggerWorkerClient({
      workerUrl: options.workerUrl ?? new URL("../worker.mjs", import.meta.url).href,
      workerFactory: options.workerFactory,
      watchdogTimeoutMs: options.watchdogTimeoutMs ?? 10000,
    });
  }
  return sharedClientSingleton;
}

export function disposeSharedEngineClient() {
  if (sharedClientSingleton) {
    sharedClientSingleton.dispose();
    sharedClientSingleton = null;
  }
}

export function createDebuggerSession(options = {}) {
  sessionSeqCounter += 1;
  const sessionId = options.sessionId ?? `sess-${sessionSeqCounter}`;
  const client = options.client ?? getSharedEngineClient(options);
  const baseFieldId = options.baseFieldId ?? "prose@1";
  const initialRuleOverrides = { ...(options.initialRuleOverrides ?? {}) };

  let state = createInitialState({
    baseFieldId,
    ruleOverrides: initialRuleOverrides,
  });
  let latestVm = deriveFirstScreenViewModel(state);
  let capabilities = null;
  let policyComposer = null;
  let backingRevision = 0;
  let activeRunLoop = false;
  let hasQueuedRun = false;
  let runSeq = 0;
  let disposed = false;

  const listeners = new Set();
  if (typeof options.onChange === "function") {
    listeners.add(options.onChange);
  }

  const emit = () => {
    latestVm = deriveFirstScreenViewModel(state);
    for (const listener of listeners) {
      listener(latestVm, state);
    }
  };

  const dispatch = (action) => {
    if (disposed) return;
    state = reduce(state, action);
    emit();
  };

  const makeIsolatedClient = () => ({
    get workerEpoch() {
      return client.workerEpoch;
    },
    runPrimary: (op) => client.runSecondary(op, { ignoreCurrentContext: true }),
    registerSpecimen: (s) =>
      client.registerSpecimen(s, { lane: "secondary", ignoreCurrentContext: true }),
  });

  const compileRepertoireForState = (rep) =>
    rep?.mode === "pack-union" && Array.isArray(rep.packs) && rep.packs.length > 0
      ? { mode: "pack-union", packs: [...rep.packs] }
      : { mode: "unrestricted" };

  const compileCurrentPolicy = async () => {
    if (!policyComposer) {
      throw new Error("Policy composer not ready");
    }
    if (
      state.repertoire?.mode === "pack-union" &&
      (!Array.isArray(state.repertoire.packs) || state.repertoire.packs.length === 0)
    ) {
      throw new Error(
        state.policyDraftError ??
          "Choose at least one writing-system pack, or switch to Any writing system.",
      );
    }
    policyComposer.selectNamedFieldPreset(state.baseFieldId, {
      repertoire: compileRepertoireForState(state.repertoire),
      rules: {},
      limits: {},
    });
    const overrides = state.ruleOverrides;
    if (Object.keys(overrides).length > 0) {
      for (const [ruleId, defAction] of Object.entries(state.baseRules)) {
        policyComposer.setRuleAction(ruleId, overrides[ruleId] ?? defAction);
      }
    }
    const isoClient = makeIsolatedClient();
    const compiled = await enqueueWorkerTask(client, () =>
      policyComposer.compile({ client: isoClient }),
    );
    if (!compiled?.compiled || !policyComposer.lastCompiledPolicy) {
      throw new Error("Could not prepare the field policy.");
    }
    return policyComposer.lastCompiledPolicy;
  };

  const scheduleRun = () => {
    hasQueuedRun = true;
    if (activeRunLoop || disposed) return;
    void flushRunQueue();
  };

  const flushRunQueue = async () => {
    activeRunLoop = true;
    try {
      while (hasQueuedRun && !disposed) {
        hasQueuedRun = false;
        const targetSeq = state.evalSeq;
        const targetSpecimen = state.specimen;
        if (!targetSpecimen || !capabilities) continue;
        if (state.policyDraftError) continue;

        try {
          const policy = await compileCurrentPolicy();
          if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;

          runSeq += 1;
          const myRunId = `${sessionId}-eval-${client.workerEpoch}-${runSeq}`;
          const coreBudget =
            options.coreBudgetOverride ??
            deriveBudgetPolicyForSpecimen(targetSpecimen).recommendedBudget;

          const settled = await enqueueWorkerTask(client, async () => {
            await client.registerSpecimen(targetSpecimen, {
              lane: "secondary",
              ignoreCurrentContext: true,
            });
            return client.runSecondary(
              {
                op: "evaluate",
                key: {
                  run: myRunId,
                  worker_epoch: client.workerEpoch,
                  specimen: { id: targetSpecimen.id, revision: targetSpecimen.revision },
                  interpretation: targetSpecimen.defaultInterpretation,
                  provider: capabilities.provider,
                  analysis_options: {},
                  policy,
                  core_budget: coreBudget,
                  report_options: REPORT_OPTIONS_DEFAULT,
                },
              },
              { ignoreCurrentContext: true },
            );
          });
          if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;

          const evaluationVm = deriveEvaluationViewModel({
            settled,
            expectedContext: {
              specimenId: targetSpecimen.id,
              specimenRevision: targetSpecimen.revision,
              interpretation: targetSpecimen.defaultInterpretation,
              policyDigest: policy.digest,
              providerBuild: capabilities.provider.adapter.build_id,
            },
            policyIsStale: false,
            workerEpoch: client.workerEpoch,
          });
          if (!evaluationVm || evaluationVm.status !== "evaluated") {
            dispatch({
              type: "EVAL_FAILED",
              evalSeq: targetSeq,
              message: "Inspection could not finish for this text.",
            });
            continue;
          }

          let acceptedText = null;
          if (evaluationVm.verdictKind === "pass" && evaluationVm.acceptedOutput?.value) {
            acceptedText = await readAcceptedText(settled, evaluationVm);
            if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;
          }

          const winStart = state.sourceMap?.windowStart ?? 0;
          const rawWinEnd = state.sourceMap?.windowEnd ?? targetSpecimen.length;
          const winEnd = state.sourceMap?.needsReadOnlyStage
            ? rawWinEnd
            : Math.min(rawWinEnd, winStart + 16384);
          const anatomyFrame = await fetchAnatomyFrame(targetSpecimen, targetSeq, {
            start: winStart,
            end: winEnd,
          });
          if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;

          dispatch({
            type: "EVAL_SETTLED",
            evalSeq: targetSeq,
            policy,
            evaluationVm,
            anatomyFrame,
            acceptedText,
          });

          const decidingTargetKind = evaluationVm.refusalSummary?.target?.kind ?? null;
          const decidingRuleId =
            decidingTargetKind === "rule" ? evaluationVm.refusalSummary.target.id : null;
          if (
            evaluationVm.verdictKind === "refuse" &&
            (decidingRuleId || decidingTargetKind === "repertoire")
          ) {
            void runAlternativeRuleProbe(
              targetSpecimen,
              decidingRuleId,
              decidingTargetKind,
              targetSeq,
            );
          }
          if (evaluationVm.verdictKind === "refuse") {
            void runPermitProbe(targetSpecimen, targetSeq);
          }
        } catch (err) {
          if (disposed || targetSeq !== state.evalSeq) continue;
          dispatch({
            type: "EVAL_FAILED",
            evalSeq: targetSeq,
            message:
              err instanceof Error && err.message
                ? err.message
                : "Inspection could not finish for this text.",
          });
        }
      }
    } finally {
      activeRunLoop = false;
      if (hasQueuedRun && !disposed) {
        void flushRunQueue();
      }
    }
  };

  const readAcceptedText = async (settled, evaluationVm) => {
    const val = evaluationVm.acceptedOutput.value;
    const residentId = val.content?.chunks?.[0]?.buffer?.id ?? null;
    let outBytes =
      settled.outboundBuffers?.find((b) => b.id === residentId)?.bytes ?? null;

    if (!outBytes && evaluationVm.bindings?.runId) {
      const len = val.available_ranges?.[0]?.end ?? 0;
      const rv = await enqueueWorkerTask(client, () =>
        client.runSecondary(
          {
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
            query: `${sessionId}-acc-${Date.now()}`,
            budget: {
              work: "65536",
              retained_bytes: "262144",
              serialized_bytes: "262144",
              events: 0,
              page_items: 16,
            },
          },
          { ignoreCurrentContext: true },
        ),
      );
      if (rv.host.kind === "finished" && rv.outboundBuffers?.length > 0) {
        outBytes = rv.outboundBuffers[0].bytes;
      }
    }
    if (!outBytes) return null;
    return utf8Decoder.decode(outBytes);
  };

  const fetchAnatomyFrame = async (specimen, evalSeq, windowRange = null) => {
    const start = Math.max(0, windowRange?.start ?? 0);
    const end = Math.min(specimen.length, windowRange?.end ?? specimen.length);
    const settled = await enqueueWorkerTask(client, () =>
      client.runSecondary(
        {
          op: "inspect-range",
          key: {
            run: `${sessionId}-anat-${client.workerEpoch}-${evalSeq}-w${start}`,
            worker_epoch: client.workerEpoch,
            specimen: { id: specimen.id, revision: specimen.revision },
            interpretation: specimen.defaultInterpretation,
            provider: capabilities.provider,
            analysis_options: { display_scan: "resume-malformed" },
          },
          range: {
            value: `val-${specimen.id}-r${specimen.revision}-orig`,
            space: `space-${specimen.id}-r${specimen.revision}-orig`,
            start,
            end,
          },
          query: `q-${sessionId}-${evalSeq}-w${start}`,
          lenses: ["anatomy", "grapheme", "nfc"],
          budget: {
            work: "524288",
            retained_bytes: "4194304",
            serialized_bytes: "1048576",
            events: 0,
            page_items: 256,
          },
        },
        { ignoreCurrentContext: true },
      ),
    );
    if (settled.host.kind === "finished" && settled.response?.status === "ok") {
      return settled.response.operation.frame;
    }
    return null;
  };

  const runAlternativeRuleProbe = async (
    specimen,
    decidingRuleId,
    decidingTargetKind,
    evalSeq,
  ) => {
    try {
      const altComposer = new PolicyComposerController(capabilities.catalogue);
      const altRep =
        decidingTargetKind === "repertoire"
          ? { mode: "unrestricted" }
          : compileRepertoireForState(state.repertoire);
      altComposer.selectNamedFieldPreset(state.baseFieldId, {
        repertoire: altRep,
        rules: {},
        limits: {},
      });
      const overrides = state.ruleOverrides;
      for (const [rid, defAct] of Object.entries(state.baseRules)) {
        const effectiveAct =
          decidingTargetKind === "rule" && rid === decidingRuleId
            ? "off"
            : (overrides[rid] ?? defAct);
        altComposer.setRuleAction(rid, effectiveAct);
      }

      const isoClient = makeIsolatedClient();
      const compiled = await enqueueWorkerTask(client, () =>
        altComposer.compile({ client: isoClient }),
      );
      if (disposed || evalSeq !== state.evalSeq || !compiled?.compiled) return;

      const coreBudget =
        options.coreBudgetOverride ?? deriveBudgetPolicyForSpecimen(specimen).recommendedBudget;
      const altSettled = await enqueueWorkerTask(client, () =>
        client.runSecondary(
          {
            op: "evaluate",
            key: {
              run: `${sessionId}-alt-${client.workerEpoch}-${evalSeq}`,
              worker_epoch: client.workerEpoch,
              specimen: { id: specimen.id, revision: specimen.revision },
              interpretation: specimen.defaultInterpretation,
              provider: capabilities.provider,
              analysis_options: {},
              policy: compiled.policy,
              core_budget: coreBudget,
              report_options: {
                counts: true,
                findings: 16,
                observations: 0,
                refused_candidate: false,
                edit_map: false,
              },
            },
          },
          { ignoreCurrentContext: true },
        ),
      );
      if (disposed || evalSeq !== state.evalSeq) return;

      const vm = deriveEvaluationViewModel({
        settled: altSettled,
        expectedContext: {
          specimenId: specimen.id,
          specimenRevision: specimen.revision,
          interpretation: specimen.defaultInterpretation,
          policyDigest: compiled.policy.digest,
          providerBuild: capabilities.provider.adapter.build_id,
        },
        policyIsStale: false,
        workerEpoch: client.workerEpoch,
      });
      if (!vm || vm.verdictKind === "incomplete" || vm.status !== "evaluated") {
        dispatch({
          type: "ALT_PROBE_SETTLED",
          evalSeq,
          probe: Object.freeze({
            decidingRuleId,
            decidingTargetKind,
            incomplete: true,
          }),
        });
        return;
      }

      const ledgerItems = vm.frame?.ledgers?.[0]?.items ?? [];
      const repairCount = ledgerItems.length;
      const repairRuleIds = [];
      for (const item of ledgerItems) {
        if (item.rule && !repairRuleIds.includes(item.rule)) {
          repairRuleIds.push(item.rule);
        }
      }
      const nextTarget = vm.refusalSummary?.target ?? null;
      const nextRefusalRuleId =
        vm.verdictKind === "refuse" && nextTarget?.kind === "rule"
          ? nextTarget.id
          : null;
      const nextRefusalTargetKind =
        vm.verdictKind === "refuse" ? (nextTarget?.kind ?? null) : null;
      dispatch({
        type: "ALT_PROBE_SETTLED",
        evalSeq,
        probe: Object.freeze({
          decidingRuleId,
          decidingTargetKind,
          verdictKind: vm.verdictKind,
          nextRefusalRuleId,
          nextRefusalTargetKind,
          repairCount,
          repairRuleIds: Object.freeze(repairRuleIds),
          incomplete: false,
        }),
      });
    } catch {
      if (disposed || evalSeq !== state.evalSeq) return;
      dispatch({
        type: "ALT_PROBE_SETTLED",
        evalSeq,
        probe: Object.freeze({
          decidingRuleId,
          decidingTargetKind,
          incomplete: true,
        }),
      });
    }
  };

  // A permitted rule does not override the others. Evaluate once with every permitted rule
  // refusing, and record which other refusers (rules or the packs) overlap its matches.
  const runPermitProbe = async (specimen, evalSeq) => {
    const effectiveAction = (rid) => state.ruleOverrides[rid] ?? state.baseRules[rid];
    const permitted = new Set(
      Object.keys(state.baseRules).filter((rid) => effectiveAction(rid) === "off"),
    );
    // Settles with no overlaps when the probe cannot run, so permitted rules keep their plain line.
    const settle = (refusedBy = {}) => {
      if (disposed || evalSeq !== state.evalSeq) return;
      dispatch({ type: "PERMIT_PROBE_SETTLED", evalSeq, probe: Object.freeze({ refusedBy }) });
    };
    if (permitted.size === 0) {
      settle();
      return;
    }
    try {
      const probeComposer = new PolicyComposerController(capabilities.catalogue);
      probeComposer.selectNamedFieldPreset(state.baseFieldId, {
        repertoire: compileRepertoireForState(state.repertoire),
        rules: {},
        limits: {},
      });
      for (const rid of Object.keys(state.baseRules)) {
        probeComposer.setRuleAction(rid, permitted.has(rid) ? "reject" : effectiveAction(rid));
      }
      const isoClient = makeIsolatedClient();
      const compiled = await enqueueWorkerTask(client, () =>
        probeComposer.compile({ client: isoClient }),
      );
      if (disposed || evalSeq !== state.evalSeq) return;
      if (!compiled?.compiled) {
        settle();
        return;
      }

      const settled = await enqueueWorkerTask(client, () =>
        client.runSecondary(
          {
            op: "evaluate",
            key: {
              run: `${sessionId}-permit-${client.workerEpoch}-${evalSeq}`,
              worker_epoch: client.workerEpoch,
              specimen: { id: specimen.id, revision: specimen.revision },
              interpretation: specimen.defaultInterpretation,
              provider: capabilities.provider,
              analysis_options: {},
              policy: compiled.policy,
              core_budget:
                options.coreBudgetOverride ??
                deriveBudgetPolicyForSpecimen(specimen).recommendedBudget,
              report_options: {
                counts: false,
                findings: 64,
                observations: 0,
                refused_candidate: false,
                edit_map: false,
              },
            },
          },
          { ignoreCurrentContext: true },
        ),
      );
      if (disposed || evalSeq !== state.evalSeq) return;
      const vm = deriveEvaluationViewModel({
        settled,
        expectedContext: {
          specimenId: specimen.id,
          specimenRevision: specimen.revision,
          interpretation: specimen.defaultInterpretation,
          policyDigest: compiled.policy.digest,
          providerBuild: capabilities.provider.adapter.build_id,
        },
        policyIsStale: false,
        workerEpoch: client.workerEpoch,
      });
      if (!vm || vm.status !== "evaluated") {
        settle();
        return;
      }

      const findings = (vm.frame?.metadata?.report?.findings ?? []).filter(
        (f) => f.attribution?.source && f.matcher,
      );
      const refusedBy = {};
      for (const f of findings) {
        if (!permitted.has(f.matcher)) continue;
        const span = f.attribution.source;
        for (const g of findings) {
          if (permitted.has(g.matcher)) continue;
          const other = g.attribution.source;
          if (other.start >= span.end || span.start >= other.end) continue;
          const refuser = g.matcher === "repertoire@1" ? "repertoire" : g.matcher;
          const list = (refusedBy[f.matcher] ??= []);
          if (!list.includes(refuser)) list.push(refuser);
        }
      }
      settle(refusedBy);
    } catch {
      settle();
    }
  };

  const nextRevision = () => {
    backingRevision += 1;
    return String(backingRevision);
  };

  const startWithSpecimen = ({ specimen, example, inputSource }) => {
    const evalSeq = state.evalSeq + 1;
    dispatch({
      type: "EVAL_STARTED",
      evalSeq,
      example,
      inputSource,
      specimen,
      policy: policyComposer?.lastCompiledPolicy ?? state.policy,
    });
    scheduleRun();
    return waitForSettled(evalSeq);
  };

  const waitForSettled = (targetSeq) =>
    new Promise((resolve) => {
      const done = (vm) => {
        if (disposed || (state.evalSeq >= targetSeq && state.phase !== "checking")) {
          listeners.delete(done);
          resolve(vm);
        }
      };
      if (state.evalSeq >= targetSeq && state.phase !== "checking") {
        resolve(latestVm);
        return;
      }
      listeners.add(done);
    });

  return {
    sessionId,
    client,
    subscribe(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    getState: () => state,
    getViewModel: () => latestVm,

    async init() {
      try {
        capabilities = await ensureCapabilities(client);
      } catch (err) {
        dispatch({
          type: "EVAL_FAILED",
          evalSeq: state.evalSeq,
          message:
            err instanceof Error && err.message
              ? err.message
              : "The text checker failed to start in this browser.",
        });
        return;
      }
      if (disposed) return;

      policyComposer = new PolicyComposerController(capabilities.catalogue);
      policyComposer.selectNamedFieldPreset(baseFieldId, {
        repertoire: { mode: "unrestricted" },
        rules: {},
        limits: {},
      });
      const isoClient = makeIsolatedClient();
      const baseCompiled = await enqueueWorkerTask(client, () =>
        policyComposer.compile({ client: isoClient }),
      );
      if (disposed) return;
      if (!baseCompiled?.compiled || !policyComposer.lastCompiledPolicy) {
        dispatch({
          type: "EVAL_FAILED",
          evalSeq: state.evalSeq,
          message: "Could not prepare the default field policy.",
        });
        return;
      }
      const baseRules = {};
      for (const row of policyComposer.getRuleRows()) {
        baseRules[row.id] = row.currentAction;
      }
      dispatch({
        type: "BOOTSTRAP_READY",
        editionId: capabilities.provider?.edition?.id ?? null,
        baseFieldId,
        baseRules,
        ...catalogueStateFromProtocol(capabilities.catalogue),
      });

      if (typeof options.initialText === "string") {
        await this.setTypedText(options.initialText, { origin: "initial" });
      } else {
        const initEx = options.initialExampleId ?? CURATED_EXAMPLES[0].id;
        await this.selectExample(initEx);
      }
    },

    async selectExample(exampleId) {
      const example =
        CURATED_EXAMPLES.find((ex) => ex.id === exampleId) ?? CURATED_EXAMPLES[0];
      const specimen = createSpecimen({
        id: `${sessionId}-ex-${example.id}`,
        revision: nextRevision(),
        kind: "bytes",
        declaredEncoding: example.declaredEncoding ?? "utf-8",
        origin: "preset",
        data: example.bytes,
      });
      return startWithSpecimen({
        specimen,
        example,
        inputSource: Object.freeze({
          kind: "example",
          id: example.id,
          title: example.title,
        }),
      });
    },

    async setTypedText(text, { origin = "typed" } = {}) {
      try {
        const units = stringToUtf16Units(text);
        const specimen = createSpecimen({
          id: `${sessionId}-input`,
          revision: nextRevision(),
          kind: "utf16-units",
          origin: "editor-observation",
          data: units,
        });
        return startWithSpecimen({
          specimen,
          example: null,
          inputSource: Object.freeze({ kind: origin }),
        });
      } catch (err) {
        dispatch({
          type: "INPUT_ERROR",
          message:
            err instanceof SpecimenError && err.code === "size-limit-exceeded"
              ? "This text exceeds the 1 MiB input limit."
              : "Could not read that text input.",
        });
        return latestVm;
      }
    },

    async applyInterceptedPaste({ rawPasted, displayStart, displayEnd }) {
      const pasted = String(rawPasted ?? "");
      try {
        let prevUnits;
        let prevMap = state.sourceMap;
        if (state.specimen?.kind === "utf16-units") {
          prevUnits = state.specimen.getUnitsCopy();
        } else {
          prevUnits = stringToUtf16Units(state.sourceMap?.displayText ?? "");
          prevMap = null;
        }
        const nextUnits = spliceBackingUnits(
          prevUnits,
          prevMap,
          displayStart,
          displayEnd,
          pasted,
        );
        const specimen = createSpecimen({
          id: `${sessionId}-input`,
          revision: nextRevision(),
          kind: "utf16-units",
          origin: "editor-observation",
          data: nextUnits,
        });
        return startWithSpecimen({
          specimen,
          example: null,
          inputSource: Object.freeze({
            kind: "pasted",
            preservedCr: /\r/.test(pasted) || Boolean(state.sourceMap?.hasCrLineEndings),
          }),
        });
      } catch (err) {
        dispatch({
          type: "INPUT_ERROR",
          message:
            err instanceof SpecimenError && err.code === "size-limit-exceeded"
              ? "Pasted text exceeds the 1 MiB input limit."
              : "Could not accept the pasted text.",
        });
        return latestVm;
      }
    },

    async loadFile(file) {
      try {
        const rawSpec = await readBoundedFile(file, {
          id: `${sessionId}-file`,
          revision: nextRevision(),
          declaredEncoding: "utf-8",
        });
        const rawBytes = rawSpec.getBytesCopy();
        const detectedEncoding = detectEncodingFromBytes(rawBytes);
        const specimen = createSpecimen({
          id: `${sessionId}-file`,
          revision: nextRevision(),
          kind: "bytes",
          declaredEncoding: detectedEncoding,
          origin: "file",
          originMetadata: rawSpec.originMetadata,
          data: rawBytes,
        });
        return startWithSpecimen({
          specimen,
          example: null,
          inputSource: Object.freeze({
            kind: "file",
            filename: typeof file?.name === "string" ? file.name : "file",
            encoding: detectedEncoding,
            byteLength: rawBytes.byteLength,
          }),
        });
      } catch (err) {
        dispatch({
          type: "INPUT_ERROR",
          message:
            err instanceof SpecimenError && err.code === "size-limit-exceeded"
              ? "File exceeds the 1 MiB inspection cap."
              : "Could not read that file.",
        });
        return latestVm;
      }
    },

    async selectFieldProfile(nextFieldId) {
      if (!capabilities || !policyComposer) return latestVm;
      if (!capabilities.catalogue.fields.some((f) => f.id === nextFieldId)) {
        return latestVm;
      }
      const nextComposer = new PolicyComposerController(capabilities.catalogue);
      nextComposer.selectNamedFieldPreset(nextFieldId, {
        repertoire: compileRepertoireForState(state.repertoire),
        rules: {},
        limits: {},
      });
      const isoClient = makeIsolatedClient();
      const baseCompiled = await enqueueWorkerTask(client, () =>
        nextComposer.compile({ client: isoClient }),
      );
      if (disposed || !baseCompiled?.compiled) {
        return latestVm;
      }
      const nextBaseRules = {};
      for (const row of nextComposer.getRuleRows()) {
        nextBaseRules[row.id] = row.currentAction;
      }
      const evalSeq = state.evalSeq + 1;
      dispatch({
        type: "FIELD_PROFILE_CHANGED",
        evalSeq,
        baseFieldId: nextFieldId,
        baseRules: nextBaseRules,
      });
      if (state.policyDraftError) {
        return latestVm;
      }
      scheduleRun();
      return waitForSettled(evalSeq);
    },

    async setRepertoireMode(mode) {
      const packs = capabilities?.catalogue?.packs ?? [];
      if (mode === "unrestricted") {
        const evalSeq = state.evalSeq + 1;
        dispatch({
          type: "REPERTOIRE_CHANGED",
          evalSeq,
          repertoire: { mode: "unrestricted", packs: [] },
        });
        scheduleRun();
        return waitForSettled(evalSeq);
      }
      const existing = state.repertoire?.packs ?? [];
      const defaultPack =
        packs.find((p) => p.id === "latin@1")?.id ?? packs[0]?.id ?? null;
      const nextPacks =
        existing.length > 0 ? existing : defaultPack ? [defaultPack] : [];
      if (nextPacks.length === 0) {
        dispatch({
          type: "POLICY_DRAFT_INVALID",
          repertoire: { mode: "pack-union", packs: [] },
          message:
            "Choose at least one writing-system pack, or switch to Any writing system.",
        });
        return latestVm;
      }
      const evalSeq = state.evalSeq + 1;
      dispatch({
        type: "REPERTOIRE_CHANGED",
        evalSeq,
        repertoire: { mode: "pack-union", packs: nextPacks },
      });
      scheduleRun();
      return waitForSettled(evalSeq);
    },

    async togglePack(packId, checked) {
      const current = Array.isArray(state.repertoire?.packs)
        ? state.repertoire.packs
        : [];
      const nextSet = new Set(current);
      if (checked) nextSet.add(packId);
      else nextSet.delete(packId);
      const nextPacks = [...nextSet];
      if (nextPacks.length === 0) {
        dispatch({
          type: "POLICY_DRAFT_INVALID",
          repertoire: { mode: "pack-union", packs: [] },
          message:
            "Choose at least one writing-system pack, or switch to Any writing system.",
        });
        return latestVm;
      }
      const evalSeq = state.evalSeq + 1;
      dispatch({
        type: "REPERTOIRE_CHANGED",
        evalSeq,
        repertoire: { mode: "pack-union", packs: nextPacks },
      });
      scheduleRun();
      return waitForSettled(evalSeq);
    },

    async setRuleAction(ruleId, nextAction) {
      const evalSeq = state.evalSeq + 1;
      dispatch({
        type: "POLICY_RULE_CHANGED",
        evalSeq,
        ruleId,
        nextAction,
      });
      if (state.policyDraftError) {
        return latestVm;
      }
      scheduleRun();
      return waitForSettled(evalSeq);
    },

    async resetPolicy() {
      const evalSeq = state.evalSeq + 1;
      dispatch({ type: "POLICY_RESET", evalSeq });
      scheduleRun();
      return waitForSettled(evalSeq);
    },

    async setDisplayWindow(windowStart, { selectMarkerId = undefined } = {}) {
      if (disposed || !state.specimen || !capabilities) return latestVm;
      const targetSeq = state.evalSeq;
      const targetSpecimen = state.specimen;
      dispatch({
        type: "DISPLAY_WINDOW_CHANGED",
        windowStart: Math.max(0, windowStart),
        ...(selectMarkerId ? { selectedMarkerId: selectMarkerId } : {}),
      });
      const nextStart = state.sourceMap?.windowStart ?? 0;
      const rawNextEnd = state.sourceMap?.windowEnd ?? targetSpecimen.length;
      const nextEnd = state.sourceMap?.needsReadOnlyStage
        ? rawNextEnd
        : Math.min(rawNextEnd, nextStart + 16384);
      const anatomyFrame = await fetchAnatomyFrame(targetSpecimen, targetSeq, {
        start: nextStart,
        end: nextEnd,
      });
      if (disposed || targetSeq !== state.evalSeq) return latestVm;
      dispatch({
        type: "DISPLAY_WINDOW_CHANGED",
        windowStart: nextStart,
        anatomyFrame,
        ...(selectMarkerId ? { selectedMarkerId: selectMarkerId } : {}),
      });
      return latestVm;
    },

    selectMarker(markerId, { forceSelect = false, lineIndex = undefined } = {}) {
      const marker = latestVm?.markers?.find((m) => m.id === markerId) ?? null;
      if (marker && marker.inDisplayWindow === false) {
        const nextWinStart = Math.max(0, marker.nativeStart - 160);
        void this.setDisplayWindow(nextWinStart, { selectMarkerId: markerId });
        return;
      }
      const resolvedLine = typeof lineIndex === "number" ? lineIndex : marker?.lineIndex;
      dispatch({ type: "SELECT_MARKER", markerId, forceSelect, lineIndex: resolvedLine });
    },

    clearSelection() {
      dispatch({ type: "CLEAR_SELECTION" });
    },

    setActiveLine(lineIndex, preserveSelection = true) {
      dispatch({ type: "SET_ACTIVE_LINE", lineIndex, preserveSelection });
    },

    setCopied(copied) {
      dispatch({ type: "SET_COPIED", copied });
    },

    dispose() {
      disposed = true;
      listeners.clear();
    },
  };
}
