/**
 * U64 and index checks, coordinate units, and validators for half-open spans and
 * relations in the text-policy debugger (Protocol 0.5).
 *
 * Pure vanilla ES module — zero external or Node-only dependencies.
 */

export const MAX_U64_BIGINT = 0xffff_ffff_ffff_ffffn;

export const VALID_BYTE_ENCODINGS = Object.freeze([
  "utf-8",
  "utf-16le",
  "utf-16be",
]);

const VALID_RELATION_PRECISIONS = Object.freeze([
  "exact-contribution",
  "covering",
  "observed-geometry",
]);

export class CoordinateError extends Error {
  constructor(code, message, details = undefined) {
    super(message);
    this.name = "CoordinateError";
    this.code = code;
    if (details !== undefined) {
      this.details = details;
    }
  }
}

export function isValidU64(value) {
  if (typeof value !== "string" || !/^(0|[1-9][0-9]*)$/.test(value)) {
    return false;
  }
  return BigInt(value) <= MAX_U64_BIGINT;
}

export function assertValidU64(value, label = "revision") {
  if (!isValidU64(value)) {
    throw new CoordinateError(
      "invalid-u64",
      `${label} must be an unsigned 64-bit decimal string without leading zeros`,
      { value },
    );
  }
  return value;
}

export function isValidIndex(value, maxBound = Number.MAX_SAFE_INTEGER) {
  return Number.isSafeInteger(value) && value >= 0 && value <= maxBound;
}

/**
 * Validates a protocol-level Span ({ value, space, start, end }) against an optional CoordinateSpace.
 */
export function validateContractSpan(span, space = undefined) {
  if (!span || typeof span !== "object" || Array.isArray(span)) {
    throw new CoordinateError("invalid-span", "Span must be an object");
  }
  if (typeof span.value !== "string" || span.value.length === 0) {
    throw new CoordinateError("invalid-value-id", "Span.value must be a non-empty string");
  }
  if (typeof span.space !== "string" || span.space.length === 0) {
    throw new CoordinateError("invalid-space-id", "Span.space must be a non-empty string");
  }
  if (!isValidIndex(span.start) || !isValidIndex(span.end) || span.start > span.end) {
    throw new CoordinateError(
      "invalid-span-bounds",
      `Span must satisfy 0 <= start <= end as safe integers (got [${span.start}, ${span.end}))`,
    );
  }
  if (space) {
    if (span.value !== space.value) {
      throw new CoordinateError(
        "value-mismatch",
        `Span value ${span.value} does not match CoordinateSpace value ${space.value}`,
      );
    }
    if (span.space !== space.id) {
      throw new CoordinateError(
        "space-mismatch",
        `Span space ${span.space} does not match CoordinateSpace id ${space.id}`,
      );
    }
    if (space.extent.kind === "complete" && span.end > space.extent.length) {
      throw new CoordinateError(
        "span-out-of-bounds",
        `Span end ${span.end} exceeds complete extent length ${space.extent.length}`,
      );
    }
    if (space.extent.kind === "partial-prefix" && span.end > space.extent.known_prefix_length) {
      throw new CoordinateError(
        "span-out-of-bounds",
        `Span end ${span.end} exceeds known prefix length ${space.extent.known_prefix_length}`,
      );
    }
  }
  return span;
}

export function validateRelation(relation) {
  if (!relation || typeof relation !== "object" || Array.isArray(relation)) {
    throw new CoordinateError("invalid-relation", "Relation must be an object");
  }
  if (typeof relation.id !== "string" || relation.id.length === 0) {
    throw new CoordinateError("invalid-relation", "Relation.id must be a non-empty string");
  }
  if (!VALID_RELATION_PRECISIONS.includes(relation.precision)) {
    throw new CoordinateError(
      "unknown-relation-precision",
      `Unsupported Relation.precision: ${String(relation.precision)}`,
    );
  }
  if (typeof relation.semantics !== "string" || relation.semantics.length === 0) {
    throw new CoordinateError("invalid-relation", "Relation.semantics must be a non-empty string");
  }
  if (!Array.isArray(relation.sources) || !Array.isArray(relation.targets)) {
    throw new CoordinateError("invalid-relation", "Relation sources and targets must be arrays");
  }
  for (const s of relation.sources) validateContractSpan(s);
  for (const t of relation.targets) validateContractSpan(t);
  return relation;
}

/**
 * Where UTF-8 byte offsets of `text` fall in the text as the browser holds it, in one pass: for
 * each offset, its UTF-16 index and its 1-based line and column. Lines count line feeds and
 * columns count code points from the line's start, as the engine's review counts them. The
 * engine's change records count UTF-8 bytes; the page's text, selections and markers count UTF-16
 * units, so this is the one place one becomes the other. An offset inside a character or past the
 * end throws.
 */
export function locateUtf8Offsets(text, offsets) {
  const pending = [...new Set(offsets)].sort((a, b) => a - b);
  const found = new Map();
  let utf8 = 0;
  let utf16 = 0;
  let line = 1;
  let column = 1;
  let next = 0;
  const settle = () => {
    while (next < pending.length && pending[next] <= utf8) {
      if (pending[next] !== utf8) {
        throw new CoordinateError("split-character", `UTF-8 offset ${pending[next]} is inside a character`);
      }
      found.set(utf8, Object.freeze({ utf16, line, column }));
      next += 1;
    }
  };
  for (const ch of text) {
    settle();
    if (next === pending.length) break;
    const cp = ch.codePointAt(0);
    utf8 += cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
    utf16 += ch.length;
    if (cp === 0x0a) {
      line += 1;
      column = 1;
    } else {
      column += 1;
    }
  }
  settle();
  if (next < pending.length) {
    throw new CoordinateError("span-out-of-bounds", `UTF-8 offset ${pending[next]} is past the end of the text`);
  }
  return found;
}
