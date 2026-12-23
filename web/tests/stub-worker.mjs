// A stand-in engine behind the debugger's real worker handler, so contract tests can drive
// DebuggerWorkerClient without the WebAssembly build. It answers capabilities and
// register-specimen, and refuses every other operation as unsupported. The handler still
// validates every request and response, as it does in the site.
import { createSchema } from "../shared/protocol.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";

const ZERO_SHA256 = "0".repeat(64);

export function createStubProviderIdentity(buildId = ZERO_SHA256, artifactSha256 = ZERO_SHA256) {
  return {
    adapter: { build_id: buildId, artifact_sha256: artifactSha256 },
    editions: [],
  };
}

function createStubCapabilities(provider) {
  return {
    catalogue: { checks: [], packs: [], presets: [], rules: [] },
    core_options: { input_bytes: "1048576", output_bytes: "4194304", storage_bytes: "75563008" },
    provider,
  };
}

function respond(request, body) {
  return {
    response: {
      schema: createSchema(),
      request: request.request,
      worker_epoch: request.worker_epoch,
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
        return respond(request, {
          status: "ok",
          operation: {
            op: "register-specimen",
            specimen: { id: op.specimen.id, revision: op.specimen.revision },
          },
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
