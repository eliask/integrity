/**
 * Comparative investigation controller & bounded UTF-8 diff engine for the
 * Integrity Debugger (`text-policy` Protocol 0.1, S5).
 *
 * Implements:
 * - Policy A vs Policy B comparison (`comparePolicies`)
 * - Input A vs Input B 4-valued matrix comparison (`compareInputs`)
 * - Bounded work budget monotonicity scrubber (`scrubWorkBudget`, <= 16 points)
 *
 * All runs execute on `DebuggerWorkerClient.runSecondary(...)` with monotonic
 * `cmp-<epoch>-<seq>` run IDs and `#generation` + `workerEpoch` + context
 * cancellation guards, leaving primary evaluation state untouched.
 *
 * Pure vanilla ES module — zero external, bundler, or Node-only dependencies.
 */

import { isValidU64 } from "../shared/coordinates.mjs";
import { MAX_SPECIMEN_BYTES, createSpecimen, validateInterpretation } from "../shared/specimen.mjs";
import {
  PROTOCOL_LIMITS,
  validateCatalogue,
  validateCoreBudget,
  validatePolicyIdentity,
  validateProviderIdentity,
} from "../shared/protocol.mjs";
import {
  MAX_POLICY_DOCUMENT_BYTES,
  PolicyComposerController,
  buildPolicyDocumentFromDraft,
  parseRawPolicyJsonDraft,
} from "./policy.mjs";
import { deriveEvaluationViewModel } from "./evaluation.mjs";
import { AUTO_CORE_BUDGET } from "./budget.mjs";

export const MAX_SCRUB_POINTS = 16;
export const MAX_DIFF_LINES = 256;
export const MAX_DIFF_CHARS = 4096;
export const MAX_DIFF_SCAN_BYTES = 16384;
export const MAX_OUTPUT_READ_BYTES = 65536;

export const DEFAULT_COMPARE_REPORT_OPTIONS = Object.freeze({
  counts: true,
  refused_candidate: true,
  edit_map: true,
  findings: 64,
  observations: 64,
});

const utf8Decoder = new TextDecoder("utf-8", { fatal: false });

export class CompareError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "CompareError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

export function bytesEqual(a, b) {
  if (!(a instanceof Uint8Array) || !(b instanceof Uint8Array)) return false;
  if (a.byteLength !== b.byteLength) return false;
  for (let i = 0; i < a.byteLength; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

export function findFirstDiffByteOffset(a, b) {
  if (!(a instanceof Uint8Array) || !(b instanceof Uint8Array)) return null;
  const minLen = Math.min(a.byteLength, b.byteLength);
  for (let i = 0; i < minLen; i += 1) {
    if (a[i] !== b[i]) return i;
  }
  return a.byteLength === b.byteLength ? null : minLen;
}

function escapeLineControls(str) {
  let out = "";
  for (let i = 0; i < str.length; ) {
    const cp = str.codePointAt(i);
    const step = cp > 0xffff ? 2 : 1;
    if (cp === 0x0d) {
      out += "\\r";
    } else if (cp === 0x09) {
      out += "\\t";
    } else if (cp < 0x20 || cp === 0x7f || (cp >= 0x80 && cp <= 0x9f)) {
      out += `\\u{${cp.toString(16).toUpperCase()}}`;
    } else {
      out += str.slice(i, i + step);
    }
    i += step;
  }
  return out;
}

function splitEscapedLines(bytes) {
  const truncatedBytes = bytes.byteLength > MAX_DIFF_SCAN_BYTES;
  const bounded = truncatedBytes ? bytes.subarray(0, MAX_DIFF_SCAN_BYTES) : bytes;
  const decoded = utf8Decoder.decode(bounded);
  const rawLines = decoded.split("\n");
  const lines = rawLines.map(escapeLineControls);
  return { lines, truncatedBytes };
}

function computeBoundedLineHunk(leftMid, rightMid) {
  const m = leftMid.length;
  const n = rightMid.length;
  if (m === 0 && n === 0) return [];
  if (m * n > 4096) {
    const out = [];
    for (const line of leftMid) out.push(`- ${line}`);
    for (const line of rightMid) out.push(`+ ${line}`);
    return out;
  }

  // Small bounded LCS table (<= 4096 cells)
  const dp = Array.from({ length: m + 1 }, () => new Uint16Array(n + 1));
  for (let i = m - 1; i >= 0; i -= 1) {
    for (let j = n - 1; j >= 0; j -= 1) {
      if (leftMid[i] === rightMid[j]) {
        dp[i][j] = dp[i + 1][j + 1] + 1;
      } else {
        dp[i][j] = dp[i + 1][j] >= dp[i][j + 1] ? dp[i + 1][j] : dp[i][j + 1];
      }
    }
  }
  const out = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (leftMid[i] === rightMid[j]) {
      out.push(`  ${leftMid[i]}`);
      i += 1;
      j += 1;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      out.push(`- ${leftMid[i]}`);
      i += 1;
    } else {
      out.push(`+ ${rightMid[j]}`);
      j += 1;
    }
  }
  while (i < m) {
    out.push(`- ${leftMid[i]}`);
    i += 1;
  }
  while (j < n) {
    out.push(`+ ${rightMid[j]}`);
    j += 1;
  }
  return out;
}

/**
 * Bounded UTF-8 syntactic diff (<= 256 lines / <= 4096 chars, explicit truncation flag).
 * Never uses quadratic LCS on large inputs and never pretends to be a provenance map.
 */
export function computeBoundedUtf8Diff(
  leftBytes,
  rightBytes,
  { maxLines = MAX_DIFF_LINES, maxChars = MAX_DIFF_CHARS } = {},
) {
  const left = leftBytes instanceof Uint8Array ? leftBytes : new Uint8Array(0);
  const right = rightBytes instanceof Uint8Array ? rightBytes : new Uint8Array(0);
  const firstDiffByteOffset = findFirstDiffByteOffset(left, right);

  if (firstDiffByteOffset === null) {
    return Object.freeze({
      available: true,
      equal: true,
      truncated: false,
      truncationReason: null,
      firstDiffByteOffset: null,
      leftByteLength: left.byteLength,
      rightByteLength: right.byteLength,
      lines: Object.freeze([]),
      text: "",
      note: "Exact UTF-8 byte match (syntactic diff).",
    });
  }

  const leftParsed = splitEscapedLines(left);
  const rightParsed = splitEscapedLines(right);
  const leftLines = leftParsed.lines;
  const rightLines = rightParsed.lines;

  let prefix = 0;
  const minLines = Math.min(leftLines.length, rightLines.length);
  while (prefix < minLines && leftLines[prefix] === rightLines[prefix]) {
    prefix += 1;
  }

  let suffix = 0;
  while (
    suffix < minLines - prefix &&
    leftLines[leftLines.length - 1 - suffix] === rightLines[rightLines.length - 1 - suffix]
  ) {
    suffix += 1;
  }

  const leftMid = leftLines.slice(prefix, leftLines.length - suffix);
  const rightMid = rightLines.slice(prefix, rightLines.length - suffix);

  const rawDiffLines = [];
  if (prefix > 0) {
    rawDiffLines.push(`@@ -${prefix + 1},${leftMid.length} +${prefix + 1},${rightMid.length} @@`);
    if (prefix >= 1) {
      rawDiffLines.push(`  ${leftLines[prefix - 1]}`);
    }
  }
  rawDiffLines.push(...computeBoundedLineHunk(leftMid, rightMid));
  if (suffix > 0) {
    rawDiffLines.push(`  ${leftLines[leftLines.length - suffix]}`);
  }

  const boundedLines = [];
  let totalChars = 0;
  let hitLineCap = false;
  let hitCharCap = false;

  for (const line of rawDiffLines) {
    if (boundedLines.length >= maxLines) {
      hitLineCap = true;
      break;
    }
    const extraSep = boundedLines.length > 0 ? 1 : 0;
    if (totalChars + extraSep + line.length > maxChars) {
      const remaining = maxChars - totalChars - extraSep;
      if (remaining > 0) {
        boundedLines.push(line.slice(0, remaining));
        totalChars += extraSep + remaining;
      }
      hitCharCap = true;
      break;
    }
    boundedLines.push(line);
    totalChars += extraSep + line.length;
  }

  const truncated =
    leftParsed.truncatedBytes ||
    rightParsed.truncatedBytes ||
    hitLineCap ||
    hitCharCap;

  const reasons = [];
  if (leftParsed.truncatedBytes || rightParsed.truncatedBytes) {
    reasons.push(`scan capped at ${MAX_DIFF_SCAN_BYTES} bytes per side`);
  }
  if (hitLineCap) reasons.push(`line cap ${maxLines}`);
  if (hitCharCap) reasons.push(`char cap ${maxChars}`);

  return Object.freeze({
    available: true,
    equal: false,
    truncated,
    truncationReason: reasons.length > 0 ? reasons.join("; ") : null,
    firstDiffByteOffset,
    leftByteLength: left.byteLength,
    rightByteLength: right.byteLength,
    lines: Object.freeze(boundedLines),
    text: boundedLines.join("\n"),
    note: "Syntactic UTF-8 diff only; not a provenance map.",
  });
}

export async function compilePolicySecondary(
  client,
  document,
  parseLimits = { max_input_bytes: MAX_POLICY_DOCUMENT_BYTES, max_depth: PROTOCOL_LIMITS.maxJsonDepth },
) {
  const settled = await client.runSecondary(
    {
      op: "compile-policy",
      document,
      parse_limits: parseLimits,
    },
    { ignoreCurrentContext: true },
  );

  if (settled.host.kind !== "finished") {
    return Object.freeze({
      compiled: false,
      host: settled.host,
      error: {
        kind: "host-terminated",
        code: settled.host.kind,
        message: settled.host.reason,
      },
    });
  }

  const response = settled.response;
  if (!response || response.status !== "ok") {
    return Object.freeze({
      compiled: false,
      host: settled.host,
      error: {
        kind: "rpc-error",
        code: response?.error?.code ?? "unknown",
        message: response?.error?.message ?? "compile-policy RPC failed",
      },
    });
  }

  const res = response.operation.result;
  if (res.kind !== "compiled") {
    return Object.freeze({
      compiled: false,
      host: settled.host,
      error: {
        kind: "invalid",
        code: res.code,
        message: res.message,
        location: res.location ?? null,
      },
    });
  }

  validatePolicyIdentity(res.policy);
  return Object.freeze({
    compiled: true,
    host: settled.host,
    policy: res.policy,
  });
}

export async function extractEvaluationOutputBytes(client, settled, viewModel) {
  if (!viewModel || viewModel.status !== "evaluated") {
    return Object.freeze({ role: "none", bytes: null, byteLength: null, reason: viewModel?.compactVerdict ?? "Not evaluated" });
  }

  let targetVal = null;
  let role = "none";
  if (viewModel.verdictKind === "pass" && viewModel.acceptedOutput?.value) {
    targetVal = viewModel.acceptedOutput.value;
    role = "accepted";
  } else if (viewModel.verdictKind === "refuse" && viewModel.refusedCandidate?.value) {
    targetVal = viewModel.refusedCandidate.value;
    role = "refused-candidate";
  } else if (viewModel.verdictKind === "refuse") {
    return Object.freeze({
      role: "none",
      bytes: null,
      byteLength: null,
      reason: viewModel.refusedCandidate?.reason ?? "Refused candidate unavailable",
    });
  } else {
    return Object.freeze({
      role: "none",
      bytes: null,
      byteLength: null,
      reason: viewModel.incompleteSummary?.note ?? "No output (incomplete)",
    });
  }

  const residentBufId = targetVal.content?.chunks?.[0]?.buffer?.id ?? null;
  if (residentBufId && Array.isArray(settled?.outboundBuffers)) {
    const found = settled.outboundBuffers.find((b) => b.id === residentBufId);
    if (found?.bytes instanceof Uint8Array) {
      return Object.freeze({
        role,
        bytes: found.bytes,
        byteLength: found.bytes.byteLength,
        truncatedRead: false,
        reason: null,
      });
    }
  }

  const totalLen = targetVal.available_ranges?.[0]?.end ?? 0;
  if (totalLen === 0) {
    return Object.freeze({
      role,
      bytes: new Uint8Array(0),
      byteLength: 0,
      complete: true,
      truncatedRead: false,
      reason: null,
    });
  }

  if (totalLen > MAX_SPECIMEN_BYTES) {
    return Object.freeze({
      role,
      bytes: null,
      byteLength: totalLen,
      complete: false,
      truncatedRead: true,
      reason: `Output byte length ${totalLen} exceeds comparison read cap (${MAX_SPECIMEN_BYTES} B).`,
    });
  }

  if (viewModel.bindings?.runId && client) {
    const combined = new Uint8Array(totalLen);
    let offset = 0;
    while (offset < totalLen) {
      const readEnd = Math.min(totalLen, offset + MAX_OUTPUT_READ_BYTES);
      const rv = await client.runSecondary(
        {
          op: "read-value",
          run: { run: viewModel.bindings.runId, worker_epoch: viewModel.bindings.workerEpoch },
          value: targetVal.id,
          range: { value: targetVal.id, space: targetVal.primary_space, start: offset, end: readEnd },
          query: `q-cmp-read-${offset}`,
          budget: {
            work: "131072",
            retained_bytes: "262144",
            serialized_bytes: "262144",
            events: 0,
            page_items: 16,
          },
        },
        { ignoreCurrentContext: true },
      );
      if (rv.host.kind !== "finished" || rv.response?.status !== "ok" || !(rv.outboundBuffers?.length > 0)) {
        return Object.freeze({
          role,
          bytes: null,
          byteLength: totalLen,
          complete: false,
          truncatedRead: true,
          reason: `Output read-value failed at offset ${offset}: ${rv.response?.error?.message ?? rv.host.reason}`,
        });
      }
      const chunk = rv.outboundBuffers[0].bytes;
      const expectedChunkLen = readEnd - offset;
      if (!(chunk instanceof Uint8Array) || chunk.byteLength === 0 || offset + chunk.byteLength > totalLen) {
        return Object.freeze({
          role,
          bytes: null,
          byteLength: totalLen,
          complete: false,
          truncatedRead: true,
          reason: `Output read-value returned inconsistent chunk at offset ${offset}.`,
        });
      }
      combined.set(chunk, offset);
      offset += chunk.byteLength;
      if (chunk.byteLength < expectedChunkLen) {
        return Object.freeze({
          role,
          bytes: null,
          byteLength: totalLen,
          complete: false,
          truncatedRead: true,
          reason: `Output read-value returned partial chunk (${chunk.byteLength} < ${expectedChunkLen}) at offset ${offset - chunk.byteLength}.`,
        });
      }
    }
    return Object.freeze({
      role,
      bytes: combined,
      byteLength: totalLen,
      complete: true,
      truncatedRead: false,
      reason: null,
    });
  }

  return Object.freeze({
    role,
    bytes: null,
    byteLength: totalLen,
    complete: false,
    truncatedRead: totalLen > 0,
    reason: "Output bytes unavailable",
  });
}

export async function releaseSecondaryRun(client, runId, workerEpoch) {
  if (!client || !runId || !workerEpoch || client.workerEpoch !== workerEpoch) return;
  try {
    await client.runSecondary(
      { op: "release-run", run: { run: runId, worker_epoch: workerEpoch } },
      { ignoreCurrentContext: true },
    );
  } catch {
    // Best-effort cleanup of secondary run cache
  }
}

export async function releaseSecondarySpecimen(client, specimenRef, workerEpoch) {
  if (!client || !specimenRef || client.workerEpoch !== workerEpoch) return;
  try {
    await client.runSecondary(
      { op: "release-specimen", specimen: { id: specimenRef.id, revision: specimenRef.revision } },
      { ignoreCurrentContext: true },
    );
  } catch {
    // Best-effort cleanup of temporary secondary specimen
  }
}

export function formatRefusalTupleLabel(refusalSummary) {
  if (!refusalSummary) return null;
  const t = refusalSummary.target;
  const targetStr =
    t.kind === "rule"
      ? `rule(${t.id})`
      : t.kind === "repertoire"
        ? "repertoire"
        : t.kind === "absent"
          ? "absent"
          : `${t.kind}(${t.unit}=${t.bound})`;
  return `${refusalSummary.class} -> ${targetStr}${refusalSummary.cause ? ` [${refusalSummary.cause}]` : ""}`;
}

function summarizeRunSide(viewModel, policy, outputInfo) {
  const usageVal =
    viewModel.usage?.status === "available" || viewModel.usage?.status === "partial"
      ? viewModel.usage.value
      : null;
  const mandatoryWork = usageVal?.mandatory_work ?? null;
  const optionalWork =
    usageVal?.optional_work?.status === "available" ? usageVal.optional_work.value : null;
  const peakWorkingStorageBytes =
    usageVal?.peak_working_storage_bytes?.status === "available"
      ? usageVal.peak_working_storage_bytes.value
      : null;
  const repairCount =
    viewModel.verdictKind === "pass"
      ? viewModel.frame?.ledgers?.[0]?.items?.length ?? 0
      : null;

  return Object.freeze({
    runId: viewModel.bindings?.runId ?? null,
    policy: policy
      ? Object.freeze({
          digest: policy.digest,
          field: policy.field,
          core: policy.core,
          schema: policy.schema,
          edition: policy.edition,
          canonical_document: policy.canonical_document,
        })
      : null,
    verdictKind: viewModel.verdictKind,
    compactVerdict: viewModel.compactVerdict,
    refusal: viewModel.refusalSummary ?? null,
    refusalTupleLabel: formatRefusalTupleLabel(viewModel.refusalSummary),
    incomplete: viewModel.incompleteSummary ?? null,
    usage: Object.freeze({
      mandatoryWork,
      optionalWork,
      peakWorkingStorageBytes,
      outputBytes: outputInfo.byteLength !== null ? String(outputInfo.byteLength) : null,
    }),
    repairCount,
    outputRole: outputInfo.role,
    outputBytes: outputInfo.bytes,
    outputByteLength: outputInfo.byteLength,
    outputComplete:
      outputInfo.bytes instanceof Uint8Array &&
      !outputInfo.truncatedRead &&
      (outputInfo.byteLength === null || outputInfo.bytes.byteLength === outputInfo.byteLength),
    outputTruncated: Boolean(outputInfo.truncatedRead),
    outputReason: outputInfo.reason,
  });
}

function signedBigIntDelta(aStr, bStr) {
  if (!isValidU64(aStr) || !isValidU64(bStr)) return null;
  const diff = BigInt(bStr) - BigInt(aStr);
  if (diff > 0n) return `+${diff.toString()}`;
  return diff.toString();
}

function isPolicyIdentityShape(obj) {
  return Boolean(
    obj &&
    typeof obj === "object" &&
    typeof obj.canonical_document === "string" &&
    typeof obj.digest === "string" &&
    typeof obj.core === "string" &&
    typeof obj.schema === "string" &&
    obj.edition &&
    typeof obj.edition.id === "string",
  );
}

/**
 * Isolated secondary comparative investigation controller.
 * Never mutates primary evaluation state or `EvaluationController`.
 */
export class CompareController {
  #client;
  #cmpSeq = 0n;
  #generation = 0n;
  #latestPolicyComparison = null;
  #latestInputComparison = null;
  #latestBudgetScrub = null;
  #staleReason = null;

  constructor(workerClient) {
    if (!workerClient || typeof workerClient.runSecondary !== "function") {
      throw new CompareError("missing-client", "DebuggerWorkerClient is required");
    }
    this.#client = workerClient;
  }

  get generation() {
    return this.#generation;
  }

  get latestPolicyComparison() {
    return this.#withStaleFlag(this.#latestPolicyComparison);
  }

  get latestInputComparison() {
    return this.#withStaleFlag(this.#latestInputComparison);
  }

  get latestBudgetScrub() {
    return this.#withStaleFlag(this.#latestBudgetScrub);
  }

  #withStaleFlag(record) {
    if (!record) return null;
    if (!this.#staleReason || record.stale) return record;
    return Object.freeze({
      ...record,
      stale: true,
      staleReason: this.#staleReason,
    });
  }

  clear() {
    this.#generation += 1n;
    this.#latestPolicyComparison = null;
    this.#latestInputComparison = null;
    this.#latestBudgetScrub = null;
    this.#staleReason = null;
  }

  markStale(reason = "Active specimen, interpretation, or policy changed") {
    this.#staleReason = reason;
  }

  #nextRunId(prefix = "cmp") {
    this.#cmpSeq += 1n;
    return `${prefix}-${this.#client.workerEpoch}-${this.#cmpSeq.toString()}`;
  }

  #isCancelled(genAtStart, epochAtStart, guard) {
    return (
      genAtStart !== this.#generation ||
      this.#client.workerEpoch !== epochAtStart ||
      (typeof guard === "function" && guard())
    );
  }

  async #resolvePolicy(target, { catalogue }) {
    if (isPolicyIdentityShape(target)) {
      validatePolicyIdentity(target);
      return Object.freeze({ compiled: true, policy: target });
    }
    if (!target || typeof target !== "object") {
      return Object.freeze({
        compiled: false,
        error: { kind: "invalid", code: "invalid-policy-target", message: "Policy target is required" },
      });
    }

    let document;
    if (target.kind === "document") {
      const parsed = parseRawPolicyJsonDraft(target.document);
      if (!parsed.ok) {
        return Object.freeze({
          compiled: false,
          error: { kind: "invalid", code: parsed.code, message: parsed.message, location: parsed.location ?? null },
        });
      }
      document = parsed.document;
    } else {
      if (!catalogue) {
        throw new CompareError("missing-catalogue", "Provider catalogue is required to build policy preset/recipe/draft");
      }
      validateCatalogue(catalogue);
      const composer = new PolicyComposerController(catalogue);
      if (target.kind === "field") {
        composer.selectNamedFieldPreset(target.fieldId, {
          repertoire: target.repertoire ?? { mode: "unrestricted" },
          rules: target.rules ?? {},
          limits: target.limits ?? {},
        });
        document = buildPolicyDocumentFromDraft(composer.draft, catalogue);
      } else if (target.kind === "recipe") {
        composer.applyRecipe(target.recipeId);
        document = buildPolicyDocumentFromDraft(composer.draft, catalogue);
      } else if (target.kind === "draft") {
        document = buildPolicyDocumentFromDraft(target.draft, catalogue);
      } else {
        return Object.freeze({
          compiled: false,
          error: { kind: "invalid", code: "unknown-policy-target", message: `Unsupported policy target kind: ${String(target.kind)}` },
        });
      }
    }

    return compilePolicySecondary(this.#client, document);
  }

  async #evaluateSecondary({
    specimen,
    interpretation,
    policy,
    provider,
    coreBudget,
    reportOptions,
    analysisOptions,
    prefix = "cmp",
    releaseAfter = true,
  }) {
    const epochAtStart = this.#client.workerEpoch;
    const runId = this.#nextRunId(prefix);
    const key = {
      run: runId,
      worker_epoch: epochAtStart,
      specimen: { id: specimen.id, revision: specimen.revision },
      interpretation,
      provider,
      analysis_options: analysisOptions,
      policy,
      core_budget: coreBudget,
      report_options: reportOptions,
    };

    const settled = await this.#client.runSecondary(
      { op: "evaluate", key },
      { ignoreCurrentContext: true },
    );

    const viewModel = deriveEvaluationViewModel({
      settled,
      expectedContext: {
        specimenId: specimen.id,
        specimenRevision: specimen.revision,
        interpretation,
        policyDigest: policy.digest,
        providerBuild: provider.adapter.build_id,
      },
      policyIsStale: false,
      workerEpoch: this.#client.workerEpoch,
    });

    const outputInfo = await extractEvaluationOutputBytes(this.#client, settled, viewModel);

    if (releaseAfter && viewModel.status === "evaluated" && viewModel.bindings?.runId) {
      await releaseSecondaryRun(this.#client, viewModel.bindings.runId, viewModel.bindings.workerEpoch);
    }

    return Object.freeze({ settled, viewModel, outputInfo });
  }

  /**
   * Policy A vs Policy B comparison on the active specimen under equal fresh CoreBudgets.
   */
  async comparePolicies({
    specimen,
    interpretation = undefined,
    policyA,
    policyB,
    catalogue = undefined,
    provider,
    coreBudget = AUTO_CORE_BUDGET,
    reportOptions = DEFAULT_COMPARE_REPORT_OPTIONS,
    analysisOptions = {},
    guard = undefined,
  }) {
    if (!specimen) throw new CompareError("missing-specimen", "Specimen is required for comparePolicies");
    const interp = validateInterpretation(interpretation ?? specimen.defaultInterpretation, specimen.kind);
    validateProviderIdentity(provider);
    validateCoreBudget(coreBudget);

    const genAtStart = (this.#generation += 1n);
    const epochAtStart = this.#client.workerEpoch;

    const compA = await this.#resolvePolicy(policyA, { catalogue });
    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      return Object.freeze({ executed: false, superseded: true, mode: "policy-compare" });
    }
    if (!compA.compiled) {
      return Object.freeze({ executed: false, mode: "policy-compare", side: "A", compileError: compA.error });
    }

    const compB = await this.#resolvePolicy(policyB, { catalogue });
    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      return Object.freeze({ executed: false, superseded: true, mode: "policy-compare" });
    }
    if (!compB.compiled) {
      return Object.freeze({ executed: false, mode: "policy-compare", side: "B", compileError: compB.error });
    }

    const reg = await this.#client.registerSpecimen(specimen, {
      lane: "secondary",
      ignoreCurrentContext: true,
    });
    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      return Object.freeze({ executed: false, superseded: true, mode: "policy-compare" });
    }
    if (reg.host.kind !== "finished" || reg.response?.status !== "ok") {
      return Object.freeze({
        executed: false,
        mode: "policy-compare",
        host: reg.host,
        error: reg.response?.error ?? { code: reg.host.kind, message: reg.host.reason },
      });
    }

    const resA = await this.#evaluateSecondary({
      specimen,
      interpretation: interp,
      policy: compA.policy,
      provider,
      coreBudget,
      reportOptions,
      analysisOptions,
    });
    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      return Object.freeze({ executed: false, superseded: true, mode: "policy-compare" });
    }

    const resB = await this.#evaluateSecondary({
      specimen,
      interpretation: interp,
      policy: compB.policy,
      provider,
      coreBudget,
      reportOptions,
      analysisOptions,
    });
    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      return Object.freeze({ executed: false, superseded: true, mode: "policy-compare" });
    }

    const left = summarizeRunSide(resA.viewModel, compA.policy, resA.outputInfo);
    const right = summarizeRunSide(resB.viewModel, compB.policy, resB.outputInfo);

    let acceptedOutputsEqual = "not-applicable";
    if (left.verdictKind === "incomplete" || right.verdictKind === "incomplete") {
      acceptedOutputsEqual = "undetermined";
    } else if (left.verdictKind === "pass" && right.verdictKind === "pass") {
      if (left.outputComplete && right.outputComplete) {
        acceptedOutputsEqual = bytesEqual(left.outputBytes, right.outputBytes) ? "equal" : "different";
      } else if (
        left.outputByteLength !== null &&
        right.outputByteLength !== null &&
        left.outputByteLength !== right.outputByteLength
      ) {
        acceptedOutputsEqual = "different";
      } else {
        acceptedOutputsEqual = "undetermined";
      }
    }

    let diff;
    if (left.outputComplete && right.outputComplete && left.outputBytes && right.outputBytes) {
      diff = Object.freeze({
        ...computeBoundedUtf8Diff(left.outputBytes, right.outputBytes),
        comparedRoles: `${left.outputRole} vs ${right.outputRole}`,
      });
    } else {
      diff = Object.freeze({
        available: false,
        equal: false,
        truncated: Boolean(left.outputTruncated || right.outputTruncated),
        reason: `Complete output bytes unavailable for diff (${left.outputRole}: ${left.outputReason ?? "ok"}; ${right.outputRole}: ${right.outputReason ?? "ok"})`,
        comparedRoles: `${left.outputRole} vs ${right.outputRole}`,
      });
    }

    const result = Object.freeze({
      executed: true,
      mode: "policy-compare",
      stale: false,
      staleReason: null,
      workerEpoch: epochAtStart,
      specimen: Object.freeze({ id: specimen.id, revision: specimen.revision, kind: specimen.kind, length: specimen.length }),
      interpretation: interp,
      coreBudget,
      left,
      right,
      deltas: Object.freeze({
        verdictsMatch: left.verdictKind === right.verdictKind,
        acceptedOutputsEqual,
        policyDigestsMatch: compA.policy.digest === compB.policy.digest,
        policyFields: Object.freeze({ left: compA.policy.field, right: compB.policy.field }),
        mandatoryWorkDelta: signedBigIntDelta(left.usage.mandatoryWork, right.usage.mandatoryWork),
        peakWorkingStorageDelta: signedBigIntDelta(
          left.usage.peakWorkingStorageBytes,
          right.usage.peakWorkingStorageBytes,
        ),
        repairCountDelta:
          left.repairCount !== null && right.repairCount !== null
            ? right.repairCount - left.repairCount
            : null,
      }),
      diff,
      notes: Object.freeze([
        "Equal fresh deterministic CoreBudgets supplied independently to Policy A and Policy B.",
        "Work delta reflects this build/accounting edition, not a universal complexity claim.",
      ]),
    });

    this.#staleReason = null;
    this.#latestPolicyComparison = result;
    return result;
  }

  /**
   * Input A vs Input B comparison under the active compiled policy using the honest
   * 4-valued comparison matrix (`accepted-identical`, `accepted-different`,
   * `incomparable-refused`, `indeterminate-incomplete`).
   */
  async compareInputs({
    specimenA,
    specimenB,
    interpretationA = undefined,
    interpretationB = undefined,
    policy,
    provider,
    coreBudget = AUTO_CORE_BUDGET,
    reportOptions = DEFAULT_COMPARE_REPORT_OPTIONS,
    analysisOptions = {},
    releaseSpecimenA = false,
    releaseSpecimenB = false,
    guard = undefined,
  }) {
    if (!specimenA || !specimenB) {
      throw new CompareError("missing-specimen", "Both specimenA and specimenB are required");
    }
    validatePolicyIdentity(policy);
    validateProviderIdentity(provider);
    validateCoreBudget(coreBudget);

    const interpA = validateInterpretation(
      interpretationA ?? specimenA.defaultInterpretation,
      specimenA.kind,
    );
    const interpB = validateInterpretation(
      interpretationB ?? specimenB.defaultInterpretation,
      specimenB.kind,
    );

    const genAtStart = (this.#generation += 1n);
    const epochAtStart = this.#client.workerEpoch;

    // Avoid WASM specimen-conflict if caller passed two distinct payloads with the same (id, revision).
    let evalSpecB = specimenB;
    let syntheticSpecB = false;
    if (
      specimenA.id === specimenB.id &&
      specimenA.revision === specimenB.revision &&
      (specimenA.kind !== specimenB.kind ||
        !bytesEqual(specimenA.serializePayloadBytes(), specimenB.serializePayloadBytes()))
    ) {
      this.#cmpSeq += 1n;
      evalSpecB = specimenB.withNewRevision
        ? specimenB.withNewRevision(BigInt(specimenB.revision) + 1n)
        : createSpecimen({
            id: `${specimenB.id}-cmp-${this.#cmpSeq.toString()}`,
            revision: specimenB.revision,
            kind: specimenB.kind,
            data:
              specimenB.kind === "bytes"
                ? specimenB.getBytesCopy()
                : specimenB.getUnitsCopy(),
            origin: specimenB.origin,
            declaredEncoding:
              specimenB.kind === "bytes"
                ? (specimenB.defaultInterpretation?.encoding ?? "utf-8")
                : undefined,
          });
      if (evalSpecB.id === specimenA.id && evalSpecB.revision === specimenA.revision) {
        throw new CompareError("specimen-id-collision", "specimenA and specimenB share id/revision with different bytes");
      }
      syntheticSpecB = true;
    }

    const regA = await this.#client.registerSpecimen(specimenA, {
      lane: "secondary",
      ignoreCurrentContext: true,
    });
    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      return Object.freeze({ executed: false, superseded: true, mode: "input-compare" });
    }
    if (regA.host.kind !== "finished" || regA.response?.status !== "ok") {
      return Object.freeze({
        executed: false,
        mode: "input-compare",
        host: regA.host,
        error: regA.response?.error ?? { code: regA.host.kind, message: regA.host.reason },
      });
    }

    const regB = await this.#client.registerSpecimen(evalSpecB, {
      lane: "secondary",
      ignoreCurrentContext: true,
    });
    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      if (syntheticSpecB || releaseSpecimenB) {
        await releaseSecondarySpecimen(this.#client, evalSpecB, epochAtStart);
      }
      return Object.freeze({ executed: false, superseded: true, mode: "input-compare" });
    }
    if (regB.host.kind !== "finished" || regB.response?.status !== "ok") {
      return Object.freeze({
        executed: false,
        mode: "input-compare",
        host: regB.host,
        error: regB.response?.error ?? { code: regB.host.kind, message: regB.host.reason },
      });
    }

    const resA = await this.#evaluateSecondary({
      specimen: specimenA,
      interpretation: interpA,
      policy,
      provider,
      coreBudget,
      reportOptions,
      analysisOptions,
    });
    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      if (syntheticSpecB || releaseSpecimenB) {
        await releaseSecondarySpecimen(this.#client, evalSpecB, epochAtStart);
      }
      return Object.freeze({ executed: false, superseded: true, mode: "input-compare" });
    }

    const resB = await this.#evaluateSecondary({
      specimen: evalSpecB,
      interpretation: interpB,
      policy,
      provider,
      coreBudget,
      reportOptions,
      analysisOptions,
    });

    if (releaseSpecimenA) {
      await releaseSecondarySpecimen(this.#client, specimenA, epochAtStart);
    }
    if (syntheticSpecB || releaseSpecimenB) {
      await releaseSecondarySpecimen(this.#client, evalSpecB, epochAtStart);
    }

    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      return Object.freeze({ executed: false, superseded: true, mode: "input-compare" });
    }

    const left = summarizeRunSide(resA.viewModel, policy, resA.outputInfo);
    const right = summarizeRunSide(resB.viewModel, policy, resB.outputInfo);

    // 4-valued comparison matrix
    let matrixStatus;
    let matrixSummary;
    let diff = null;
    let exhaustion = null;

    if (left.verdictKind === "incomplete" || right.verdictKind === "incomplete") {
      matrixStatus = "indeterminate-incomplete";
      exhaustion = Object.freeze({
        left: left.incomplete?.exhaustion ?? (left.verdictKind === "pass" || left.verdictKind === "refuse" ? null : left.verdictKind),
        right: right.incomplete?.exhaustion ?? (right.verdictKind === "pass" || right.verdictKind === "refuse" ? null : right.verdictKind),
      });
      matrixSummary = `Indeterminate: resource exhaustion prevented decision (left=${exhaustion.left ?? left.verdictKind}, right=${exhaustion.right ?? right.verdictKind}).`;
    } else if (left.verdictKind === "refuse" || right.verdictKind === "refuse") {
      matrixStatus = "incomparable-refused";
      matrixSummary =
        "Incomparable (refused): at least one input was refused; refused inputs are never equated as equal output.";
    } else if (left.verdictKind === "pass" && right.verdictKind === "pass") {
      const bothComplete = Boolean(
        left.outputComplete && right.outputComplete && left.outputBytes && right.outputBytes,
      );
      if (!bothComplete) {
        if (
          left.outputByteLength !== null &&
          right.outputByteLength !== null &&
          left.outputByteLength !== right.outputByteLength
        ) {
          matrixStatus = "accepted-different";
          matrixSummary = `Accepted different: output byte lengths differ (${left.outputByteLength} B vs ${right.outputByteLength} B; full bytes unavailable for diff).`;
        } else {
          matrixStatus = "indeterminate-incomplete";
          exhaustion = Object.freeze({
            left: left.outputReason ?? "output-incomplete",
            right: right.outputReason ?? "output-incomplete",
          });
          matrixSummary =
            "Indeterminate: full accepted output bytes could not be materialized without truncation; refusing false equality.";
        }
      } else {
        const sameBytes = bytesEqual(left.outputBytes, right.outputBytes);
        if (sameBytes) {
          matrixStatus = "accepted-identical";
          matrixSummary = `Accepted identical: both inputs passed under ${policy.field ?? "custom policy"} with byte-identical UTF-8 output (${left.outputByteLength} B).`;
        } else {
          matrixStatus = "accepted-different";
          matrixSummary = `Accepted different: both inputs passed with different accepted UTF-8 outputs.`;
          diff = computeBoundedUtf8Diff(left.outputBytes, right.outputBytes);
        }
      }
    } else {
      matrixStatus = "indeterminate-incomplete";
      exhaustion = Object.freeze({
        left: left.verdictKind,
        right: right.verdictKind,
      });
      matrixSummary = `Indeterminate: non-decided evaluation state (${left.verdictKind} vs ${right.verdictKind}).`;
    }

    const sameRawBytes =
      specimenA.kind === specimenB.kind &&
      interpA.kind === interpB.kind &&
      (interpA.encoding ?? null) === (interpB.encoding ?? null) &&
      bytesEqual(specimenA.serializePayloadBytes(), specimenB.serializePayloadBytes());

    const relations = Object.freeze({
      same_raw_representation: Object.freeze({
        answer: sameRawBytes ? "equal" : "different",
        detail: `${specimenA.kind}/${interpA.kind}${interpA.encoding ? `:${interpA.encoding}` : ""} vs ${specimenB.kind}/${interpB.kind}${interpB.encoding ? `:${interpB.encoding}` : ""}`,
      }),
      same_accepted_policy_output: Object.freeze({
        answer:
          matrixStatus === "accepted-identical"
            ? "equal"
            : matrixStatus === "accepted-different"
              ? "different"
              : matrixStatus === "incomparable-refused"
                ? "not-applicable"
                : "undetermined",
        matrixStatus,
      }),
      named_field_declared_equivalence: Object.freeze({
        answer:
          policy.field === null
            ? "not-applicable"
            : matrixStatus === "accepted-identical"
              ? "equal"
              : matrixStatus === "accepted-different"
                ? "different"
                : matrixStatus === "incomparable-refused"
                  ? "not-applicable"
                  : "undetermined",
        field: policy.field,
        note:
          policy.field === null
            ? "Custom policy (field: null) carries no named-field equivalence guarantee."
            : `Scoped to accepted domain of ${policy.field} (${policy.edition.id}).`,
      }),
      nfkc_compatibility_equivalence: Object.freeze({
        status: "unsupported",
        answer: "undetermined",
        reason: "No pinned NFKC/NFKD compatibility equivalence provider available in core@1 (D31).",
      }),
    });

    const result = Object.freeze({
      executed: true,
      mode: "input-compare",
      stale: false,
      staleReason: null,
      workerEpoch: epochAtStart,
      policy: Object.freeze({
        digest: policy.digest,
        field: policy.field,
        edition: policy.edition,
      }),
      coreBudget,
      specimenA: Object.freeze({
        id: specimenA.id,
        revision: specimenA.revision,
        kind: specimenA.kind,
        length: specimenA.length,
        interpretation: interpA,
      }),
      specimenB: Object.freeze({
        id: specimenB.id,
        revision: specimenB.revision,
        kind: specimenB.kind,
        length: specimenB.length,
        interpretation: interpB,
      }),
      left,
      right,
      matrixStatus,
      matrixSummary,
      exhaustion,
      diff,
      relations,
    });

    this.#staleReason = null;
    this.#latestInputComparison = result;
    return result;
  }

  /**
   * Bounded Work Budget Scrubber (<= MAX_SCRUB_POINTS = 16 deduplicated sorted points).
   * Verifies monotonicity (incomplete never follows decided at strictly higher work
   * when other limits match) and reports exact verdict transition boundaries.
   */
  async scrubWorkBudget({
    specimen,
    interpretation = undefined,
    policy,
    provider,
    coreBudget = AUTO_CORE_BUDGET,
    workValues = null,
    reportOptions = {},
    analysisOptions = {},
    guard = undefined,
  }) {
    if (!specimen) throw new CompareError("missing-specimen", "Specimen is required for scrubWorkBudget");
    const interp = validateInterpretation(interpretation ?? specimen.defaultInterpretation, specimen.kind);
    validatePolicyIdentity(policy);
    validateProviderIdentity(provider);
    validateCoreBudget(coreBudget);

    const genAtStart = (this.#generation += 1n);
    const epochAtStart = this.#client.workerEpoch;

    const reg = await this.#client.registerSpecimen(specimen, {
      lane: "secondary",
      ignoreCurrentContext: true,
    });
    if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
      return Object.freeze({ executed: false, superseded: true, mode: "budget-scrub" });
    }
    if (reg.host.kind !== "finished" || reg.response?.status !== "ok") {
      return Object.freeze({
        executed: false,
        mode: "budget-scrub",
        host: reg.host,
        error: reg.response?.error ?? { code: reg.host.kind, message: reg.host.reason },
      });
    }

    const evalCache = new Map(); // string work -> point record
    const runAtWork = async (workBigInt) => {
      const workStr = workBigInt.toString();
      if (evalCache.has(workStr)) return evalCache.get(workStr);
      const runBudget = { ...coreBudget, work: workStr };
      const res = await this.#evaluateSecondary({
        specimen,
        interpretation: interp,
        policy,
        provider,
        coreBudget: runBudget,
        reportOptions,
        analysisOptions,
      });
      const vm = res.viewModel;
      const point = Object.freeze({
        work: workStr,
        status: vm.status,
        verdictKind: vm.verdictKind,
        compactVerdict: vm.compactVerdict,
        mandatoryWork:
          vm.usage?.status === "available" || vm.usage?.status === "partial"
            ? vm.usage.value.mandatory_work
            : null,
        exhaustion: vm.incompleteSummary?.exhaustion ?? null,
        refusalTupleLabel: formatRefusalTupleLabel(vm.refusalSummary),
      });
      evalCache.set(workStr, point);
      return point;
    };

    let inputCapped = false;
    if (Array.isArray(workValues)) {
      const dedup = new Set();
      for (const raw of workValues) {
        const s = typeof raw === "bigint" ? raw.toString() : String(raw).trim();
        if (!isValidU64(s)) {
          throw new CompareError("invalid-scrub-work", `Invalid work budget value in scrubWorkBudget: ${String(raw)}`);
        }
        dedup.add(s);
      }
      const sorted = [...dedup].sort((a, b) => (BigInt(a) < BigInt(b) ? -1 : BigInt(a) > BigInt(b) ? 1 : 0));
      if (sorted.length > MAX_SCRUB_POINTS) {
        inputCapped = true;
      }
      for (const wStr of sorted.slice(0, MAX_SCRUB_POINTS)) {
        await runAtWork(BigInt(wStr));
        if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
          return Object.freeze({ executed: false, superseded: true, mode: "budget-scrub" });
        }
      }
    } else {
      const baselineWork = BigInt(coreBudget.work);
      const basePt = await runAtWork(baselineWork);
      if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
        return Object.freeze({ executed: false, superseded: true, mode: "budget-scrub" });
      }

      const refWork =
        (basePt.verdictKind === "pass" || basePt.verdictKind === "refuse") &&
        isValidU64(basePt.mandatoryWork)
          ? BigInt(basePt.mandatoryWork)
          : baselineWork;

      const candidateSet = new Set(["0"]);
      if (refWork > 0n) {
        candidateSet.add("1");
        for (const v of [
          refWork / 4n,
          refWork / 2n,
          (refWork * 3n) / 4n,
          refWork - 1n,
          refWork,
          refWork + 1n,
          baselineWork,
        ]) {
          if (v >= 0n) candidateSet.add(v.toString());
        }
      } else {
        for (const v of ["1", "64", "256", "1024", "4096", "16384", "65536", AUTO_CORE_BUDGET.work]) {
          candidateSet.add(v);
        }
      }

      const initialTargets = [...candidateSet]
        .filter((s) => !evalCache.has(s))
        .sort((a, b) => (BigInt(a) < BigInt(b) ? -1 : BigInt(a) > BigInt(b) ? 1 : 0))
        .slice(0, MAX_SCRUB_POINTS - evalCache.size);

      for (const wStr of initialTargets) {
        await runAtWork(BigInt(wStr));
        if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
          return Object.freeze({ executed: false, superseded: true, mode: "budget-scrub" });
        }
      }

      // Bracket refinement between highest incomplete(work) and lowest decided while <= MAX_SCRUB_POINTS
      while (evalCache.size < MAX_SCRUB_POINTS) {
        const sortedPts = [...evalCache.values()].sort((a, b) =>
          BigInt(a.work) < BigInt(b.work) ? -1 : BigInt(a.work) > BigInt(b.work) ? 1 : 0,
        );
        let bracket = null;
        for (let i = 1; i < sortedPts.length; i += 1) {
          const prev = sortedPts[i - 1];
          const curr = sortedPts[i];
          const prevInc = prev.verdictKind === "incomplete";
          const currDec = curr.verdictKind === "pass" || curr.verdictKind === "refuse";
          if (prevInc && currDec && BigInt(curr.work) - BigInt(prev.work) > 1n) {
            bracket = [BigInt(prev.work), BigInt(curr.work)];
            break;
          }
        }
        if (!bracket) break;
        const mid = (bracket[0] + bracket[1]) / 2n;
        if (evalCache.has(mid.toString())) break;
        await runAtWork(mid);
        if (this.#isCancelled(genAtStart, epochAtStart, guard)) {
          return Object.freeze({ executed: false, superseded: true, mode: "budget-scrub" });
        }
      }
    }

    const points = [...evalCache.values()].sort((a, b) =>
      BigInt(a.work) < BigInt(b.work) ? -1 : BigInt(a.work) > BigInt(b.work) ? 1 : 0,
    );

    const violations = [];
    const transitions = [];
    for (let i = 1; i < points.length; i += 1) {
      const prev = points[i - 1];
      const curr = points[i];
      const prevDecided = prev.verdictKind === "pass" || prev.verdictKind === "refuse";
      const currIncomplete = curr.verdictKind === "incomplete";
      if (prevDecided && currIncomplete) {
        violations.push(
          Object.freeze({
            prevWork: prev.work,
            prevVerdict: prev.verdictKind,
            currWork: curr.work,
            currVerdict: curr.verdictKind,
          }),
        );
      }
      if (prev.verdictKind !== curr.verdictKind || prev.exhaustion !== curr.exhaustion) {
        transitions.push(
          Object.freeze({
            fromWork: prev.work,
            fromVerdict: prev.verdictKind,
            fromExhaustion: prev.exhaustion,
            toWork: curr.work,
            toVerdict: curr.verdictKind,
            toExhaustion: curr.exhaustion,
            exactAdjacent: BigInt(curr.work) - BigInt(prev.work) === 1n,
          }),
        );
      }
    }

    const firstDecided = points.find((p) => p.verdictKind === "pass" || p.verdictKind === "refuse") ?? null;
    const result = Object.freeze({
      executed: true,
      mode: "budget-scrub",
      stale: false,
      staleReason: null,
      workerEpoch: epochAtStart,
      specimen: Object.freeze({ id: specimen.id, revision: specimen.revision }),
      policyDigest: policy.digest,
      maxPoints: MAX_SCRUB_POINTS,
      pointCount: points.length,
      capped: inputCapped,
      points: Object.freeze(points),
      monotonic: violations.length === 0,
      monotonicityViolations: Object.freeze(violations),
      transitions: Object.freeze(transitions),
      smallestTestedSufficientWork: firstDecided ? firstDecided.work : null,
      smallestTestedSufficientVerdict: firstDecided ? firstDecided.verdictKind : null,
      honestyNote:
        "Each point is a fresh evaluation with equal non-work CoreBudget caps; smallest tested sufficient allowance applies strictly to tested points.",
    });

    this.#staleReason = null;
    this.#latestBudgetScrub = result;
    return result;
  }
}
