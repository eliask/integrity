/**
 * Bounded Worker RPC client with disposable payload transfer, 1-active + 1-coalesced
 * primary scheduling, secondary diagnostic isolation, Stop/watchdog termination with
 * epoch invalidation & recovery, and multi-field stale-response filtering.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { isValidU64 } from "./coordinates.mjs";
import {
  PROTOCOL_LIMITS,
  ProtocolError,
  createSchema,
  decodeResponse,
  encodeRequest,
} from "./protocol.mjs";

export const DEFAULT_WATCHDOG_TIMEOUT_MS = 5000;

export class WorkerClientError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "WorkerClientError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function defaultWorkerFactory(workerUrl) {
  if (typeof globalThis.Worker !== "function") {
    throw new WorkerClientError(
      "worker-unavailable",
      "Global Worker constructor is unavailable; pass a workerFactory in non-browser environments",
    );
  }
  return new globalThis.Worker(workerUrl, { type: "module" });
}

function extractResponseBindings(response) {
  if (response.status === "error") {
    return { op: response.op, workerEpoch: response.worker_epoch };
  }
  const op = response.operation;
  const info = {
    op: op.op,
    workerEpoch: response.worker_epoch,
    specimenIds: new Set(),
    specimenRevisions: new Set(),
    specimenPairs: [],
    reenteredSpecimen: null,
    runIds: new Set(),
    policyDigests: new Set(),
    providerBuilds: new Set(),
  };

  if (op.op === "capabilities") {
    info.providerBuilds.add(op.capabilities.provider.adapter.build_id);
  } else if (op.op === "register-specimen") {
    info.specimenIds.add(op.specimen.id);
    info.specimenRevisions.add(op.specimen.revision);
    info.specimenPairs.push({ id: op.specimen.id, revision: op.specimen.revision });
  } else if (op.op === "project") {
    info.runIds.add(op.run.run);
  } else if (op.op === "read-value" || op.op === "page") {
    if (op.page.status === "available" || op.page.status === "partial") {
      const ref = op.page.value.reference;
      info.runIds.add(ref.run);
      info.specimenIds.add(ref.specimen.id);
      info.specimenRevisions.add(ref.specimen.revision);
      info.specimenPairs.push({ id: ref.specimen.id, revision: ref.specimen.revision });
    }
  } else if (op.op === "release-run") {
    info.runIds.add(op.released.run);
  } else if (op.op === "release-specimen") {
    info.specimenIds.add(op.released.id);
    info.specimenRevisions.add(op.released.revision);
    info.specimenPairs.push({ id: op.released.id, revision: op.released.revision });
  }

  if (
    op.op === "evaluate" ||
    op.op === "inspect-range" ||
    op.op === "diagnose" ||
    op.op === "reenter-accepted-as-decoded-text"
  ) {
    if (op.op === "reenter-accepted-as-decoded-text") {
      // op.specimen is the newly created decoded-text specimen (new ID and/or revision "1").
      info.reenteredSpecimen = { id: op.specimen.id, revision: op.specimen.revision };
    }
    const frame = op.frame;
    for (const p of frame.providers) {
      info.providerBuilds.add(p.adapter.build_id);
    }
    for (const s of frame.specimens) {
      info.specimenIds.add(s.id);
      info.specimenRevisions.add(s.revision);
      info.specimenPairs.push({ id: s.id, revision: s.revision });
    }
    for (const ak of frame.analysis_runs) {
      info.runIds.add(ak.run);
      info.specimenIds.add(ak.specimen.id);
      info.specimenRevisions.add(ak.specimen.revision);
      info.specimenPairs.push({ id: ak.specimen.id, revision: ak.specimen.revision });
      info.providerBuilds.add(ak.provider.adapter.build_id);
    }
    for (const ev of frame.evaluations) {
      info.runIds.add(ev.key.run);
      info.specimenIds.add(ev.key.specimen.id);
      info.specimenRevisions.add(ev.key.specimen.revision);
      info.specimenPairs.push({ id: ev.key.specimen.id, revision: ev.key.specimen.revision });
      info.policyDigests.add(ev.key.policy.digest);
      info.providerBuilds.add(ev.key.provider.adapter.build_id);
    }
  }

  return info;
}

function checkResponseBindings(response, expectedBindings, currentContext) {
  const actual = extractResponseBindings(response);

  // Check exact match against request-level bindings.
  // For reenter-accepted-as-decoded-text, frame entries may bind to either the input
  // key.specimen OR the newly created decoded-text op.specimen.
  if (actual.op === "reenter-accepted-as-decoded-text") {
    const reentered = actual.reenteredSpecimen;
    for (const pair of actual.specimenPairs ?? []) {
      const matchesInput =
        (expectedBindings.specimenId === undefined || pair.id === expectedBindings.specimenId) &&
        (expectedBindings.specimenRevision === undefined || pair.revision === expectedBindings.specimenRevision);
      const matchesReentered =
        Boolean(reentered) && pair.id === reentered.id && pair.revision === reentered.revision;
      if (!matchesInput && !matchesReentered) {
        return `reenter-specimen-mismatch: unexpected ${pair.id}@${pair.revision}`;
      }
    }
  } else {
    if (expectedBindings.specimenId !== undefined && actual.specimenIds?.size > 0) {
      if (!actual.specimenIds.has(expectedBindings.specimenId)) {
        return `specimen-id-mismatch: expected ${expectedBindings.specimenId}`;
      }
    }
    if (expectedBindings.specimenRevision !== undefined && actual.specimenRevisions?.size > 0) {
      for (const rev of actual.specimenRevisions) {
        if (rev !== expectedBindings.specimenRevision) {
          return `specimen-revision-mismatch: expected ${expectedBindings.specimenRevision}, got ${rev}`;
        }
      }
    }
  }
  if (expectedBindings.runId !== undefined && actual.runIds?.size > 0) {
    if (!actual.runIds.has(expectedBindings.runId)) {
      return `run-id-mismatch: expected ${expectedBindings.runId}`;
    }
  }
  if (expectedBindings.policyOrRunId !== undefined) {
    const hasPolicy = actual.policyDigests?.size > 0;
    const hasRun = actual.runIds?.size > 0;
    if (hasPolicy || hasRun) {
      const matchedPolicy = hasPolicy && actual.policyDigests.has(expectedBindings.policyOrRunId);
      const matchedRun = hasRun && actual.runIds.has(expectedBindings.policyOrRunId);
      if (!matchedPolicy && !matchedRun) {
        return `policy-or-run-mismatch: expected ${expectedBindings.policyOrRunId}`;
      }
    }
  }
  if (expectedBindings.providerBuild !== undefined && actual.providerBuilds?.size > 0) {
    for (const build of actual.providerBuilds) {
      if (build !== expectedBindings.providerBuild) {
        return `provider-build-mismatch: expected ${expectedBindings.providerBuild}, got ${build}`;
      }
    }
  }

  // Also enforce current host context if configured (prevents stale response attachment
  // when host moved to a newer specimen revision or policy while request was in flight,
  // even if the text coincidentally matches!).
  if (currentContext) {
    const revisionToCheck =
      actual.op === "reenter-accepted-as-decoded-text" &&
      expectedBindings.sourceSpecimenRevision !== undefined
        ? expectedBindings.sourceSpecimenRevision
        : expectedBindings.specimenRevision;
    if (
      currentContext.specimenRevision !== undefined &&
      revisionToCheck !== undefined &&
      revisionToCheck !== currentContext.specimenRevision
    ) {
      return `superseded-specimen-revision: response for ${revisionToCheck}, current is ${currentContext.specimenRevision}`;
    }
    if (
      currentContext.runId !== undefined &&
      expectedBindings.runId !== undefined &&
      expectedBindings.runId !== currentContext.runId
    ) {
      return `superseded-run-id: response for ${expectedBindings.runId}, current is ${currentContext.runId}`;
    }
    if (
      currentContext.policyOrRunId !== undefined &&
      expectedBindings.policyOrRunId !== undefined &&
      expectedBindings.policyOrRunId !== currentContext.policyOrRunId
    ) {
      return `superseded-policy-or-run: response for ${expectedBindings.policyOrRunId}, current is ${currentContext.policyOrRunId}`;
    }
    if (
      currentContext.providerBuild !== undefined &&
      expectedBindings.providerBuild !== undefined &&
      expectedBindings.providerBuild !== currentContext.providerBuild
    ) {
      return `superseded-provider-build: response for ${expectedBindings.providerBuild}, current is ${currentContext.providerBuild}`;
    }
  }

  return null;
}

export class DebuggerWorkerClient {
  #workerFactory;
  #workerUrl;
  #limits;
  #watchdogTimeoutMs;
  #worker = null;
  #workerEpoch = 1n;
  #requestSeq = 0n;

  #active = null; // { lane: "primary"|"secondary", requestId, epoch, op, operation, buffers, transfer, bindings, watchdogTimer, resolve }
  #pendingPrimary = null;
  #pendingSecondary = null;

  #currentContext = null;
  #lastPrimaryOutcome = null;
  #retainedHandles = new Map();
  #staleResponsesDropped = 0;
  #dropLog = [];
  #epochHistory = [];

  constructor({
    workerUrl = new URL("../debugger/worker.mjs", import.meta.url).href,
    workerFactory = undefined,
    watchdogTimeoutMs = DEFAULT_WATCHDOG_TIMEOUT_MS,
    limits = PROTOCOL_LIMITS,
  } = {}) {
    this.#workerUrl = workerUrl;
    this.#workerFactory = workerFactory ?? (() => defaultWorkerFactory(this.#workerUrl));
    this.#watchdogTimeoutMs = watchdogTimeoutMs;
    this.#limits = { ...PROTOCOL_LIMITS, ...limits };
  }

  get workerEpoch() {
    return this.#workerEpoch.toString();
  }

  get isBusy() {
    return this.#active !== null;
  }

  get hasPendingPrimary() {
    return this.#pendingPrimary !== null;
  }

  get hasPendingSecondary() {
    return this.#pendingSecondary !== null;
  }

  get lastPrimaryOutcome() {
    return this.#lastPrimaryOutcome;
  }

  get staleResponsesDropped() {
    return this.#staleResponsesDropped;
  }

  get dropLog() {
    return [...this.#dropLog];
  }

  get epochHistory() {
    return [...this.#epochHistory];
  }

  /**
   * Sets the current authoritative host context so responses from an earlier
   * specimen revision, policy/run, or provider build are filtered out even if
   * their text coincidentally matches.
   */
  setCurrentContext(context) {
    if (context === null) {
      this.#currentContext = null;
      return;
    }
    if (context.specimenRevision !== undefined && !isValidU64(context.specimenRevision)) {
      throw new WorkerClientError("invalid-context", "specimenRevision must be a valid U64");
    }
    this.#currentContext = Object.freeze({ ...context });
  }

  /**
   * Checks whether a retained run ref, buffer ref, or page ref belongs to the
   * active worker epoch and has not been invalidated by termination/crash.
   */
  isEpochResourceValid(ref) {
    if (!ref || typeof ref !== "object") return false;
    return ref.worker_epoch === this.workerEpoch;
  }

  trackRetainedHandle(id, kind = "run") {
    this.#retainedHandles.set(id, { id, kind, epoch: this.workerEpoch });
  }

  isHandleActive(id) {
    const entry = this.#retainedHandles.get(id);
    return Boolean(entry && entry.epoch === this.workerEpoch);
  }

  #recordDrop(reason, rawResponse) {
    this.#staleResponsesDropped += 1;
    if (this.#dropLog.length >= 64) {
      this.#dropLog.shift();
    }
    this.#dropLog.push({
      reason,
      workerEpoch: this.workerEpoch,
      responseRequest: rawResponse?.request ?? null,
      responseEpoch: rawResponse?.worker_epoch ?? null,
    });
  }

  #ensureWorker() {
    if (this.#worker) {
      return this.#worker;
    }
    const epochAtSpawn = this.workerEpoch;
    const worker = this.#workerFactory(epochAtSpawn);
    worker.onmessage = (event) => {
      const payload = event && typeof event === "object" && "data" in event ? event.data : event;
      this.#handleWorkerMessage(worker, payload);
    };
    worker.onerror = (event) => {
      const message = event?.message ?? "Worker execution failed";
      this.#handleWorkerFailure(worker, message);
    };
    this.#worker = worker;
    return worker;
  }

  #nextRequestId() {
    this.#requestSeq += 1n;
    return `req-${this.#workerEpoch.toString()}-${this.#requestSeq.toString()}`;
  }

  #inferBindings(operation, explicitBindings = {}) {
    const bindings = { ...explicitBindings };
    if (operation.op === "register-specimen") {
      bindings.specimenId ??= operation.specimen.id;
      bindings.specimenRevision ??= operation.specimen.revision;
    } else if (operation.op === "evaluate" || operation.op === "diagnose" || operation.op === "reenter-accepted-as-decoded-text") {
      if (operation.op === "evaluate" || operation.op === "diagnose") {
        bindings.runId ??= operation.key.run;
      }
      bindings.specimenId ??= operation.key.specimen.id;
      bindings.specimenRevision ??= operation.key.specimen.revision;
      bindings.policyOrRunId ??= operation.key.policy.digest;
      bindings.providerBuild ??= operation.key.provider.adapter.build_id;
    } else if (operation.op === "inspect-range") {
      bindings.specimenId ??= operation.key.specimen.id;
      bindings.specimenRevision ??= operation.key.specimen.revision;
      bindings.runId ??= operation.key.run;
      bindings.providerBuild ??= operation.key.provider.adapter.build_id;
    } else if (operation.op === "project" || operation.op === "read-value" || operation.op === "page" || operation.op === "release-run") {
      bindings.runId ??= operation.run.run;
    } else if (operation.op === "release-specimen") {
      bindings.specimenId ??= operation.specimen.id;
      bindings.specimenRevision ??= operation.specimen.revision;
    }
    return bindings;
  }

  /**
   * Submits a primary operation (1 active + at most 1 coalesced latest pending).
   * If a disposable specimen is supplied, transfers ONLY a cloned payload copy
   * so the host's authoritative specimen stays untouched.
   */
  runPrimary(operation, options = {}) {
    return this.#enqueue("primary", operation, options);
  }

  /**
   * Submits an optional secondary/diagnostic operation (trace, range inspect,
   * page fetch, projection). Preempted by primary work and never overwrites
   * `lastPrimaryOutcome`.
   */
  runSecondary(operation, options = {}) {
    return this.#enqueue("secondary", operation, options);
  }

  /**
   * Transfers ONLY a disposable copy of an ImmutableSpecimen to the Worker.
   * Host authoritative storage is never detached or transferred.
   */
  registerSpecimen(specimen, options = {}) {
    const { specimen: specimenRecord, buffer } = specimen.toProtocolRecord(
      options.bufferId,
      options.contentDigest,
    );
    const enqueue =
      options.lane === "secondary"
        ? (op, opts) => this.runSecondary(op, opts)
        : (op, opts) => this.runPrimary(op, opts);
    return enqueue(
      { op: "register-specimen", specimen: specimenRecord },
      {
        ...options,
        buffers: [specimenRecord.payload.buffer],
        binaryPayloads: [buffer],
        transfer: [buffer.buffer],
        bindings: {
          specimenId: specimen.id,
          specimenRevision: specimen.revision,
          ...(options.bindings ?? {}),
        },
      },
    );
  }

  #enqueue(lane, operation, options = {}) {
    const bindings = this.#inferBindings(operation, options.bindings);
    const buffers = options.buffers ?? [];
    const binaryPayloads = options.binaryPayloads ?? [];
    const transfer = options.transfer ?? [];
    const timeoutMs = options.timeoutMs ?? this.#watchdogTimeoutMs;
    const ignoreCurrentContext = lane === "secondary" && options.ignoreCurrentContext === true;

    return new Promise((resolve) => {
      const task = {
        lane,
        op: operation.op,
        operation,
        buffers,
        binaryPayloads,
        transfer,
        bindings,
        timeoutMs,
        ignoreCurrentContext,
        resolve,
      };

      if (lane === "primary") {
        if (this.#pendingPrimary) {
          // Coalesce: supersede the older waiting primary request immediately.
          this.#pendingPrimary.resolve(
            Object.freeze({
              host: { kind: "superseded", reason: "Coalesced by newer primary request" },
              core: { status: "not-requested", reason: "Superseded before dispatch" },
              workerEpoch: this.workerEpoch,
              requestId: null,
            }),
          );
        }
        this.#pendingPrimary = task;
      } else {
        if (this.#pendingSecondary) {
          this.#pendingSecondary.resolve(
            Object.freeze({
              host: { kind: "superseded", reason: "Coalesced by newer diagnostic request" },
              core: { status: "not-requested", reason: "Superseded before dispatch" },
              workerEpoch: this.workerEpoch,
              requestId: null,
            }),
          );
        }
        this.#pendingSecondary = task;
      }

      this.#pumpQueue();
    });
  }

  #pumpQueue() {
    if (this.#active !== null) {
      return;
    }
    const next = this.#pendingPrimary ?? this.#pendingSecondary;
    if (!next) {
      return;
    }
    if (next === this.#pendingPrimary) {
      this.#pendingPrimary = null;
    } else {
      this.#pendingSecondary = null;
    }
    this.#dispatchTask(next);
  }

  #dispatchTask(task) {
    const epoch = this.workerEpoch;
    const requestId = this.#nextRequestId();

    // Rebind worker_epoch on retained-run operations if needed.
    const operation = structuredCloneWithEpoch(task.operation, epoch);

    let envelope;
    try {
      envelope = encodeRequest(
        {
          schema: createSchema(),
          request: requestId,
          worker_epoch: epoch,
          buffers: task.buffers,
          operation,
        },
        { limits: this.#limits },
      );
    } catch (err) {
      task.resolve(
        Object.freeze({
          host: { kind: "worker-failed", reason: `Invalid request envelope: ${err.message}` },
          core: { status: "failed", reason: err.message },
          workerEpoch: epoch,
          requestId,
          error: err,
        }),
      );
      this.#pumpQueue();
      return;
    }

    const worker = this.#ensureWorker();
    const active = {
      ...task,
      requestId,
      epoch,
      watchdogTimer: null,
    };

    if (task.timeoutMs > 0) {
      active.watchdogTimer = setTimeout(() => {
        if (this.#active === active) {
          this.#terminateAndAdvanceEpoch("deadline", "Host watchdog timeout exceeded");
        }
      }, task.timeoutMs);
    }

    this.#active = active;
    const messagePayload =
      Array.isArray(task.binaryPayloads) && task.binaryPayloads.length > 0
        ? { ...envelope, binaryPayloads: task.binaryPayloads }
        : envelope;
    try {
      worker.postMessage(messagePayload, task.transfer);
    } catch (err) {
      this.#clearActiveTimer(active);
      this.#active = null;
      this.#terminateWorkerOnly("worker-failed", err.message);
      active.resolve(
        Object.freeze({
          host: { kind: "worker-failed", reason: `Worker postMessage failed: ${err.message}` },
          core: { status: "failed", reason: err.message },
          workerEpoch: this.workerEpoch,
          requestId,
        }),
      );
      this.#pumpQueue();
    }
  }

  #clearActiveTimer(task) {
    if (task && task.watchdogTimer !== null) {
      clearTimeout(task.watchdogTimer);
      task.watchdogTimer = null;
    }
  }

  #handleWorkerMessage(sourceWorker, rawPayload) {
    // Ignore messages from already-retired Worker instances.
    if (sourceWorker !== this.#worker) {
      this.#recordDrop("retired-worker-instance", rawPayload);
      return;
    }

    let cleanPayload = rawPayload;
    let outboundBuffers = [];
    if (
      rawPayload &&
      typeof rawPayload === "object" &&
      !Array.isArray(rawPayload) &&
      "outboundBuffers" in rawPayload
    ) {
      const { outboundBuffers: extracted, ...rest } = rawPayload;
      cleanPayload = rest;
      if (Array.isArray(extracted)) {
        outboundBuffers = extracted;
      }
    }

    let response;
    try {
      response = decodeResponse(cleanPayload, { limits: this.#limits });
    } catch (err) {
      this.#recordDrop(`invalid-response-envelope:${err instanceof ProtocolError ? err.code : err.message}`, cleanPayload);
      return;
    }

    // 1. Verify worker_epoch matches current epoch.
    if (response.worker_epoch !== this.workerEpoch) {
      this.#recordDrop(`stale-worker-epoch: expected ${this.workerEpoch}, got ${response.worker_epoch}`, response);
      return;
    }

    // 2. Verify an active request is waiting and requestId matches.
    const active = this.#active;
    if (!active || response.request !== active.requestId) {
      this.#recordDrop(`stale-request-id: expected ${active?.requestId ?? "none"}, got ${response.request}`, response);
      return;
    }

    // 3. Verify reply operation matches pending request operation.
    const responseOp = response.status === "ok" ? response.operation.op : response.op;
    if (responseOp !== active.op) {
      this.#recordDrop(`operation-mismatch: expected ${active.op}, got ${responseOp}`, response);
      return;
    }

    // 4. Verify specimenRevision, policyOrRunId, providerBuild against request & current context.
    const bindingError = checkResponseBindings(
      response,
      active.bindings,
      active.ignoreCurrentContext ? null : this.#currentContext,
    );
    if (bindingError !== null) {
      this.#recordDrop(bindingError, response);
      // This active request itself was invalidated by a newer context; settle as superseded
      // without delivering stale results to the caller as current.
      this.#clearActiveTimer(active);
      this.#active = null;
      active.resolve(
        Object.freeze({
          host: { kind: "superseded", reason: bindingError },
          core: { status: "not-requested", reason: bindingError },
          workerEpoch: this.workerEpoch,
          requestId: active.requestId,
          staleFiltered: true,
        }),
      );
      this.#pumpQueue();
      return;
    }

    this.#clearActiveTimer(active);
    this.#active = null;

    const settled = Object.freeze({
      host: { kind: "finished" },
      workerEpoch: this.workerEpoch,
      requestId: active.requestId,
      response,
      outboundBuffers: Object.freeze(outboundBuffers),
    });

    if (active.lane === "primary" && response.status === "ok") {
      this.#lastPrimaryOutcome = settled;
    }
    active.resolve(settled);
    this.#pumpQueue();
  }

  #handleWorkerFailure(sourceWorker, message) {
    if (sourceWorker !== this.#worker) {
      return;
    }
    const active = this.#active;
    this.#clearActiveTimer(active);
    this.#active = null;

    this.#terminateWorkerOnly("worker-failed", message);

    if (active) {
      active.resolve(
        Object.freeze({
          host: { kind: "worker-failed", reason: message },
          core: { status: "failed", reason: message },
          workerEpoch: this.workerEpoch,
          requestId: active.requestId,
        }),
      );
    }
    this.#pumpQueue();
  }

  #terminateWorkerOnly(reason, detail) {
    const prevEpoch = this.workerEpoch;
    if (this.#worker) {
      try {
        this.#worker.terminate();
      } catch {
        // Ignore terminate errors on already dead worker.
      }
      this.#worker = null;
    }
    this.#workerEpoch += 1n;
    this.#retainedHandles.clear();
    this.#epochHistory.push({
      op: "terminate-worker",
      previousEpoch: prevEpoch,
      worker_epoch: this.workerEpoch,
      reason,
      detail,
    });
    // Recreate clean worker instance ready for subsequent operations.
    this.#ensureWorker();
  }

  #terminateAndAdvanceEpoch(stopReason, message) {
    const active = this.#active;
    this.#clearActiveTimer(active);
    this.#active = null;

    this.#terminateWorkerOnly(stopReason, message);

    const hostKind = stopReason === "deadline" ? "host-timeout" : "host-cancelled";
    if (active) {
      active.resolve(
        Object.freeze({
          host: { kind: hostKind, reason: message },
          core: { status: "incomplete", reason: message },
          workerEpoch: this.workerEpoch,
          requestId: active.requestId,
        }),
      );
    }

    if (stopReason === "user") {
      // Explicit user Stop cancels queued primary & secondary work too.
      if (this.#pendingPrimary) {
        const p = this.#pendingPrimary;
        this.#pendingPrimary = null;
        p.resolve(
          Object.freeze({
            host: { kind: "host-cancelled", reason: message },
            core: { status: "not-requested", reason: message },
            workerEpoch: this.workerEpoch,
            requestId: null,
          }),
        );
      }
      if (this.#pendingSecondary) {
        const s = this.#pendingSecondary;
        this.#pendingSecondary = null;
        s.resolve(
          Object.freeze({
            host: { kind: "host-cancelled", reason: message },
            core: { status: "not-requested", reason: message },
            workerEpoch: this.workerEpoch,
            requestId: null,
          }),
        );
      }
    } else {
      // On watchdog timeout, advance to next queued primary/secondary work on the fresh Worker.
      this.#pumpQueue();
    }
  }

  /**
   * Host Stop action (D22 / T009): terminates the Worker, increments workerEpoch,
   * invalidates all prior handles, recreates a fresh Worker, and returns HostStop record.
   */
  stop(reason = "user") {
    const prevEpoch = this.workerEpoch;
    const msg =
      reason === "deadline"
        ? "Host watchdog timeout exceeded"
        : reason === "superseded"
          ? "Worker terminated due to superseding request"
          : "Terminated by host Stop";
    this.#terminateAndAdvanceEpoch(reason, msg);
    return Object.freeze({
      op: "terminate-worker",
      previous_epoch: prevEpoch,
      worker_epoch: this.workerEpoch,
      reason,
    });
  }

  /**
   * Cleanly disposes the Worker without advancing error state.
   */
  dispose() {
    this.#clearActiveTimer(this.#active);
    this.#active = null;
    this.#pendingPrimary = null;
    this.#pendingSecondary = null;
    if (this.#worker) {
      try {
        this.#worker.terminate();
      } catch {
        // ignore
      }
      this.#worker = null;
    }
    this.#retainedHandles.clear();
  }
}

function structuredCloneWithEpoch(operation, epoch) {
  if (
    operation &&
    typeof operation === "object" &&
    "key" in operation &&
    operation.key &&
    typeof operation.key === "object" &&
    "worker_epoch" in operation.key
  ) {
    return {
      ...operation,
      key: {
        ...operation.key,
        worker_epoch: epoch,
      },
    };
  }
  return operation;
}
