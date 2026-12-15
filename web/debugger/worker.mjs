/**
 * Initial S1 module Worker stub for the Integrity Debugger (Protocol 0.1).
 *
 * Handles capability inventory, specimen registration (retained in worker scope
 * per epoch), and fail-closed responses for operations requiring the WASM engine
 * (to be wired in S2/S3).
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { createCoordinateSpace, isValidU64 } from "../shared/coordinates.mjs";
import {
  PROTOCOL_LIMITS,
  ProtocolError,
  VALID_OPS,
  createSchema,
  decodeRequest,
  encodeResponse,
} from "../shared/protocol.mjs";

const ZERO_SHA256 = "0".repeat(64);

export function createStubProviderIdentity(buildId = ZERO_SHA256, artifactSha256 = ZERO_SHA256) {
  return {
    id: "integrity-debugger-s1-stub",
    adapter: {
      build_id: buildId,
      artifact_sha256: artifactSha256,
    },
    implementation: {
      name: { status: "known", value: "integrity-debugger-worker-stub" },
      version: { status: "known", value: "0.1.0-s1" },
      artifact_sha256: { status: "unknown", reason: "WASM engine not attached in S1 stub" },
    },
    kind: "pinned-engine",
    algorithms: [],
  };
}

export function createStubCapabilities(provider = createStubProviderIdentity()) {
  return {
    schema: createSchema(),
    provider,
    capabilities: [
      {
        id: "register-specimen",
        revision: "0.1",
        status: "available",
        input_kinds: ["bytes", "utf16-units"],
        algorithm_ids: [],
        limits: {
          max_input_bytes: String(PROTOCOL_LIMITS.maxInputBytes),
          max_input_utf16_units: String(PROTOCOL_LIMITS.maxInputUtf16Units),
        },
      },
      {
        id: "evaluate",
        revision: "0.1",
        status: "unavailable",
        reason: "WASM policy evaluator not linked in S1 stub",
        input_kinds: ["bytes", "utf16-units", "decoded-text"],
        algorithm_ids: [],
        limits: {},
      },
    ],
  };
}

export function createWorkerHandler({ provider = createStubProviderIdentity() } = {}) {
  const retainedSpecimens = new Map();

  return function handleMessage(rawRequest) {
    let request;
    try {
      request = decodeRequest(rawRequest);
    } catch (err) {
      const code = err instanceof ProtocolError ? "invalid-request" : "internal-error";
      const safeRequestId =
        typeof rawRequest?.request === "string" && rawRequest.request.length > 0
          ? rawRequest.request
          : "unknown-invalid-request";
      const safeEpoch = isValidU64(rawRequest?.worker_epoch) ? rawRequest.worker_epoch : "0";
      const safeOp =
        typeof rawRequest?.operation?.op === "string" && VALID_OPS.includes(rawRequest.operation.op)
          ? rawRequest.operation.op
          : "capabilities";
      const safeMessage =
        typeof err?.message === "string" && err.message.length > 0
          ? err.message
          : "Malformed request";
      const errorEnvelope = {
        schema: createSchema(),
        request: safeRequestId,
        worker_epoch: safeEpoch,
        buffers: [],
        evidence_records: [],
        status: "error",
        op: safeOp,
        error: { code, message: safeMessage },
      };
      try {
        return encodeResponse(errorEnvelope);
      } catch {
        return encodeResponse({
          schema: createSchema(),
          request: "unknown-invalid-request",
          worker_epoch: safeEpoch,
          buffers: [],
          evidence_records: [],
          status: "error",
          op: safeOp,
          error: { code, message: "Malformed request" },
        });
      }
    }

    const op = request.operation;
    const baseEnvelope = {
      schema: createSchema(),
      request: request.request,
      worker_epoch: request.worker_epoch,
      buffers: [],
      evidence_records: [],
    };

    if (op.op === "capabilities") {
      return encodeResponse({
        ...baseEnvelope,
        status: "ok",
        operation: {
          op: "capabilities",
          capabilities: createStubCapabilities(provider),
        },
      });
    }

    if (op.op === "register-specimen") {
      const spec = op.specimen;
      const key = `${spec.id}@${spec.revision}`;
      retainedSpecimens.set(key, spec);

      const valueId = `val-${spec.id}-r${spec.revision}-orig`;
      const spaceId = `space-${spec.id}-r${spec.revision}-orig`;
      const unit = spec.kind === "bytes" ? "byte" : "utf16-unit";
      const span = { value: valueId, space: spaceId, start: 0, end: spec.length };

      const space = createCoordinateSpace({
        id: spaceId,
        value: valueId,
        unit,
        extent: { kind: "complete", length: spec.length },
      });

      const original = {
        id: valueId,
        specimen: { id: spec.id, revision: spec.revision },
        role: "original",
        primary_space: spaceId,
        available_ranges: [span],
        extent: "complete",
        content: { kind: "unavailable", reason: "Retained in worker without chunk copy" },
      };

      return encodeResponse({
        ...baseEnvelope,
        status: "ok",
        operation: {
          op: "register-specimen",
          specimen: spec,
          original,
          space,
        },
      });
    }

    if (op.op === "release-specimen") {
      retainedSpecimens.delete(`${op.specimen.id}@${op.specimen.revision}`);
      return encodeResponse({
        ...baseEnvelope,
        status: "ok",
        operation: {
          op: "release-specimen",
          released: op.specimen,
        },
      });
    }

    return encodeResponse({
      ...baseEnvelope,
      status: "error",
      op: op.op,
      error: {
        code: "unsupported-capability",
        message: `Operation "${op.op}" requires WASM provider (unavailable in S1 stub)`,
      },
    });
  };
}

if (typeof globalThis.self !== "undefined" && typeof globalThis.self.postMessage === "function") {
  const handleMessage = createWorkerHandler();
  globalThis.self.onmessage = (event) => {
    const reply = handleMessage(event.data);
    globalThis.self.postMessage(reply);
  };
}
