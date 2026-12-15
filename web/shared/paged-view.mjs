/**
 * Bounded window, page-fetching, and preflight admission controller for the
 * Integrity Debugger (Protocol 0.1).
 *
 * Enforces protocol page caps (`maxPageItems <= 256`, `maxSerializedBytes <= 256 KiB`),
 * DOM materialization cap (`maxMaterializedNodes <= 1,000` including overscan),
 * decomposition defaults (32 scalars initial / 128 max, 512 source units per window),
 * and preflight guards so 10k combining marks / 4,096 jamo / long unbroken runs
 * never explode DOM rendering or raw textareas.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import { isValidIndex } from "./coordinates.mjs";
import {
  DEFAULT_RENDER_PREFLIGHT_LIMITS,
  preflightRenderRisk,
} from "./specimen.mjs";
import {
  PROTOCOL_LIMITS,
  ProtocolError,
  validatePage,
  validatePageRef,
} from "./protocol.mjs";

export const PAGED_VIEW_LIMITS = Object.freeze({
  maxPageItems: PROTOCOL_LIMITS.maxPageItems, // 256
  maxSerializedBytes: PROTOCOL_LIMITS.maxResponseBytes, // 262144 (256 KiB)
  maxMaterializedNodes: 1000,
  defaultScalarPageSize: 32,
  maxScalarPageSize: 128,
  defaultByteWindowSize: 512,
  maxByteWindowSize: 512,
  maxOverscanItems: 16,
  maxRetainedPages: 16,
  maxRetainedBytes: 1048576, // 1 MiB host page cache
});

export class PagedViewError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "PagedViewError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

/**
 * Runs preflight render-risk screening before admitting any specimen to raw
 * painting or a native textarea (D23 / D24 / T012 / T032 / T033).
 * Never truncates or alters the underlying authoritative specimen.
 */
export function evaluateWindowAdmission(specimen, {
  interpretation = undefined,
  preflightLimits = DEFAULT_RENDER_PREFLIGHT_LIMITS,
} = {}) {
  const preflight = preflightRenderRisk(specimen, {
    interpretation,
    limits: preflightLimits,
  });
  const allowRawPaint = preflight.status === "complete" && preflight.safeForRawRender === true;
  return Object.freeze({
    allowRawPaint,
    mode: allowRawPaint ? "context-preserving" : "logical-escaped-window",
    preflight,
    totalNativeLength: specimen.length,
    storageBytes: specimen.storageBytes,
    specimenKind: specimen.kind,
    foldSummary: allowRawPaint
      ? null
      : `Raw rendering suppressed (${preflight.reasons.join(", ")}); showing bounded logical/unit window over ${specimen.length} ${specimen.kind === "bytes" ? "bytes" : "UTF-16 units"}.`,
  });
}

/**
 * Computes a bounded visible + overscan window `[start, end)` strictly respecting
 * `maxWindowSize`, `maxPageItems <= 256`, and `maxMaterializedNodes <= 1000`.
 * Handles zero-length specimens cleanly without division by zero (T014).
 */
export function computeBoundedWindow({
  totalLength,
  cursor = 0,
  windowSize = PAGED_VIEW_LIMITS.defaultByteWindowSize,
  maxWindowSize = PAGED_VIEW_LIMITS.maxByteWindowSize,
  overscan = 0,
  nodesPerItem = 1,
  maxMaterializedNodes = PAGED_VIEW_LIMITS.maxMaterializedNodes,
} = {}) {
  if (!isValidIndex(totalLength)) {
    throw new PagedViewError("invalid-length", "totalLength must be a nonnegative safe integer");
  }
  if (!isValidIndex(cursor)) {
    throw new PagedViewError("invalid-cursor", "cursor must be a nonnegative safe integer");
  }
  if (!Number.isSafeInteger(windowSize) || windowSize < 1) {
    throw new PagedViewError("invalid-window-size", "windowSize must be a positive safe integer");
  }
  if (!Number.isSafeInteger(nodesPerItem) || nodesPerItem < 1) {
    throw new PagedViewError("invalid-nodes-per-item", "nodesPerItem must be >= 1");
  }
  if (!Number.isSafeInteger(maxMaterializedNodes) || maxMaterializedNodes < 1) {
    throw new PagedViewError("invalid-node-cap", "maxMaterializedNodes must be a positive safe integer");
  }
  const cappedNodeLimit = Math.min(maxMaterializedNodes, PAGED_VIEW_LIMITS.maxMaterializedNodes);
  const maxItemsByNodes = Math.floor(cappedNodeLimit / nodesPerItem);
  if (maxItemsByNodes < 1) {
    throw new PagedViewError(
      "node-cap-exceeded",
      `nodesPerItem (${nodesPerItem}) exceeds capped materialized node limit (${cappedNodeLimit})`,
      { nodesPerItem, cappedNodeLimit },
    );
  }
  const effectiveWindowSize = Math.min(windowSize, maxWindowSize, maxItemsByNodes);

  if (totalLength === 0) {
    return Object.freeze({
      totalLength: 0,
      start: 0,
      end: 0,
      renderStart: 0,
      renderEnd: 0,
      windowSize: effectiveWindowSize,
      itemCount: 0,
      materializedNodes: 0,
      omittedBefore: 0,
      omittedAfter: 0,
      hasPrev: false,
      hasNext: false,
    });
  }

  const clampedStart = Math.min(cursor, Math.max(0, totalLength - 1));
  const end = Math.min(totalLength, clampedStart + effectiveWindowSize);

  const clampedOverscan = Math.min(
    Math.max(0, overscan),
    PAGED_VIEW_LIMITS.maxOverscanItems,
  );
  const remainingNodeItems = Math.max(0, maxItemsByNodes - (end - clampedStart));
  const beforeSlack = Math.min(clampedOverscan, Math.floor(remainingNodeItems / 2), clampedStart);
  const afterSlack = Math.min(
    clampedOverscan,
    remainingNodeItems - beforeSlack,
    totalLength - end,
  );
  const renderStart = clampedStart - beforeSlack;
  const renderEnd = end + afterSlack;
  const materializedNodes = (renderEnd - renderStart) * nodesPerItem;

  return Object.freeze({
    totalLength,
    start: clampedStart,
    end,
    renderStart,
    renderEnd,
    windowSize: effectiveWindowSize,
    itemCount: end - clampedStart,
    materializedNodes,
    omittedBefore: clampedStart,
    omittedAfter: totalLength - end,
    hasPrev: clampedStart > 0,
    hasNext: end < totalLength,
  });
}

/**
 * Formats a bounded logical/unit window from an ImmutableSpecimen without
 * materializing more than `maxNodes <= 1000` logical entries (T032 / T033).
 */
export function sliceLogicalWindow(specimen, {
  cursor = 0,
  windowSize = PAGED_VIEW_LIMITS.defaultByteWindowSize,
  nodesPerItem = 1,
  maxMaterializedNodes = PAGED_VIEW_LIMITS.maxMaterializedNodes,
} = {}) {
  const bounds = computeBoundedWindow({
    totalLength: specimen.length,
    cursor,
    windowSize,
    maxWindowSize: PAGED_VIEW_LIMITS.maxByteWindowSize,
    overscan: 0,
    nodesPerItem,
    maxMaterializedNodes,
  });

  if (bounds.totalLength === 0) {
    return Object.freeze({
      ...bounds,
      kind: specimen.kind,
      items: Object.freeze([]),
    });
  }

  const rawSlice = specimen.sliceNativeRange(bounds.start, bounds.end);
  const items = [];
  if (specimen.kind === "bytes") {
    for (let i = 0; i < rawSlice.length; i += 1) {
      const b = rawSlice[i];
      items.push(Object.freeze({
        offset: bounds.start + i,
        value: b,
        hex: b.toString(16).padStart(2, "0"),
        ascii: b >= 0x20 && b <= 0x7e ? String.fromCharCode(b) : null,
      }));
    }
  } else {
    for (let i = 0; i < rawSlice.length; i += 1) {
      const u = rawSlice[i];
      const isHighSurrogate = u >= 0xd800 && u <= 0xdbff;
      const isLowSurrogate = u >= 0xdc00 && u <= 0xdfff;
      const isControl = (u >= 0x0000 && u <= 0x001f) || (u >= 0x007f && u <= 0x009f);
      items.push(Object.freeze({
        offset: bounds.start + i,
        value: u,
        hex: u.toString(16).padStart(4, "0"),
        role: isHighSurrogate
          ? "high-surrogate"
          : isLowSurrogate
            ? "low-surrogate"
            : isControl
              ? "control"
              : "bmp-unit",
      }));
    }
  }

  return Object.freeze({
    ...bounds,
    kind: specimen.kind,
    items: Object.freeze(items),
  });
}

/**
 * Bounded host page cache & continuation controller over Worker `op: "page"`.
 * Automatically invalidates retained worker page tokens when `worker_epoch` advances.
 */
export class PagedPageController {
  #limits;
  #pages = new Map(); // cacheKey -> { page, byteEstimate, epoch }
  #totalRetainedBytes = 0;
  #activeEpoch = null;

  constructor(limits = {}, { initialEpoch = null } = {}) {
    this.#limits = Object.freeze({
      ...PAGED_VIEW_LIMITS,
      ...limits,
      maxPageItems: Math.min(limits.maxPageItems ?? PAGED_VIEW_LIMITS.maxPageItems, PROTOCOL_LIMITS.maxPageItems),
      maxSerializedBytes: Math.min(
        limits.maxSerializedBytes ?? PAGED_VIEW_LIMITS.maxSerializedBytes,
        PROTOCOL_LIMITS.maxResponseBytes,
      ),
    });
    if (initialEpoch !== null && initialEpoch !== undefined) {
      this.#activeEpoch = initialEpoch;
    }
  }

  get limits() {
    return this.#limits;
  }

  get retainedBytes() {
    return this.#totalRetainedBytes;
  }

  get retainedPageCount() {
    return this.#pages.size;
  }

  /**
   * Invalidates continuation tokens and clears retired worker-bound references on epoch change.
   */
  syncWorkerEpoch(workerEpoch) {
    if (this.#activeEpoch !== null && this.#activeEpoch !== workerEpoch) {
      this.clear();
    }
    this.#activeEpoch = workerEpoch;
  }

  clear() {
    this.#pages.clear();
    this.#totalRetainedBytes = 0;
  }

  buildPageBudget({ pageItems = this.#limits.defaultScalarPageSize, work = "65536", retainedBytes = "262144" } = {}) {
    if (!Number.isSafeInteger(pageItems) || pageItems < 1 || pageItems > this.#limits.maxPageItems) {
      throw new PagedViewError(
        "invalid-page-items",
        `Requested page_items (${pageItems}) must be in [1, ${this.#limits.maxPageItems}]`,
      );
    }
    return {
      work: String(work),
      retained_bytes: String(retainedBytes),
      serialized_bytes: String(this.#limits.maxSerializedBytes),
      events: 0,
      page_items: pageItems,
    };
  }

  /**
   * Validates and stores an incoming Page<T> returned by the Worker or embedded in a Frame.
   */
  ingestPage(page, expectedKind = undefined, { expectedEpoch = undefined } = {}) {
    validatePage(page, expectedKind, {
      maxPageItems: this.#limits.maxPageItems,
      maxResponseBytes: this.#limits.maxSerializedBytes,
    });

    if (expectedEpoch !== undefined && expectedEpoch !== null) {
      if (page.reference.worker_epoch !== expectedEpoch) {
        throw new PagedViewError(
          "stale-worker-epoch",
          `Page belongs to retired worker epoch ${page.reference.worker_epoch} (expected ${expectedEpoch})`,
        );
      }
      this.syncWorkerEpoch(expectedEpoch);
    } else if (this.#activeEpoch !== null) {
      if (page.reference.worker_epoch !== this.#activeEpoch) {
        throw new PagedViewError(
          "stale-worker-epoch",
          `Page belongs to retired worker epoch ${page.reference.worker_epoch} (current ${this.#activeEpoch})`,
        );
      }
    } else {
      this.#activeEpoch = page.reference.worker_epoch;
    }

    const byteEstimate = Number(page.serialized_bytes);
    const cacheKey = `${page.reference.worker_epoch}:${page.reference.run}:${page.reference.snapshot}:${page.reference.id}`;

    if (this.#pages.has(cacheKey)) {
      this.#totalRetainedBytes -= this.#pages.get(cacheKey).byteEstimate;
      this.#pages.delete(cacheKey);
    }

    while (
      this.#pages.size >= this.#limits.maxRetainedPages ||
      (this.#pages.size > 0 && this.#totalRetainedBytes + byteEstimate > this.#limits.maxRetainedBytes)
    ) {
      const oldestKey = this.#pages.keys().next().value;
      const oldest = this.#pages.get(oldestKey);
      this.#pages.delete(oldestKey);
      this.#totalRetainedBytes -= oldest.byteEstimate;
    }

    this.#pages.set(cacheKey, { page, byteEstimate, epoch: page.reference.worker_epoch });
    this.#totalRetainedBytes += byteEstimate;
    return page;
  }

  /**
   * Fetches the next page via DebuggerWorkerClient (or custom client.runSecondary),
   * rejecting stale-epoch PageRef continuation tokens fail-closed before RPC.
   */
  async fetchNextPage({ client, runRef, pageRef, pageItems = this.#limits.defaultScalarPageSize }) {
    validatePageRef(pageRef);
    const currentEpoch = client.workerEpoch;
    this.syncWorkerEpoch(currentEpoch);

    if (pageRef.worker_epoch !== currentEpoch) {
      throw new PagedViewError(
        "stale-page-epoch",
        `Cannot follow continuation token from retired worker epoch ${pageRef.worker_epoch} (active ${currentEpoch})`,
      );
    }
    if (!runRef || runRef.worker_epoch !== currentEpoch || runRef.run !== pageRef.run) {
      throw new PagedViewError(
        "invalid-run-ref",
        "RetainedRunRef does not match active worker epoch or PageRef run",
      );
    }

    const budget = this.buildPageBudget({ pageItems });
    const settled = await client.runSecondary({
      op: "page",
      run: runRef,
      reference: pageRef,
      budget,
    });

    if (settled.host.kind !== "finished" || settled.response?.status !== "ok") {
      return Object.freeze({
        status: "unavailable",
        host: settled.host,
        error: settled.response?.error ?? null,
        reason: settled.response?.error?.message ?? settled.host.reason ?? "Page request did not finish",
      });
    }

    const avail = settled.response.operation.page;
    if (avail.status !== "available" && avail.status !== "partial") {
      return Object.freeze({
        status: avail.status,
        reason: avail.reason,
        host: settled.host,
      });
    }

    const page = this.ingestPage(avail.value, pageRef.kind);
    return Object.freeze({
      status: avail.status,
      page,
      hasMore: typeof page.reference.next === "string" && page.reference.next.length > 0,
      host: settled.host,
    });
  }
}
