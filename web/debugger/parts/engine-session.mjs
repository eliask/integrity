/**
 * Shared engine client & per-instance debugger session controller.
 *
 * Pure ES module (zero direct DOM construction). Allows any host page to mount
 * one or many independent debugger part sets sharing a single WebAssembly worker.
 */

import { getShowcaseCase, parseDebuggerFragment } from "../../shared/cases.mjs";
import {
  createSpecimen,
  MAX_SPECIMEN_BYTES,
  MAX_SPECIMEN_UTF16_UNITS,
  parseRawHex,
  readBoundedFile,
  SpecimenError,
} from "../../shared/specimen.mjs";
import { DebuggerWorkerClient } from "../../shared/worker-client.mjs";
import { cleaningRecipe, readCleanReply } from "../cleaning.mjs";
import { deriveEvaluationViewModel } from "../evaluation.mjs";
import { compilePolicyDraft, compilePolicyString } from "../policy.mjs";
import {
  detectEncodingFromBytes,
  detectUtf16WithoutSignature,
  spliceBackingUnits,
  stringToUtf16Units,
} from "../source-map.mjs";
import { describeSizeLimit } from "../present.mjs";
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

/** The field selection that checks no field's requirements: inspection only. */
export const NO_FIELD = "none";
/** Locations a review reply lists; its counts are exact whatever this is. */
const REVIEW_SHOWN = 64;
/** Changes a cleaning reply lists; its total is exact whatever this is. */
const CLEAN_SHOWN = 256;

// The characters the page marks: up to 256 of the original's, leaving out plain spaces and line
// feeds.
const REPORT_OPTIONS_DEFAULT = Object.freeze({
  characters: 256,
  skip_plain_whitespace: true,
});

const utf8DecoderLenient = new TextDecoder("utf-8");

// Plain words for a policy string the engine refused, with the part of it to blame. A link whose
// edition this debugger does not install also says which editions it has, so the reader knows the
// link needs another debugger rather than another policy.
function describeLinkRefusal(input, refusal, installedEditions) {
  // A link with no colon is not a policy string of any form, so the engine's account of what it
  // expected at some position would only confuse.
  if (!String(input).includes(":")) {
    return {
      message:
        "This link holds no valid policy: the text after # is not a policy string, such as one copied from the Field policy box.",
      part: null,
      editions: null,
    };
  }
  const raw = String(refusal.message ?? "").trim() || "the engine refused it";
  const message = `${raw.charAt(0).toUpperCase()}${raw.slice(1)}${/[.:]$/.test(raw) ? "" : "."}`;
  const loc = refusal.location;
  let part = null;
  if (loc?.unit === "utf8-byte" && loc.end > loc.start) {
    const bytes = utf8Encoder.encode(input);
    if (loc.end - loc.start < bytes.length) {
      part = utf8DecoderLenient.decode(bytes.subarray(loc.start, loc.end));
    }
  }
  const editions = refusal.code === "unsupported-edition" ? installedEditions : null;
  return { message, part, editions };
}

// The capabilities of each client's worker, asked for once and shared by its sessions.
const CAPABILITIES = new WeakMap();
let sharedClientSingleton = null;
let sessionSeqCounter = 0;

// Engine errors a reader can act on, shown in the engine's words: a cap a run needed more than,
// and a worker of a newer build than the page.
const READER_ERRORS = new Set(["resource-limit", "incompatible-build"]);

function ensureCapabilities(client) {
  let pending = CAPABILITIES.get(client);
  if (!pending) {
    pending = client.run({ op: "capabilities" }).then((cap) => {
      if (cap.host.kind !== "finished" || cap.response?.status !== "ok") {
        throw new Error(
          READER_ERRORS.has(cap.response?.error?.code)
            ? cap.response.error.message
            : "The text checker failed to start in this browser.",
        );
      }
      return cap.response.operation.capabilities;
    });
    CAPABILITIES.set(client, pending);
  }
  return pending;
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

export function createDebuggerSession(options = {}) {
  sessionSeqCounter += 1;
  const sessionId = options.sessionId ?? `sess-${sessionSeqCounter}`;
  const client = options.client ?? getSharedEngineClient(options);
  const baseFieldId = options.baseFieldId ?? NO_FIELD;
  const initialRuleOverrides = { ...(options.initialRuleOverrides ?? {}) };

  let state = createInitialState({
    baseFieldId,
    ruleOverrides: initialRuleOverrides,
  });
  let latestVm = deriveFirstScreenViewModel(state);
  let capabilities = null;
  let backingRevision = 0;
  // Bumped by every policy edit, so a link restore that finishes later does not undo one.
  let policyEdits = 0;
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

  // The caps of every evaluation: those the engine announces.
  const coreOptions = () => options.coreOptionsOverride ?? capabilities.core_options;

  const resolveCatalogueId = (list, id) => {
    if (!id || id === NO_FIELD) return id;
    const exact = list.find((entry) => entry.id === id);
    if (exact) return exact.id;
    const family = id.split("@")[0];
    return list.find((entry) => entry.id.split("@")[0] === family)?.id ?? id;
  };

  /**
   * The action of every catalogue rule when a policy starts from the preset; with no field, every
   * rule permits.
   */
  const presetRules = (presetId) => {
    const resolved =
      presetId === NO_FIELD
        ? NO_FIELD
        : resolveCatalogueId(capabilities.catalogue.presets, presetId);
    const preset =
      resolved === NO_FIELD
        ? { expansion: {} }
        : capabilities.catalogue.presets.find((p) => p.id === resolved);
    if (!preset) return null;
    const rules = {};
    for (const rule of capabilities.catalogue.rules) {
      rules[rule.id] = preset.expansion[rule.id] ?? "permit";
    }
    return Object.freeze(rules);
  };

  /** The edition a review uses: the policy's, else the newest this engine installs. */
  const reviewEdition = () =>
    state.policy?.edition ?? capabilities.provider.editions.at(-1)?.id ?? null;

  /**
   * The draft of policy `p` (state's policy fields). It lists only the rules whose action
   * differs from the preset's.
   */
  const policyDraft = (p) => {
    const rules = {};
    for (const [ruleId, presetAction] of Object.entries(p.baseRules)) {
      const action = p.ruleOverrides[ruleId] ?? presetAction;
      if (action !== presetAction) rules[ruleId] = action;
    }
    return {
      ...(p.edition ? { edition: p.edition } : {}),
      ...(p.baseFieldId === NO_FIELD ? {} : { preset: p.baseFieldId }),
      rules,
      repertoire:
        p.repertoire?.mode === "pack-union" && p.repertoire.packs?.length > 0
          ? {
              mode: "packs",
              packs: [...p.repertoire.packs],
              ...(p.repertoire.scalars?.length ? { scalars: [...p.repertoire.scalars] } : {}),
            }
          : p.repertoire?.mode === "scalars" && p.repertoire.scalars?.length > 0
            ? { mode: "scalars", scalars: [...p.repertoire.scalars] }
            : { mode: "unrestricted" },
      limits: p.limits,
      // Without a BOM mode of its own the policy keeps the preset's, as text-inspect does.
      ...(p.bom ? { bom: p.bom } : {}),
    };
  };

  /** The engine's reading of a draft: `{ ok: true, policy }` or why not. */
  const compileDraft = (draft) => compilePolicyDraft(client, draft);

  const compileCurrentPolicy = async () => {
    if (
      state.repertoire?.mode === "pack-union" &&
      (!Array.isArray(state.repertoire.packs) || state.repertoire.packs.length === 0)
    ) {
      throw new Error(
        state.policyDraftError ??
          "Choose at least one writing-system pack, or switch to Any writing system.",
      );
    }
    const compiled = await compileDraft(policyDraft(state));
    if (!compiled.ok) {
      throw new Error(
        READER_ERRORS.has(compiled.code) ? compiled.message : "Could not prepare the field policy.",
      );
    }
    return compiled.policy;
  };

  /**
   * The debugger's policy fields for a compiled policy. Its rules are shown as changes to the
   * preset they differ from least, which is the preset itself when the label names one.
   */
  const policyStateFromCompiled = (policy) => {
    let best = null;
    for (const presetId of [NO_FIELD, ...capabilities.catalogue.presets.map((p) => p.id)]) {
      const baseRules = presetRules(presetId);
      const ruleOverrides = {};
      for (const [ruleId, presetAction] of Object.entries(baseRules)) {
        const action = policy.rules[ruleId] ?? "permit";
        if (action !== presetAction) ruleOverrides[ruleId] = action;
      }
      if (!best || Object.keys(ruleOverrides).length < Object.keys(best.ruleOverrides).length) {
        best = {
          baseFieldId: presetId,
          baseRules,
          ruleOverrides,
        };
      }
    }
    return {
      ...best,
      repertoire:
        policy.repertoire.mode === "packs"
          ? {
              mode: "pack-union",
              packs: [...policy.repertoire.packs],
              ...(policy.repertoire.scalars?.length ? { scalars: [...policy.repertoire.scalars] } : {}),
            }
          : policy.repertoire.mode === "scalars"
            ? { mode: "scalars", packs: [], scalars: [...policy.repertoire.scalars] }
            : { mode: "unrestricted", packs: [] },
      limits: policy.limits,
      bom: policy.bom,
      edition: policy.edition,
    };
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

        let review = null;
        try {
          // What deserves attention, under no policy: the page's first answer.
          review = await fetchReview(targetSpecimen, targetSeq);
          if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;
          if (state.policyDraftError || state.policyLinkError) {
            dispatch({ type: "EVAL_SUSPENDED", evalSeq: targetSeq, review });
            continue;
          }

          const policy = await compileCurrentPolicy();
          if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;
          if (policy.pinned !== state.policy?.pinned) {
            dispatch({ type: "POLICY_COMPILED", evalSeq: targetSeq, policy });
          }

          runSeq += 1;
          const myRunId = `${sessionId}-eval-${client.workerEpoch}-${runSeq}`;
          // fetchReview registered the specimen.
          const settled = await client.run({
            op: "evaluate",
            key: {
              run: myRunId,
              specimen: { id: targetSpecimen.id, revision: targetSpecimen.revision },
              interpretation: targetSpecimen.defaultInterpretation,
              policy: policy.pinned,
              core_options: coreOptions(),
              report_options: REPORT_OPTIONS_DEFAULT,
            },
          });
          // A result for a text or policy that has since changed is never shown: the newer run
          // replaces it.
          if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;

          const evaluationVm = deriveEvaluationViewModel(settled);
          if (evaluationVm.status !== "evaluated") {
            // A run past a cap names the cap, and a newer worker asks for a reload; other
            // failures are not the reader's to act on.
            dispatch({
              type: "EVAL_FAILED",
              evalSeq: targetSeq,
              review,
              message: READER_ERRORS.has(evaluationVm.error?.code)
                ? evaluationVm.error.message
                : "Inspection could not finish for this text.",
            });
            continue;
          }

          let acceptedText = null;
          let acceptedReview = null;
          if (evaluationVm.verdictKind === "pass" && evaluationVm.acceptedValue) {
            acceptedText = await readAcceptedText(settled, evaluationVm);
            if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;
            // What the review says of the text the field would store, for its acceptance.
            acceptedReview = await reviewOutput(acceptedText, `accepted-${targetSeq}`);
            if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;
          }

          const winStart = state.sourceMap?.windowStart ?? 0;
          const rawWinEnd = state.sourceMap?.windowEnd ?? targetSpecimen.length;
          const winEnd = state.sourceMap?.needsReadOnlyStage
            ? rawWinEnd
            : Math.min(rawWinEnd, winStart + 16384);
          const anatomyFrame = await fetchAnatomyFrame(targetSpecimen, targetSeq, policy.edition, {
            start: winStart,
            end: winEnd,
          });
          if (disposed || targetSeq !== state.evalSeq || hasQueuedRun) continue;

          dispatch({
            type: "EVAL_SETTLED",
            evalSeq: targetSeq,
            policy,
            review,
            evaluationVm,
            anatomyFrame,
            acceptedText,
            acceptedReview,
          });
          await refreshClean();
        } catch (err) {
          if (disposed || targetSeq !== state.evalSeq) continue;
          dispatch({
            type: "EVAL_FAILED",
            evalSeq: targetSeq,
            review,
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

  /**
   * Cleans the checked text with the chosen steps under its policy, once its check has settled.
   * A reply for an older text, policy or choice of steps is dropped. Nothing is retained in the
   * engine, and a cap the cleaning needs more than comes back as an error, never partial text.
   */
  const refreshClean = async () => {
    const { evalSeq, cleanSeq, specimen, policy } = state;
    if (!specimen || !policy || !capabilities || state.phase !== "ready") return;
    if (state.policyDraftError || state.policyLinkError) return;
    const recipe = cleaningRecipe(policy.edition, state.cleanSteps, state.evaluationVm?.suggestion ?? null);
    if (!recipe) return;
    // The output reviews below register texts of their own, which can push the checked text out
    // of the engine's specimen store; registering it again restores it.
    await client.registerSpecimen(specimen);
    const settled = await client.run({
      op: "clean",
      key: {
        run: `${sessionId}-clean-${client.workerEpoch}-${evalSeq}-${cleanSeq}`,
        specimen: { id: specimen.id, revision: specimen.revision },
        interpretation: specimen.defaultInterpretation,
        policy: policy.pinned,
        recipe,
      },
      core_options: coreOptions(),
      shown: CLEAN_SHOWN,
    });
    if (disposed || evalSeq !== state.evalSeq || cleanSeq !== state.cleanSeq) return;
    const clean = readCleanReply(settled, recipe, state.sourceMap);
    // What the review says of the cleaned text, for the card's verdict and what remains in it.
    const review = clean.error ? null : await reviewOutput(clean.text, `clean-${evalSeq}-${cleanSeq}`);
    if (disposed || evalSeq !== state.evalSeq || cleanSeq !== state.cleanSeq) return;
    dispatch({
      type: "CLEAN_SETTLED",
      evalSeq,
      cleanSeq,
      clean: Object.freeze({ ...clean, review }),
    });
  };

  /**
   * The review result for a text the page produced, such as the text a field would store, as
   * a string; null when there is none, the text is past the input cap or the engine gave none.
   * Each is registered as a new revision of one output specimen.
   */
  const reviewOutput = async (text, tag) => {
    const edition = reviewEdition();
    if (typeof text !== "string" || !edition) return null;
    let specimen;
    try {
      specimen = createSpecimen({
        id: `${sessionId}-output`,
        revision: nextRevision(),
        kind: "utf16-units",
        data: stringToUtf16Units(text),
      });
    } catch (err) {
      if (err instanceof SpecimenError) return null;
      throw err;
    }
    await client.registerSpecimen(specimen);
    const settled = await client.run({
      op: "review",
      key: {
        run: `${sessionId}-review-${tag}-${client.workerEpoch}-r${specimen.revision}`,
        specimen: { id: specimen.id, revision: specimen.revision },
        interpretation: specimen.defaultInterpretation,
      },
      edition,
      medium: "string",
      core_options: coreOptions(),
      shown: REVIEW_SHOWN,
    });
    if (settled.host.kind === "finished" && settled.response?.status === "ok") {
      return settled.response.operation.review;
    }
    return null;
  };

  /**
   * The whole accepted text: with the reply when it fits one page, otherwise read page by page
   * from the run. Null when a read fails, so a cut text is never shown or copied as the value.
   */
  const readAcceptedText = async (settled, evaluationVm) => {
    const val = evaluationVm.acceptedValue;
    const residentId = val.content?.chunks?.[0]?.buffer?.id ?? null;
    const resident = settled.outboundBuffers?.find((b) => b.id === residentId)?.bytes;
    if (resident) return utf8Decoder.decode(resident);

    const length = val.available_ranges?.[0]?.end ?? 0;
    const chunks = [];
    let start = 0;
    while (start < length) {
      const rv = await client.run({
        op: "read-value",
        run: evaluationVm.run,
        value: val.id,
        range: { value: val.id, space: val.primary_space, start, end: length },
        budget: { retained_bytes: "262144", serialized_bytes: "262144", page_items: 1 },
      });
      const end = rv.response?.operation?.page?.value?.items?.[0]?.range?.end;
      const bytes = rv.outboundBuffers?.[0]?.bytes;
      if (rv.host.kind !== "finished" || !bytes || !(end > start)) return null;
      chunks.push(bytes);
      start = end;
    }
    const text = new Uint8Array(chunks.reduce((n, c) => n + c.byteLength, 0));
    let offset = 0;
    for (const chunk of chunks) {
      text.set(chunk, offset);
      offset += chunk.byteLength;
    }
    return utf8Decoder.decode(text);
  };

  /**
   * The review result for a text: the engine's review JSON, whatever its verdict, or null when
   * the engine gave none. A file is reviewed as a file, so its leading byte-order mark is its
   * signature; typed and pasted text as a string.
   */
  const fetchReview = async (specimen, evalSeq) => {
    // The evaluation that follows reads the specimen registered here.
    await client.registerSpecimen(specimen);
    const edition = reviewEdition();
    if (!edition) return null;
    const settled = await client.run({
      op: "review",
      key: {
        run: `${sessionId}-review-${client.workerEpoch}-${evalSeq}`,
        specimen: { id: specimen.id, revision: specimen.revision },
        interpretation: specimen.defaultInterpretation,
      },
      edition,
      medium: state.inputSource?.kind === "file" ? "file" : "string",
      core_options: coreOptions(),
      shown: REVIEW_SHOWN,
    });
    if (settled.host.kind === "finished" && settled.response?.status === "ok") {
      return settled.response.operation.review;
    }
    return null;
  };

  // The anatomy of a text under one edition: the edition of the policy the text was checked with.
  const fetchAnatomyFrame = async (specimen, evalSeq, edition, windowRange = null) => {
    // An output review may have pushed the checked text out of the engine's specimen store.
    await client.registerSpecimen(specimen);
    const start = Math.max(0, windowRange?.start ?? 0);
    const end = Math.min(specimen.length, windowRange?.end ?? specimen.length);
    const settled = await client.run({
      op: "inspect-range",
      key: {
        run: `${sessionId}-anat-${client.workerEpoch}-${evalSeq}-w${start}`,
        specimen: { id: specimen.id, revision: specimen.revision },
        interpretation: specimen.defaultInterpretation,
        analysis_options: { display_scan: "resume-malformed" },
      },
      edition,
      range: {
        value: `val-${specimen.id}-r${specimen.revision}-orig`,
        space: `space-${specimen.id}-r${specimen.revision}-orig`,
        start,
        end,
      },
      budget: {
        retained_bytes: "4194304",
        serialized_bytes: "1048576",
        page_items: 256,
      },
    });
    if (settled.host.kind === "finished" && settled.response?.status === "ok") {
      return settled.response.operation.frame;
    }
    return null;
  };

  const nextRevision = () => {
    backingRevision += 1;
    return String(backingRevision);
  };

  /** Opens file bytes as `encoding`, or as the signature says, else UTF-8, when it is null. */
  const openFileBytes = (rawBytes, filename, encoding) => {
    const chosen = encoding ?? detectEncodingFromBytes(rawBytes);
    const specimen = createSpecimen({
      id: `${sessionId}-file`,
      revision: nextRevision(),
      kind: "bytes",
      declaredEncoding: chosen,
      data: rawBytes,
    });
    return startWithSpecimen({
      specimen,
      example: null,
      inputSource: Object.freeze({
        kind: "file",
        filename,
        encoding: chosen,
        byteLength: rawBytes.byteLength,
        // Read as UTF-8, bytes that look like UTF-16 without a signature say so.
        looksLike: chosen === "utf-8" ? detectUtf16WithoutSignature(rawBytes) : null,
      }),
    });
  };

  const startWithSpecimen = ({ specimen, example, inputSource }) => {
    const evalSeq = state.evalSeq + 1;
    dispatch({
      type: "EVAL_STARTED",
      evalSeq,
      example,
      inputSource,
      specimen,
      policy: state.policy,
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

      // A host names presets and rules by family (`prose`, `direction-overrides`); the session keeps
      // the catalogue's exact IDs from here on.
      const fieldId = resolveCatalogueId(capabilities.catalogue.presets, baseFieldId);
      const ruleOverrides = Object.fromEntries(
        Object.entries(initialRuleOverrides).map(([id, action]) => [
          resolveCatalogueId(capabilities.catalogue.rules, id),
          action,
        ]),
      );
      const baseRules = presetRules(fieldId);
      if (!baseRules) {
        dispatch({
          type: "EVAL_FAILED",
          evalSeq: state.evalSeq,
          message: "Could not prepare the default field policy.",
        });
        return;
      }
      dispatch({
        type: "BOOTSTRAP_READY",
        baseFieldId: fieldId,
        baseRules,
        ruleOverrides,
        ...catalogueStateFromProtocol(capabilities.catalogue),
      });
      if (typeof options.initialFragment === "string" && options.initialFragment !== "") {
        await this.applyFragment(options.initialFragment);
        return;
      }

      if (options.initialPolicyString) {
        await this.applyLinkPolicy(options.initialPolicyString);
      }

      // The page opens on an empty editor unless a host names a text or an example.
      if (options.initialExampleId) {
        await this.selectExample(options.initialExampleId);
      } else {
        await this.setTypedText(options.initialText ?? "", { origin: "initial" });
      }
    },

    async loadShowcaseCase(caseId) {
      if (!capabilities || disposed) return latestVm;
      const sc = getShowcaseCase(caseId);
      if (!sc) {
        dispatch({
          type: "INPUT_ERROR",
          message: `Unknown example case "${caseId}".`,
          inputSource: Object.freeze({ kind: "unknown-case", id: caseId }),
        });
        return latestVm;
      }
      await this.applyLinkPolicy(sc.policy ?? "", { run: false });
      if (disposed) return latestVm;
      const expectedPolicyPinned = sc.policy ? (state.policy?.pinned ?? null) : null;
      const specimen = createSpecimen({
        id: `${sessionId}-case-${sc.id}`,
        revision: nextRevision(),
        kind: "utf16-units",
        data: stringToUtf16Units(sc.text),
      });
      return startWithSpecimen({
        specimen,
        example: null,
        inputSource: Object.freeze({
          kind: "case",
          id: sc.id,
          title: sc.title,
          policy: sc.policy ?? null,
          expectedPolicyPinned,
        }),
      });
    },

    async applyFragment(rawFragment) {
      const parsed = parseDebuggerFragment(rawFragment);
      if (parsed.kind === "case" || parsed.kind === "unknown-case") {
        return this.loadShowcaseCase(parsed.caseId);
      }
      await this.applyLinkPolicy(parsed.policyString);
      if (!state.specimen) {
        if (options.initialExampleId) {
          return this.selectExample(options.initialExampleId);
        }
        return this.setTypedText(options.initialText ?? "", { origin: "initial" });
      }
      return latestVm;
    },

    async selectExample(exampleId) {
      const example =
        CURATED_EXAMPLES.find((ex) => ex.id === exampleId) ?? CURATED_EXAMPLES[0];
      const specimen = createSpecimen({
        id: `${sessionId}-ex-${example.id}`,
        revision: nextRevision(),
        kind: "bytes",
        declaredEncoding: example.declaredEncoding ?? "utf-8",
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
              ? describeSizeLimit({ unit: "units", actual: String(text).length, max: MAX_SPECIMEN_UTF16_UNITS })
              : "Could not read that text input.",
        });
        return latestVm;
      }
    },

    async applyInterceptedPaste({ rawPasted, displayStart, displayEnd }) {
      const pasted = String(rawPasted ?? "");
      let resultUnits = null;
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
        resultUnits = nextUnits.length;
        const specimen = createSpecimen({
          id: `${sessionId}-input`,
          revision: nextRevision(),
          kind: "utf16-units",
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
              ? describeSizeLimit({ unit: "units", actual: resultUnits, max: MAX_SPECIMEN_UTF16_UNITS })
              : "Could not accept the pasted text.",
        });
        return latestVm;
      }
    },

    /**
     * Reads the open file's bytes as another encoding, as `text-inspect --encoding` does: a
     * UTF-16 file with a signature is read as UTF-16 already, and one without says what it
     * looks like, so the reader chooses.
     */
    async setFileEncoding(encoding) {
      const src = state.inputSource;
      if (src?.kind !== "file" || !state.specimen || src.encoding === encoding) return latestVm;
      if (!["utf-8", "utf-16le", "utf-16be"].includes(encoding)) return latestVm;
      return openFileBytes(state.specimen.getBytesCopy(), src.filename, encoding);
    },

    async loadFile(file) {
      try {
        const rawSpec = await readBoundedFile(file, {
          id: `${sessionId}-file`,
          revision: nextRevision(),
          declaredEncoding: "utf-8",
        });
        return openFileBytes(
          rawSpec.getBytesCopy(),
          typeof file?.name === "string" ? file.name : "file",
          null,
        );
      } catch (err) {
        dispatch({
          type: "INPUT_ERROR",
          message:
            err instanceof SpecimenError && err.code === "size-limit-exceeded"
              ? describeSizeLimit({ unit: "bytes", actual: file?.size, max: MAX_SPECIMEN_BYTES })
              : "Could not read that file.",
        });
        return latestVm;
      }
    },

    async selectFieldProfile(requestedFieldId) {
      if (!capabilities) return latestVm;
      const nextFieldId =
        requestedFieldId === NO_FIELD
          ? NO_FIELD
          : resolveCatalogueId(capabilities.catalogue.presets, requestedFieldId);
      const nextBaseRules = presetRules(nextFieldId);
      if (disposed || !nextBaseRules) {
        return latestVm;
      }
      policyEdits += 1;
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
      policyEdits += 1;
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
        packs.find((p) => p.id === "latin-text@1")?.id ?? packs[0]?.id ?? null;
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
      policyEdits += 1;
      const resolvedPackId = capabilities
        ? resolveCatalogueId(capabilities.catalogue.packs, packId)
        : packId;
      const current = Array.isArray(state.repertoire?.packs)
        ? state.repertoire.packs
        : [];
      const nextSet = new Set(current);
      if (checked) nextSet.add(resolvedPackId);
      else nextSet.delete(resolvedPackId);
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

    /** Sets the length limits, `{ unit: { min?, max? } }`; an empty object removes them. */
    async setLimits(limits) {
      policyEdits += 1;
      const evalSeq = state.evalSeq + 1;
      dispatch({ type: "POLICY_LIMITS_CHANGED", evalSeq, limits });
      if (state.policyDraftError) {
        return latestVm;
      }
      scheduleRun();
      return waitForSettled(evalSeq);
    },

    async setRuleAction(ruleId, nextAction) {
      policyEdits += 1;
      const evalSeq = state.evalSeq + 1;
      const resolvedRuleId = capabilities
        ? resolveCatalogueId(capabilities.catalogue.rules, ruleId)
        : ruleId;
      dispatch({
        type: "POLICY_RULE_CHANGED",
        evalSeq,
        ruleId: resolvedRuleId,
        nextAction,
      });
      if (state.policyDraftError) {
        return latestVm;
      }
      scheduleRun();
      return waitForSettled(evalSeq);
    },

    async resetPolicy() {
      policyEdits += 1;
      const evalSeq = state.evalSeq + 1;
      dispatch({ type: "POLICY_RESET", evalSeq });
      scheduleRun();
      return waitForSettled(evalSeq);
    },

    /**
     * Applies the policy that a page link names. An empty string means the link names none,
     * which selects the default field: no field policy, unless the host chose one. Otherwise the engine reads the string; a refused one
     * suspends checking until the policy is edited or reset.
     */
    async applyLinkPolicy(policyString, { run = true } = {}) {
      if (!capabilities || disposed) return latestVm;
      policyEdits += 1;
      const edits = policyEdits;
      const refuse = (refusal) => {
        if (disposed || edits !== policyEdits) return latestVm;
        dispatch({
          type: "POLICY_LINK_REFUSED",
          evalSeq: state.evalSeq + 1,
          input: policyString,
          ...describeLinkRefusal(
            policyString,
            refusal,
            capabilities.provider.editions.map((edition) => edition.id),
          ),
        });
        return latestVm;
      };

      let restored;
      let expected = null;
      if (policyString === "") {
        const baseRules = presetRules(baseFieldId);
        if (!baseRules) return refuse({ message: "the default field policy could not be prepared" });
        restored = {
          baseFieldId,
          baseRules,
          ruleOverrides: {},
          repertoire: { mode: "unrestricted", packs: [] },
          limits: {},
          bom: null,
          edition: null,
        };
      } else {
        expected = await compilePolicyString(client, policyString);
        if (!expected.ok) return refuse(expected);
        restored = policyStateFromCompiled(expected.policy);
        // A link with the preset's own BOM mode restores no BOM setting, so the controls show
        // the preset unchanged.
        const bare = await compileDraft(policyDraft({ ...restored, bom: null }));
        if (disposed || edits !== policyEdits) return latestVm;
        if (bare.ok && bare.policy.pinned === expected.policy.pinned) restored = { ...restored, bom: null };
      }
      // The controls must spell exactly the policy the engine read, or nothing is applied.
      const checked = await compileDraft(policyDraft(restored));
      if (disposed || edits !== policyEdits) return latestVm;
      if (!checked.ok && READER_ERRORS.has(checked.code)) return refuse(checked);
      const check = checked.ok ? checked.policy : null;
      if (!check || (expected && check.pinned !== expected.policy.pinned)) {
        return refuse({ message: "this debugger cannot show that policy exactly" });
      }
      const evalSeq = state.evalSeq + 1;
      dispatch({
        type: "POLICY_RESTORED",
        evalSeq,
        ...restored,
        policy: check,
      });
      // Before the first text is chosen, or when a caller loads a case next, do not run yet.
      if (!run || !state.specimen) return latestVm;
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
      const edition = state.policy?.edition;
      const anatomyFrame = edition
        ? await fetchAnatomyFrame(targetSpecimen, targetSeq, edition, { start: nextStart, end: nextEnd })
        : null;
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

    /**
     * Explains another of the refusal's violations, by its index in the refusal, and selects its
     * marker when it marks a span.
     */
    selectViolation(index, { markerId = null, lineIndex = undefined } = {}) {
      dispatch({ type: "SELECT_VIOLATION", index });
      if (markerId) this.selectMarker(markerId, { forceSelect: true, lineIndex });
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

    /** Turns one cleaning step on or off, and cleans the text again with the steps chosen. */
    async setCleanStep(stepId, checked) {
      const steps = new Set(state.cleanSteps);
      if (checked) steps.add(stepId);
      else steps.delete(stepId);
      dispatch({ type: "CLEAN_STEPS_CHANGED", steps: [...steps] });
      await refreshClean();
    },

    setCleanCopied(copied) {
      dispatch({ type: "SET_CLEAN_COPIED", copied });
    },

    dispose() {
      disposed = true;
      listeners.clear();
    },
  };
}
