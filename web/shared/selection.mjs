/**
 * Selection state machine for transient hover vs pinned selection, unit/scalar/
 * grapheme/finding keyboard stepping, explicit numeric range input parsing,
 * revision-change stale clearing, and bidirectional pane brushing.
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

import {
  assertValidU64,
  createAnchor,
  isValidIndex,
  validateBackwardAttribution,
  validateContractSpan,
} from "./coordinates.mjs";
import { validateRefusal, validateRepairRecord } from "./protocol.mjs";

export const VALID_SELECTION_TRACKS = Object.freeze([
  "source-unit",
  "scalar",
  "grapheme",
  "finding",
  "repair",
]);

export const VALID_STEP_UNITS = Object.freeze([
  "byte",
  "utf16-unit",
  "scalar",
  "grapheme",
  "finding",
  "repair",
]);

export class SelectionError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "SelectionError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

function freezeSelection(sel) {
  if (!sel) return null;
  const out = {
    specimen: Object.freeze({ id: sel.specimen.id, revision: sel.specimen.revision }),
    ranges: Object.freeze(sel.ranges.map((r) => Object.freeze({ ...r }))),
    mode: sel.mode,
    origin: sel.origin ?? "unknown",
  };
  if (sel.anchor !== undefined && sel.anchor !== null) {
    out.anchor = Object.freeze({ ...sel.anchor });
  }
  if (sel.expanded_from !== undefined) {
    out.expanded_from = Object.freeze(sel.expanded_from.map((r) => Object.freeze({ ...r })));
  }
  if (sel.note !== undefined) {
    out.note = sel.note;
  }
  return Object.freeze(out);
}

function normalizeRanges(rangesOrSpan, { valueId, spaceId, maxLength }) {
  const arr = Array.isArray(rangesOrSpan) ? rangesOrSpan : [rangesOrSpan];
  if (arr.length === 0) {
    throw new SelectionError("empty-selection", "Selection requires at least one span");
  }
  return arr.map((item) => {
    if (!item || typeof item !== "object") {
      throw new SelectionError("invalid-span", "Selection span must be an object");
    }
    const span = {
      value: item.value ?? valueId,
      space: item.space ?? spaceId,
      start: item.start,
      end: item.end,
    };
    validateContractSpan(span);
    if (maxLength !== undefined && span.end > maxLength) {
      throw new SelectionError(
        "span-out-of-bounds",
        `Selection [${span.start}, ${span.end}) exceeds length ${maxLength}`,
        { span, maxLength },
      );
    }
    return span;
  });
}

/**
 * Parses an explicit numeric half-open range string (`[start, end)`, `start..end`,
 * `start:end`, `start, end`, or a single caret offset `offset`).
 * Rejects negative, fractional, non-numeric, inverted (`start > end`), or out-of-bounds inputs.
 */
export function parseNumericRangeInput(input, {
  maxLength,
  valueId,
  spaceId,
  allowEmpty = true,
}) {
  if (typeof input !== "string") {
    return Object.freeze({
      ok: false,
      code: "invalid-input",
      message: "Range input must be a string",
    });
  }
  const trimmed = input.trim();
  if (trimmed.length === 0) {
    return Object.freeze({
      ok: false,
      code: "empty-input",
      message: "Enter [start, end), start..end, start:end, or a single integer offset",
    });
  }

  let startStr;
  let endStr;
  const bracketMatch = /^\[\s*([^\s,]+)\s*,\s*([^\s)]+)\s*\)$/.exec(trimmed);
  if (bracketMatch) {
    startStr = bracketMatch[1];
    endStr = bracketMatch[2];
  } else if (/^\d+\s*\.\.\s*\d+$/.test(trimmed)) {
    [startStr, endStr] = trimmed.split("..").map((s) => s.trim());
  } else if (/^\d+\s*:\s*\d+$/.test(trimmed)) {
    [startStr, endStr] = trimmed.split(":").map((s) => s.trim());
  } else if (/^\d+\s*,\s*\d+$/.test(trimmed)) {
    [startStr, endStr] = trimmed.split(",").map((s) => s.trim());
  } else if (/^\d+$/.test(trimmed)) {
    startStr = trimmed;
    endStr = trimmed;
  } else {
    return Object.freeze({
      ok: false,
      code: "invalid-range-syntax",
      message: `Expected nonnegative integer range [start, end), start..end, or offset; got "${trimmed}"`,
    });
  }

  if (!/^(0|[1-9][0-9]*)$/.test(startStr) || !/^(0|[1-9][0-9]*)$/.test(endStr)) {
    return Object.freeze({
      ok: false,
      code: "invalid-range-integer",
      message: "Range endpoints must be canonical nonnegative integers without leading zeros or decimals",
    });
  }

  const start = Number(startStr);
  const end = Number(endStr);
  if (!isValidIndex(start) || !isValidIndex(end)) {
    return Object.freeze({
      ok: false,
      code: "unsafe-integer-range",
      message: "Range endpoints exceed safe integer bounds",
    });
  }
  if (start > end) {
    return Object.freeze({
      ok: false,
      code: "inverted-range",
      message: `Half-open range requires start <= end (got [${start}, ${end}))`,
    });
  }
  if (!allowEmpty && start === end) {
    return Object.freeze({
      ok: false,
      code: "empty-range-disallowed",
      message: "Non-empty selection range is required",
    });
  }
  if (maxLength !== undefined && end > maxLength) {
    return Object.freeze({
      ok: false,
      code: "range-out-of-bounds",
      message: `Range [${start}, ${end}) exceeds source length ${maxLength}`,
    });
  }

  return Object.freeze({
    ok: true,
    span: Object.freeze({
      value: valueId,
      space: spaceId,
      start,
      end,
    }),
  });
}

export function createSelectionState({
  specimenId,
  revision,
  valueId = specimenId,
  spaceId = `space-${specimenId}-r${revision}-orig`,
  unit = "byte",
  maxLength = undefined,
  activeTrack = "source-unit",
} = {}) {
  if (typeof specimenId !== "string" || specimenId.length === 0) {
    throw new SelectionError("invalid-specimen-id", "specimenId is required");
  }
  assertValidU64(revision, "specimen.revision");
  if (!VALID_SELECTION_TRACKS.includes(activeTrack)) {
    throw new SelectionError("unknown-track", `Unsupported activeTrack: ${String(activeTrack)}`);
  }
  return Object.freeze({
    specimen: Object.freeze({ id: specimenId, revision }),
    valueId,
    spaceId,
    unit,
    maxLength,
    activeTrack,
    pinned: null,
    hover: null,
    staleNotice: Object.freeze({
      stale: false,
      reason: null,
      previousRevision: null,
    }),
  });
}

export function getActiveSelection(state) {
  return state.hover ?? state.pinned ?? null;
}

export function setHoverSelection(state, rangesOrSpan, options = {}) {
  const ranges = normalizeRanges(rangesOrSpan, {
    valueId: state.valueId,
    spaceId: state.spaceId,
    maxLength: state.maxLength,
  });
  const hover = freezeSelection({
    specimen: state.specimen,
    ranges,
    anchor: options.anchor ? createAnchor(options.anchor) : undefined,
    mode: "hover",
    origin: options.origin ?? "hover",
    note: options.note,
  });
  return Object.freeze({
    ...state,
    hover,
  });
}

export function clearHoverSelection(state) {
  if (state.hover === null) return state;
  return Object.freeze({
    ...state,
    hover: null,
  });
}

export function pinSelection(state, rangesOrSpan, options = {}) {
  const ranges = normalizeRanges(rangesOrSpan, {
    valueId: state.valueId,
    spaceId: state.spaceId,
    maxLength: state.maxLength,
  });
  const pinned = freezeSelection({
    specimen: state.specimen,
    ranges,
    anchor: options.anchor ? createAnchor(options.anchor) : undefined,
    expanded_from: options.expanded_from,
    mode: "pinned",
    origin: options.origin ?? "pin",
    note: options.note,
  });
  return Object.freeze({
    ...state,
    pinned,
    hover: options.clearHover === true ? null : state.hover,
    staleNotice: Object.freeze({
      stale: false,
      reason: null,
      previousRevision: null,
    }),
  });
}

export function clearPinnedSelection(state) {
  if (state.pinned === null) return state;
  return Object.freeze({
    ...state,
    pinned: null,
  });
}

/**
 * §4.3: Escape clears transient hover before clearing a pinned selection.
 */
export function handleEscapeKey(state) {
  if (state.hover !== null) {
    return clearHoverSelection(state);
  }
  if (state.pinned !== null) {
    return clearPinnedSelection(state);
  }
  return state;
}

export function setActiveTrack(state, track) {
  if (!VALID_SELECTION_TRACKS.includes(track)) {
    throw new SelectionError("unknown-track", `Unsupported selection track: ${String(track)}`);
  }
  // Switching tracks preserves pinned selection and revision (§4.3 / T016).
  return Object.freeze({
    ...state,
    activeTrack: track,
  });
}

/**
 * §4.3: After edits, the old selection becomes stale. Reuse offsets only through
 * an explicit edit relation; otherwise clear them with a short explanation.
 * Never silently retain coincidentally identical integer offsets on a new revision.
 */
export function advanceSelectionSpecimenRevision(state, {
  specimenId = state.specimen.id,
  revision,
  valueId = specimenId,
  spaceId = `space-${specimenId}-r${revision}-orig`,
  unit = state.unit,
  maxLength = undefined,
  editRelation = null,
}) {
  assertValidU64(revision, "revision");
  const hadSelection = state.pinned !== null || state.hover !== null;
  const sameSpecimen = specimenId === state.specimen.id;

  let nextPinned = null;
  let staleNotice = Object.freeze({
    stale: false,
    reason: null,
    previousRevision: null,
  });

  if (hadSelection) {
    if (sameSpecimen && editRelation && typeof editRelation.mapSpan === "function" && state.pinned) {
      const mapped = [];
      for (const r of state.pinned.ranges) {
        const res = editRelation.mapSpan(r);
        if (res) mapped.push(res);
      }
      if (mapped.length > 0) {
        nextPinned = freezeSelection({
          specimen: { id: specimenId, revision },
          ranges: mapped,
          mode: "pinned",
          origin: "edit-relation",
        });
      }
    }
    if (!nextPinned) {
      staleNotice = Object.freeze({
        stale: true,
        reason: sameSpecimen
          ? `Selection cleared after specimen edit (revision ${state.specimen.revision} -> ${revision})`
          : `Selection cleared on specimen switch (${state.specimen.id} -> ${specimenId})`,
        previousRevision: state.specimen.revision,
      });
    }
  }

  return Object.freeze({
    ...state,
    specimen: Object.freeze({ id: specimenId, revision }),
    valueId,
    spaceId,
    unit,
    maxLength,
    pinned: nextPinned,
    hover: null,
    staleNotice,
  });
}

function defaultStepUnitForTrack(state) {
  switch (state.activeTrack) {
    case "source-unit":
      return state.unit === "utf16-unit" ? "utf16-unit" : "byte";
    case "scalar":
      return "scalar";
    case "grapheme":
      return "grapheme";
    case "finding":
      return "finding";
    case "repair":
      return "repair";
    default:
      return "byte";
  }
}

/**
 * Keyboard stepping (§4.2): moves by the active track's unit or an explicitly
 * requested stepUnit ("byte" | "utf16-unit" | "scalar" | "grapheme" | "finding" | "repair")
 * using authoritative stop spans from the engine.
 */
export function stepSelection(state, {
  direction,
  stepUnit = undefined,
  stops = undefined,
  maxLength = state.maxLength,
} = {}) {
  if (direction !== "next" && direction !== "prev") {
    throw new SelectionError("invalid-step-direction", `direction must be "next" or "prev"`);
  }
  const unit = stepUnit ?? defaultStepUnitForTrack(state);
  if (!VALID_STEP_UNITS.includes(unit)) {
    throw new SelectionError("unknown-step-unit", `Unsupported step unit: ${String(unit)}`);
  }

  const current = state.pinned?.ranges?.[0] ?? null;

  if (unit === "byte" || unit === "utf16-unit") {
    if (!isValidIndex(maxLength)) {
      throw new SelectionError("missing-length", "maxLength is required for unit stepping");
    }
    if (maxLength === 0) {
      return pinSelection(state, {
        value: state.valueId,
        space: state.spaceId,
        start: 0,
        end: 0,
      }, { origin: "keyboard", clearHover: true });
    }
    let nextStart;
    if (!current) {
      nextStart = direction === "next" ? 0 : maxLength - 1;
    } else if (direction === "next") {
      nextStart = current.start + 1 < maxLength ? current.start + 1 : maxLength - 1;
    } else {
      nextStart = current.start > 0 ? current.start - 1 : 0;
    }
    return pinSelection(state, {
      value: state.valueId,
      space: state.spaceId,
      start: nextStart,
      end: Math.min(nextStart + 1, maxLength),
    }, { origin: "keyboard", clearHover: true });
  }

  // Stop-based stepping (scalar / grapheme / finding / repair)
  const rawStops = Array.isArray(stops) ? stops : [];
  if (rawStops.length === 0) {
    return Object.freeze({
      ...state,
      staleNotice: Object.freeze({
        stale: false,
        reason: `No authoritative "${unit}" stops available to step`,
        previousRevision: null,
      }),
    });
  }

  const sorted = [...rawStops]
    .map((s) => {
      validateContractSpan(s);
      return s;
    })
    .sort((a, b) => (a.start !== b.start ? a.start - b.start : a.end - b.end));

  let chosenIndex;
  if (!current) {
    chosenIndex = direction === "next" ? 0 : sorted.length - 1;
  } else if (direction === "next") {
    const idx = sorted.findIndex((s) =>
      s.start > current.start || (s.start === current.start && s.end > current.end)
    );
    chosenIndex = idx !== -1 ? idx : sorted.length - 1;
  } else {
    let idx = -1;
    for (let i = sorted.length - 1; i >= 0; i -= 1) {
      if (sorted[i].start < current.start || (sorted[i].start === current.start && sorted[i].end < current.end)) {
        idx = i;
        break;
      }
    }
    chosenIndex = idx !== -1 ? idx : 0;
  }

  return pinSelection(state, sorted[chosenIndex], {
    origin: "keyboard",
    clearHover: true,
  });
}

/**
 * Pins the authoritative source evidence/attribution span(s) from a Refusal (§4.3).
 */
export function brushFromRefusal(state, refusal) {
  validateRefusal(refusal);
  return brushFromBackwardAttribution(state, refusal.attribution, {
    origin: "refusal",
    note: refusal.cause ?? `Refusal (${refusal.class})`,
  });
}

/**
 * Pins the authoritative source attribution span(s) from a RepairRecord (§4.3).
 */
export function brushFromRepair(state, repairRecord) {
  validateRepairRecord(repairRecord);
  return brushFromBackwardAttribution(state, repairRecord.attribution, {
    origin: "repair",
    note: `Repair ${repairRecord.id} (${repairRecord.rule})`,
  });
}

/**
 * Pins source selection from an engine BackwardAttribution (from accepted pane,
 * refusal, or repair record), preserving `disjoint` multi-range selections and
 * `inserted` anchor/affinity without inventing spans for `unavailable`.
 */
export function brushFromBackwardAttribution(state, attribution, options = {}) {
  validateBackwardAttribution(attribution);
  if (attribution.kind === "unavailable") {
    return Object.freeze({
      ...state,
      hover: null,
      staleNotice: Object.freeze({
        stale: false,
        reason: `Source attribution unavailable: ${attribution.reason}`,
        previousRevision: null,
      }),
    });
  }
  if (attribution.kind === "inserted") {
    const anchor = createAnchor(attribution.anchor);
    const pointSpan = {
      value: anchor.value,
      space: anchor.space,
      start: anchor.offset,
      end: anchor.offset,
    };
    return pinSelection(state, [pointSpan], {
      origin: options.origin ?? "accepted-pane",
      anchor,
      clearHover: true,
      note: options.note ?? `Inserted (${anchor.affinity} affinity)`,
    });
  }
  const spans = attribution.kind === "disjoint" ? attribution.sources : [attribution.source];
  return pinSelection(state, spans, {
    origin: options.origin ?? "accepted-pane",
    clearHover: true,
    note: options.note ?? `${attribution.kind} attribution`,
  });
}

/**
 * Stateful wrapper over the pure selection state transitions with listener notifications.
 */
export class SelectionController {
  #state;
  #listeners = new Set();

  constructor(initialConfig) {
    this.#state = createSelectionState(initialConfig);
  }

  get state() {
    return this.#state;
  }

  get activeSelection() {
    return getActiveSelection(this.#state);
  }

  subscribe(listener) {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  #commit(nextState) {
    if (nextState !== this.#state) {
      this.#state = nextState;
      for (const fn of this.#listeners) {
        fn(this.#state);
      }
    }
    return this.#state;
  }

  setHover(rangesOrSpan, options) {
    return this.#commit(setHoverSelection(this.#state, rangesOrSpan, options));
  }

  clearHover() {
    return this.#commit(clearHoverSelection(this.#state));
  }

  pin(rangesOrSpan, options) {
    return this.#commit(pinSelection(this.#state, rangesOrSpan, options));
  }

  clearPinned() {
    return this.#commit(clearPinnedSelection(this.#state));
  }

  escape() {
    return this.#commit(handleEscapeKey(this.#state));
  }

  setActiveTrack(track) {
    return this.#commit(setActiveTrack(this.#state, track));
  }

  advanceRevision(nextConfig) {
    return this.#commit(advanceSelectionSpecimenRevision(this.#state, nextConfig));
  }

  step(options) {
    return this.#commit(stepSelection(this.#state, options));
  }

  pinNumericRange(inputText, options = {}) {
    const parsed = parseNumericRangeInput(inputText, {
      maxLength: options.maxLength ?? this.#state.maxLength,
      valueId: options.valueId ?? this.#state.valueId,
      spaceId: options.spaceId ?? this.#state.spaceId,
      allowEmpty: options.allowEmpty ?? true,
    });
    if (!parsed.ok) {
      return parsed;
    }
    this.#commit(pinSelection(this.#state, parsed.span, { origin: "numeric-input", clearHover: true }));
    return Object.freeze({ ok: true, span: parsed.span, state: this.#state });
  }

  brushRefusal(refusal) {
    return this.#commit(brushFromRefusal(this.#state, refusal));
  }

  brushRepair(repairRecord) {
    return this.#commit(brushFromRepair(this.#state, repairRecord));
  }

  brushBackwardAttribution(attribution, options) {
    return this.#commit(brushFromBackwardAttribution(this.#state, attribution, options));
  }
}
