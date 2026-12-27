/**
 * Bounded Worker RPC client: requests run one at a time in the order sent, each with a
 * disposable copy of its payload and a watchdog that replaces a Worker that does not answer.
 *
 * A reply reaches its caller only if it comes from the current Worker, answers the
 * active request ID with its operation, and names what that request asked about (run,
 * specimen and revision, policy, interpretation). The first Worker's capabilities
 * establish the engine build; every later Worker is started with that build and refuses
 * to start under another, so one page never mixes results of two builds.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  PROTOCOL_LIMITS,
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

/** A module Worker at `workerUrl`, told the build it must be when one is established. */
function defaultWorkerFactory(workerUrl, build) {
  if (typeof globalThis.Worker !== "function") {
    throw new WorkerClientError(
      "worker-unavailable",
      "Global Worker constructor is unavailable; pass a workerFactory in non-browser environments",
    );
  }
  const url = new URL(workerUrl, globalThis.location?.href);
  if (build !== null) url.searchParams.set("build", build);
  return new globalThis.Worker(url, { type: "module" });
}

/** What a reply says it is about: runs, specimens, policies and interpretations. */
function replyBindings(response) {
  const op = response.operation;
  const found = { runs: [], specimens: [], policies: [], interpretations: [] };
  if (op.op === "register-specimen") {
    found.specimens.push(op.specimen);
  } else if (op.op === "read-value") {
    if (op.page.status === "available" || op.page.status === "partial") {
      found.runs.push(op.page.value.reference.run);
      found.specimens.push(op.page.value.reference.specimen);
    }
  } else if (op.op === "review" || op.op === "clean") {
    found.runs.push(op.key.run);
    found.specimens.push(op.key.specimen);
    found.interpretations.push(op.key.interpretation);
    if (op.op === "clean") found.policies.push(op.key.policy);
  } else if (op.op === "inspect-range") {
    const anatomy = op.frame.anatomy;
    if (anatomy?.status === "available" || anatomy?.status === "partial") {
      found.runs.push(anatomy.value.reference.run);
      found.specimens.push(anatomy.value.reference.specimen);
    }
  } else if (op.op === "evaluate") {
    for (const { key } of op.frame.evaluations ?? []) {
      found.runs.push(key.run);
      found.specimens.push(key.specimen);
      found.policies.push(key.policy);
      found.interpretations.push(key.interpretation);
    }
  }
  return found;
}

const sameInterpretation = (a, b) =>
  a?.kind === b?.kind && (a?.encoding ?? null) === (b?.encoding ?? null);

/** Why an `ok` reply is not about what its request asked, or null when it is. */
function bindingMismatch(response, expected) {
  if (response.status !== "ok") return null;
  const found = replyBindings(response);
  if (expected.runId !== undefined && found.runs.some((run) => run !== expected.runId)) {
    return `run-mismatch: expected ${expected.runId}`;
  }
  for (const specimen of found.specimens) {
    if (expected.specimenId !== undefined && specimen.id !== expected.specimenId) {
      return `specimen-mismatch: expected ${expected.specimenId}, got ${specimen.id}`;
    }
    if (expected.specimenRevision !== undefined && specimen.revision !== expected.specimenRevision) {
      return `specimen-revision-mismatch: expected ${expected.specimenRevision}, got ${specimen.revision}`;
    }
  }
  if (expected.policy !== undefined && found.policies.some((policy) => policy !== expected.policy)) {
    return "policy-mismatch: the reply is for another policy";
  }
  if (
    expected.interpretation !== undefined &&
    found.interpretations.some((interp) => !sameInterpretation(interp, expected.interpretation))
  ) {
    return "interpretation-mismatch: the reply is for another interpretation";
  }
  return null;
}

export class DebuggerWorkerClient {
  #workerFactory;
  #workerUrl;
  #limits;
  #watchdogTimeoutMs;
  #clock;
  #worker = null;
  #workerEpoch = 1n;
  #requestSeq = 0n;
  // The engine build the first Worker announced in its capabilities; null until then.
  #build = null;

  #active = null; // { requestId, op, operation, transfer, bindings, watchdogTimer, resolve }
  #queue = [];

  constructor({
    workerUrl = new URL("../debugger/worker.mjs", import.meta.url).href,
    workerFactory = undefined,
    watchdogTimeoutMs = DEFAULT_WATCHDOG_TIMEOUT_MS,
    limits = PROTOCOL_LIMITS,
    clock = undefined,
  } = {}) {
    this.#workerUrl = workerUrl;
    this.#workerFactory = workerFactory ?? ((build) => defaultWorkerFactory(this.#workerUrl, build));
    this.#watchdogTimeoutMs = watchdogTimeoutMs;
    this.#limits = { ...PROTOCOL_LIMITS, ...limits };
    this.#clock = clock ?? {
      setTimeout: (fn, ms) => setTimeout(fn, ms),
      clearTimeout: (id) => clearTimeout(id),
    };
  }

  get workerEpoch() {
    return this.#workerEpoch.toString();
  }

  #ensureWorker() {
    if (this.#worker) {
      return this.#worker;
    }
    const worker = this.#workerFactory(this.#build);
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

  /** What a reply to `operation` must be about. */
  #inferBindings(operation, explicitBindings = {}) {
    const bindings = { ...explicitBindings };
    if (operation.op === "register-specimen") {
      bindings.specimenId ??= operation.specimen.id;
      bindings.specimenRevision ??= operation.specimen.revision;
    } else if (
      operation.op === "evaluate" ||
      operation.op === "inspect-range" ||
      operation.op === "review" ||
      operation.op === "clean"
    ) {
      bindings.runId ??= operation.key.run;
      bindings.specimenId ??= operation.key.specimen.id;
      bindings.specimenRevision ??= operation.key.specimen.revision;
      bindings.interpretation ??= operation.key.interpretation;
      if (operation.op === "evaluate" || operation.op === "clean") bindings.policy ??= operation.key.policy;
    } else if (operation.op === "read-value") {
      bindings.runId ??= operation.run;
    }
    return bindings;
  }

  /**
   * Sends `operation` after every request sent before it; resolves with the settled outcome:
   * `host.kind` "finished" with the reply, or why there is none.
   */
  run(operation, options = {}) {
    return new Promise((resolve) => {
      this.#queue.push({
        op: operation.op,
        operation,
        binaryPayloads: options.binaryPayloads ?? [],
        transfer: options.transfer ?? [],
        bindings: this.#inferBindings(operation, options.bindings),
        timeoutMs: options.timeoutMs ?? this.#watchdogTimeoutMs,
        resolve,
      });
      this.#pumpQueue();
    });
  }

  /**
   * Registers a specimen, transferring only a disposable copy of its payload. The host's
   * specimen is never detached or transferred.
   */
  registerSpecimen(specimen) {
    const { specimen: record, buffer } = specimen.toProtocolRecord();
    return this.run(
      { op: "register-specimen", specimen: record },
      { binaryPayloads: [buffer], transfer: [buffer.buffer] },
    );
  }

  #pumpQueue() {
    if (this.#active === null && this.#queue.length > 0) {
      this.#dispatchTask(this.#queue.shift());
    }
  }

  #dispatchTask(task) {
    const epoch = this.workerEpoch;
    const requestId = this.#nextRequestId();
    const operation = task.operation;

    let envelope;
    try {
      envelope = encodeRequest(
        {
          schema: createSchema(),
          request: requestId,
          worker_epoch: epoch,
          operation,
        },
        { limits: this.#limits },
      );
    } catch (err) {
      task.resolve(
        Object.freeze({
          host: { kind: "worker-failed", reason: `Invalid request envelope: ${err.message}` },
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
      watchdogTimer: null,
    };

    if (task.timeoutMs > 0) {
      active.watchdogTimer = this.#clock.setTimeout(() => {
        if (this.#active === active) {
          this.#terminateAndAdvanceEpoch("Host watchdog timeout exceeded");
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
      this.#terminateWorkerOnly();
      active.resolve(
        Object.freeze({
          host: { kind: "worker-failed", reason: `Worker postMessage failed: ${err.message}` },
          workerEpoch: this.workerEpoch,
          requestId,
        }),
      );
      this.#pumpQueue();
    }
  }

  #clearActiveTimer(task) {
    if (task && task.watchdogTimer !== null) {
      this.#clock.clearTimeout(task.watchdogTimer);
      task.watchdogTimer = null;
    }
  }

  #handleWorkerMessage(sourceWorker, rawPayload) {
    // Ignore messages from already-retired Worker instances.
    if (sourceWorker !== this.#worker) {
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

    // Drop what is not a valid reply, from an earlier worker epoch, to another request than the
    // active one, or for another operation.
    let response;
    try {
      response = decodeResponse(cleanPayload, { limits: this.#limits });
    } catch {
      return;
    }
    if (response.worker_epoch !== this.workerEpoch) {
      return;
    }
    const active = this.#active;
    if (!active || response.request !== active.requestId) {
      return;
    }
    const responseOp = response.status === "ok" ? response.operation.op : response.op;
    if (responseOp !== active.op) {
      return;
    }

    this.#clearActiveTimer(active);
    this.#active = null;

    // The reply answers the active request; it must be about what the request asked, from the
    // build the first Worker announced.
    let failure = bindingMismatch(response, active.bindings);
    if (failure === null && response.status === "ok" && responseOp === "capabilities") {
      const build = response.operation.capabilities.provider.adapter.build_id;
      this.#build ??= build;
      if (build !== this.#build) {
        failure = `build-mismatch: this page started with build ${this.#build}, the worker is ${build}`;
      }
    }
    if (failure !== null) {
      active.resolve(
        Object.freeze({
          host: { kind: "worker-failed", reason: failure },
          workerEpoch: this.workerEpoch,
          requestId: active.requestId,
        }),
      );
      this.#pumpQueue();
      return;
    }

    active.resolve(
      Object.freeze({
        host: { kind: "finished" },
        workerEpoch: this.workerEpoch,
        requestId: active.requestId,
        response,
        outboundBuffers: Object.freeze(outboundBuffers),
      }),
    );
    this.#pumpQueue();
  }

  #handleWorkerFailure(sourceWorker, message) {
    if (sourceWorker !== this.#worker) {
      return;
    }
    const active = this.#active;
    this.#clearActiveTimer(active);
    this.#active = null;

    this.#terminateWorkerOnly();

    if (active) {
      active.resolve(
        Object.freeze({
          host: { kind: "worker-failed", reason: message },
          workerEpoch: this.workerEpoch,
          requestId: active.requestId,
        }),
      );
    }
    this.#pumpQueue();
  }

  /** Ends the current Worker and starts the next epoch's, so no earlier reply is accepted. */
  #terminateWorkerOnly() {
    if (this.#worker) {
      try {
        this.#worker.terminate();
      } catch {
        // Ignore terminate errors on already dead worker.
      }
      this.#worker = null;
    }
    this.#workerEpoch += 1n;
    this.#ensureWorker();
  }

  /** The watchdog: ends the active request's Worker and moves on to queued work. */
  #terminateAndAdvanceEpoch(message) {
    const active = this.#active;
    this.#clearActiveTimer(active);
    this.#active = null;

    this.#terminateWorkerOnly();

    if (active) {
      active.resolve(
        Object.freeze({
          host: { kind: "host-timeout", reason: message },
          workerEpoch: this.workerEpoch,
          requestId: active.requestId,
        }),
      );
    }
    this.#pumpQueue();
  }

  /**
   * Cleanly disposes the Worker without advancing error state.
   */
  dispose() {
    this.#clearActiveTimer(this.#active);
    this.#active = null;
    this.#queue = [];
    if (this.#worker) {
      try {
        this.#worker.terminate();
      } catch {
        // ignore
      }
      this.#worker = null;
    }
  }
}
