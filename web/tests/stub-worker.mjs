// A stand-in engine behind the debugger's real worker handler, so contract tests can drive
// DebuggerWorkerClient without the WebAssembly build. It answers capabilities, register-specimen
// and release-specimen, and refuses every other operation as unsupported. The handler still
// validates every request and response, as it does in the site.
import { PROTOCOL_LIMITS, createSchema } from "../shared/protocol.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";

const ZERO_SHA256 = "0".repeat(64);

export function createStubProviderIdentity(buildId = ZERO_SHA256, artifactSha256 = ZERO_SHA256) {
  return {
    id: "text-policy-debugger-s1-stub",
    adapter: {
      build_id: buildId,
      artifact_sha256: artifactSha256,
    },
    implementation: {
      name: { status: "known", value: "text-policy-debugger-worker-stub" },
      version: { status: "known", value: "0.1.0-s1" },
      artifact_sha256: { status: "unknown", reason: "WASM engine not attached in S1 stub" },
    },
    kind: "pinned-engine",
    algorithms: [],
  };
}

function createStubCapabilities(provider) {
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

function respond(request, body) {
  return {
    response: {
      schema: createSchema(),
      request: request.request,
      worker_epoch: request.worker_epoch,
      buffers: [],
      evidence_records: [],
      ...body,
    },
    buffers: [],
  };
}

function createStubBridge(provider) {
  return {
    handleRequest(request) {
      const op = request.operation;
      if (op.op === "capabilities") {
        return respond(request, {
          status: "ok",
          operation: { op: "capabilities", capabilities: createStubCapabilities(provider) },
        });
      }
      if (op.op === "register-specimen") {
        const spec = op.specimen;
        const valueId = `val-${spec.id}-r${spec.revision}-orig`;
        const spaceId = `space-${spec.id}-r${spec.revision}-orig`;
        return respond(request, {
          status: "ok",
          operation: {
            op: "register-specimen",
            specimen: spec,
            original: {
              id: valueId,
              specimen: { id: spec.id, revision: spec.revision },
              role: "original",
              primary_space: spaceId,
              available_ranges: [{ value: valueId, space: spaceId, start: 0, end: spec.length }],
              extent: "complete",
              content: { kind: "unavailable", reason: "Retained in worker without chunk copy" },
            },
            space: {
              id: spaceId,
              value: valueId,
              unit: spec.kind === "bytes" ? "byte" : "utf16-unit",
              extent: { kind: "complete", length: spec.length },
            },
          },
        });
      }
      if (op.op === "release-specimen") {
        return respond(request, {
          status: "ok",
          operation: { op: "release-specimen", released: op.specimen },
        });
      }
      return respond(request, {
        status: "error",
        op: op.op,
        error: {
          code: "unsupported-capability",
          message: `Operation "${op.op}" requires WASM provider (unavailable in S1 stub)`,
        },
      });
    },
  };
}

/** The site's worker handler over the stub engine; call it with a request, get the response. */
export function createWorkerHandler({ provider = createStubProviderIdentity() } = {}) {
  return createWasmWorkerHandler({ bridge: createStubBridge(provider) });
}
