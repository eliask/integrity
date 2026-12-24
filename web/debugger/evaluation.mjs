/**
 * Evaluation view model for the text-policy debugger (Protocol 0.5).
 *
 * Derives what the page shows from a settled Worker evaluation reply: a pass with its accepted
 * value, or a refusal with every violation the engine kept, in order, and how many there are in
 * all. The worker client settles a request as finished only with the reply of the current Worker
 * to that request, naming the run, specimen revision, policy and interpretation the request asked
 * about; the session drops a reply once the text or the policy has changed.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { withEngineWords } from "./present.mjs";

export class EvaluationError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "EvaluationError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function resolveValueRecord(frame, valueId) {
  if (!frame || !Array.isArray(frame.values) || !valueId) return null;
  return frame.values.find((v) => v.id === valueId) ?? null;
}

/**
 * The page's view of a settled evaluation request: `host-terminated` when the worker gave no
 * reply (it failed, timed out or the request was superseded), `rpc-error` with the engine's
 * error, or `evaluated` with the verdict, the accepted value of a pass or the refusal, the ID of
 * the run that holds the result, and the frame.
 */
export function deriveEvaluationViewModel(settled) {
  if (settled.host.kind !== "finished") {
    return Object.freeze({ status: "host-terminated", verdictKind: "host-outcome" });
  }

  const response = settled.response;
  if (response.status !== "ok") {
    return Object.freeze({ status: "rpc-error", verdictKind: "error", error: response.error });
  }

  const frame = response.operation.frame;
  const evaluation = frame.evaluations[0];
  if (!evaluation) {
    throw new EvaluationError("missing-evaluation", "Evaluation response frame contained no EvaluationResult");
  }

  const coreAvail = evaluation.core;
  let verdictKind = "unavailable";
  let acceptedValue = null;
  let refusal = null;
  // The checks the refusal left unrun, as the engine lists them from the policy that refused.
  let checksNotRun = Object.freeze([]);
  // What the engine suggests doing about the refusal, the advice every client gives, and where
  // the decoded text its places count from starts, after a byte-order mark the policy took off.
  let suggestion = null;

  if (coreAvail.status === "available" || coreAvail.status === "partial") {
    const core = coreAvail.value;
    if (core.kind === "pass") {
      verdictKind = "pass";
      acceptedValue = resolveValueRecord(frame, core.accepted);
    } else if (core.kind === "refuse") {
      verdictKind = "refuse";
      // The stage that failed, the exact count per rule, repertoire, limit or encoding, and the
      // first violations in order: by location, then in catalogue order.
      const { at, counts, violations } = core.refusal;
      refusal = Object.freeze({
        at,
        counts: Object.freeze([...counts]),
        violations: withEngineWords(violations.items, core.described),
        total: violations.total,
        truncated: violations.truncated,
      });
      checksNotRun = Object.freeze([...core.checks_not_run]);
      suggestion = core.suggestion
        ? Object.freeze({ ...core.suggestion, signatureEnd: core.ingress.consumed_signature?.[1] ?? 0 })
        : null;
    }
  }

  return Object.freeze({
    status: "evaluated",
    verdictKind,
    run: evaluation.key.run,
    acceptedValue,
    refusal,
    checksNotRun,
    suggestion,
    frame,
  });
}
