/**
 * Zero-dependency ES module bindings for the text-policy WebAssembly module.
 * Works in Node 18+ and browsers with no bundler or external packages.
 *
 * `policy.admit` says whether a policy accepts a text: the stable admission ABI, version
 * `ABI_VERSION_MAJOR`.`ABI_VERSION_MINOR`. Loading a module of another major version, or of an
 * earlier minor version, throws STATUS_UNSUPPORTED before any other call.
 *
 * `inspect` counts what a text contains under one edition, `review` classifies what in it
 * deserves attention with `review`, a refusal's `findings` group its violations by location,
 * its `descriptions` put each finding in words, `policy.check` gives what a form shows in one
 * call, `scalarLabels` names characters, and `transform` and `policy.clean` run a recipe of
 * transforms the caller chose. All are experimental: the binding checks that the module
 * implements experimental tier `EXPERIMENTAL_ABI_VERSION` with every call it uses (and for
 * inspection the format `INSPECTION_FORMAT`); `inspect`, `review`, `check`, `scalarLabels`,
 * `transform` and `clean` throw STATUS_UNSUPPORTED otherwise, without calling the module, and a
 * refusal's `findings` and `descriptions` are then null. Admission works either way.
 *
 * `catalogue()` and `explain()` give the shared catalogue's English explanations and next steps,
 * keyed by IDs that stay when the words change.
 *
 * Each returns a plain object: the records of the library's JSON, which the text-policy FFI
 * guide specifies, with an `outcome`. A JS string passes as its UTF-16 code units and is located
 * in them, the indices `text.slice(start, end)` uses; bytes are located in bytes. A refusal's
 * `violations` are an array with `total` and `truncated`. A
 * repair's `surviving` is a range of UTF-16 code units of the accepted text; its `before` counts
 * UTF-8 bytes of the repair pass's input.
 */

import { chooseWasmModule } from "./wasm-simd.mjs";

/** The admission ABI's major version this binding is written for: `TP_ABI_VERSION_MAJOR`. */
export const ABI_VERSION_MAJOR = 1;
/** The admission ABI's minor version this binding needs at least: `TP_ABI_VERSION_MINOR`. */
export const ABI_VERSION_MINOR = 0;
/** The experimental tier whose layouts and calls this binding uses: `tp_experimental_api(7)`. */
export const EXPERIMENTAL_ABI_VERSION = 7;
/** The inspection result format this binding reads, which every inspection result carries. */
export const INSPECTION_FORMAT = "inspection-experimental-3";

export const STATUS_OK = 0;
export const STATUS_INVALID_ARGUMENT = 1;
export const STATUS_POLICY_ERROR = 2;
export const STATUS_ALLOCATION_FAILED = 3;
export const STATUS_BUFFER_TOO_SMALL = 4;
export const STATUS_UNSUPPORTED = 5;
export const STATUS_INTERNAL_ERROR = 6;
export const STATUS_INPUT_TOO_LARGE = 7;
export const STATUS_OUTPUT_CAPACITY = 8;
export const STATUS_STORAGE_CAPACITY = 9;

// Each result's `outcome` is a name, which a log line shows as it is: an admission's "pass" or
// "refuse", an inspection's or cleaning's "complete" or "invalid_encoding", and a review's "clear",
// "attention" or "invalid", the review document's own word.
export const OUTCOME_PASS = "pass";
export const OUTCOME_REFUSE = "refuse";

export const INSPECTION_COMPLETE = "complete";
export const INSPECTION_INVALID_ENCODING = "invalid_encoding";

export const REVIEW_CLEAR = "clear";
export const REVIEW_ATTENTION = "attention";
export const REVIEW_INVALID_ENCODING = "invalid";

export const CLEANING_COMPLETE = "complete";
export const CLEANING_INVALID_ENCODING = "invalid_encoding";

// The library's outcome codes, `TP_OUTCOME_*` and the like, by the name each result carries.
const ADMISSION_OUTCOMES = { 1: OUTCOME_PASS, 2: OUTCOME_REFUSE };
const INSPECTION_OUTCOMES = { 1: INSPECTION_COMPLETE, 2: INSPECTION_INVALID_ENCODING };
const CLEANING_OUTCOMES = { 1: CLEANING_COMPLETE, 2: CLEANING_INVALID_ENCODING };
const REVIEW_OUTCOMES = { 1: REVIEW_CLEAR, 2: REVIEW_ATTENTION, 3: REVIEW_INVALID_ENCODING };

export const ENCODING_UTF8 = 1;
export const ENCODING_UTF16_NATIVE = 2;
export const ENCODING_UTF16_LE = 3;
export const ENCODING_UTF16_BE = 4;

// What is wrong with a policy string `Policy.parse` refuses: a `TextPolicyError`'s `kind`.
// UNSUPPORTED_VERSION, UNSUPPORTED_EDITION, UNKNOWN_ID and FEATURE_DISABLED say the string names a
// later format version or something this module does not have: the policy is unavailable here, so keep the pin and change
// the module or migrate the pin. Every other kind says the string is not a policy.
export const POLICY_ERROR_INVALID_SYNTAX = 1;
export const POLICY_ERROR_UNSUPPORTED_VERSION = 2;
export const POLICY_ERROR_UNSUPPORTED_EDITION = 3;
export const POLICY_ERROR_UNKNOWN_ID = 4;
export const POLICY_ERROR_DUPLICATE = 5;
export const POLICY_ERROR_REDUNDANT_SETTING = 6;
export const POLICY_ERROR_NONCANONICAL = 7;
export const POLICY_ERROR_CHECKSUM_MISMATCH = 8;
export const POLICY_ERROR_UNEXPECTED_CHECKSUM = 9;
export const POLICY_ERROR_NO_REPAIR = 10;
export const POLICY_ERROR_CONFLICTING_LIMITS = 11;
export const POLICY_ERROR_INTEGER_OUT_OF_RANGE = 12;
export const POLICY_ERROR_FEATURE_DISABLED = 13;
export const POLICY_ERROR_INVALID_REPERTOIRE_SCALAR = 14;

// The growable structs start with their `uint32_t size`, which the binding sets.
const OPTIONS_STRUCT_SIZE = 32;
const POLICY_ERROR_STRUCT_SIZE = 40;
/** `tp_input_t` on wasm32: encoding @0, ptr @4, len @8. */
const INPUT_STRUCT_SIZE = 12;
/** `tp_diagnostic_t` on wasm32: size @0, status @4, buf @8, cap @12, len @16. */
const DIAGNOSTIC_STRUCT_SIZE = 20;
/** The room a diagnostic gets first; a longer one is asked for again with room for all of it. */
const DIAGNOSTIC_CAP = 1024;

/**
 * The C layout of a struct on wasm32, where pointers and `size_t` take 4 bytes: each member at
 * the next multiple of its size, and the whole padded to its largest member.
 */
function wasm32Layout(members) {
  const offsets = {};
  let size = 0;
  let align = 1;
  for (const [name, bytes] of members) {
    size = Math.ceil(size / bytes) * bytes;
    offsets[name] = size;
    size += bytes;
    align = Math.max(align, bytes);
  }
  return { offsets, size: Math.ceil(size / align) * align };
}

/** `tp_inspection_request_t` of experimental tier `EXPERIMENTAL_ABI_VERSION`. */
const INSPECTION_REQUEST = wasm32Layout([
  ["occurrences", 4],
  ["occurrences_per_feature", 4],
  ["characters", 4],
  ["scalars", 4],
  ["every_rule", 1],
  ["packs", 1],
  ["skip_plain_whitespace", 1],
  ["rules", 4],
  ["rules_len", 4],
]);

/**
 * The experimental calls this binding makes. A WebAssembly module exports them by name exactly
 * when `tp_experimental_api(7)` is nonzero; the binding uses the tier only when all are there.
 */
const EXPERIMENTAL_EXPORTS = [
  "tp_admission_findings_json",
  "tp_admission_finding_count",
  "tp_admission_finding_describe",
  "tp_inspection_format",
  "tp_inspect_bytes",
  "tp_inspect_utf16",
  "tp_inspection_outcome",
  "tp_inspection_json",
  "tp_inspection_free",
  "tp_review_bytes",
  "tp_review_utf16",
  "tp_review_outcome",
  "tp_review_json",
  "tp_review_free",
  "tp_transform_bytes",
  "tp_transform_utf16",
  "tp_clean_bytes",
  "tp_clean_utf16",
  "tp_cleaning_outcome",
  "tp_cleaning_proposed_utf8",
  "tp_cleaning_admission",
  "tp_cleaning_json",
  "tp_cleaning_free",
  "tp_check_bytes",
  "tp_check_utf16",
  "tp_scalar_name",
  "tp_admit_many",
];

const SCALAR_HEX_RE = /^u([0-9a-f]{4}|[1-9a-f][0-9a-f]{4,5})$/;
const SCALAR_LIKE_RE = /^u[0-9a-fA-F]+$/;

function parseScalarSpan(item) {
  if (typeof item !== "string" || item.includes("@") || (!SCALAR_LIKE_RE.test(item) && !item.includes(".."))) {
    return null;
  }
  const parts = item.split("..");
  if (parts.length !== 1 && parts.length !== 2) {
    throw new TextPolicyError(STATUS_POLICY_ERROR, `invalid scalar span ${JSON.stringify(item)}`);
  }
  const values = parts.map((part) => {
    const match = SCALAR_HEX_RE.exec(part);
    if (!match) {
      throw new TextPolicyError(STATUS_POLICY_ERROR, `invalid scalar span ${JSON.stringify(item)}`);
    }
    const cp = Number.parseInt(match[1], 16);
    if (cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) {
      throw new TextPolicyError(STATUS_POLICY_ERROR, `invalid scalar value in ${JSON.stringify(item)}`);
    }
    return cp;
  });
  const start = values[0];
  const end = values[values.length - 1];
  if (start > end || (start <= 0xd7ff && end >= 0xe000)) {
    throw new TextPolicyError(STATUS_POLICY_ERROR, `invalid scalar range ${JSON.stringify(item)}`);
  }
  return [start, end];
}

// Builder constants of the C ABI, by the names the policy string uses.
const ACTIONS = { permit: 1, reject: 2, repair: 3 };
const UNITS = { bytes: 1, scalars: 2, utf16: 3, graphemes: 4 };
const BOMS = { text: 1, strip: 2 };

const MAX_U64 = 0xffff_ffff_ffff_ffffn;
// Input and output caps above this count as this: the most the library addresses.
const CAP_CEILING = 0xffff_ffffn;
const MAX_SAFE_BIGINT = BigInt(Number.MAX_SAFE_INTEGER);
const IS_LITTLE_ENDIAN = new Uint8Array(new Uint16Array([0x0001]).buffer)[0] === 1;

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const lossyUtf8Decoder = new TextDecoder("utf-8", { fatal: false, ignoreBOM: true });

// Each status's constant name less `STATUS_`.
const STATUS_NAMES = {
  [STATUS_OK]: "OK",
  [STATUS_INVALID_ARGUMENT]: "INVALID_ARGUMENT",
  [STATUS_POLICY_ERROR]: "POLICY_ERROR",
  [STATUS_ALLOCATION_FAILED]: "ALLOCATION_FAILED",
  [STATUS_BUFFER_TOO_SMALL]: "BUFFER_TOO_SMALL",
  [STATUS_UNSUPPORTED]: "UNSUPPORTED",
  [STATUS_INTERNAL_ERROR]: "INTERNAL_ERROR",
  [STATUS_INPUT_TOO_LARGE]: "INPUT_TOO_LARGE",
  [STATUS_OUTPUT_CAPACITY]: "OUTPUT_CAPACITY",
  [STATUS_STORAGE_CAPACITY]: "STORAGE_CAPACITY",
};

// Each policy error kind's constant name.
const POLICY_ERROR_NAMES = {
  [POLICY_ERROR_INVALID_SYNTAX]: "POLICY_ERROR_INVALID_SYNTAX",
  [POLICY_ERROR_UNSUPPORTED_VERSION]: "POLICY_ERROR_UNSUPPORTED_VERSION",
  [POLICY_ERROR_UNSUPPORTED_EDITION]: "POLICY_ERROR_UNSUPPORTED_EDITION",
  [POLICY_ERROR_UNKNOWN_ID]: "POLICY_ERROR_UNKNOWN_ID",
  [POLICY_ERROR_DUPLICATE]: "POLICY_ERROR_DUPLICATE",
  [POLICY_ERROR_REDUNDANT_SETTING]: "POLICY_ERROR_REDUNDANT_SETTING",
  [POLICY_ERROR_NONCANONICAL]: "POLICY_ERROR_NONCANONICAL",
  [POLICY_ERROR_CHECKSUM_MISMATCH]: "POLICY_ERROR_CHECKSUM_MISMATCH",
  [POLICY_ERROR_UNEXPECTED_CHECKSUM]: "POLICY_ERROR_UNEXPECTED_CHECKSUM",
  [POLICY_ERROR_NO_REPAIR]: "POLICY_ERROR_NO_REPAIR",
  [POLICY_ERROR_CONFLICTING_LIMITS]: "POLICY_ERROR_CONFLICTING_LIMITS",
  [POLICY_ERROR_INTEGER_OUT_OF_RANGE]: "POLICY_ERROR_INTEGER_OUT_OF_RANGE",
  [POLICY_ERROR_FEATURE_DISABLED]: "POLICY_ERROR_FEATURE_DISABLED",
  [POLICY_ERROR_INVALID_REPERTOIRE_SCALAR]: "POLICY_ERROR_INVALID_REPERTOIRE_SCALAR",
};

// The input encodings by name: the names an admission record's `ingress.encoding` uses.
const ENCODINGS = {
  "utf-8": ENCODING_UTF8,
  "utf-16le": ENCODING_UTF16_LE,
  "utf-16be": ENCODING_UTF16_BE,
  "utf-16": ENCODING_UTF16_NATIVE,
};

/**
 * A failed call: `status` is one of the STATUS_ constants, and `statusName` its name, such as
 * "STATUS_INPUT_TOO_LARGE". A policy string `Policy.parse` refuses also gives its `kind`, one of the
 * POLICY_ERROR_* constants, `kindName`, that constant's name, and `span`, the `[start, end]` byte
 * range that shows the defect; `isUnavailable()` says whether the pin is unavailable in this module
 * rather than invalid. The edition a refused pin names, for every kind but INVALID_SYNTAX,
 * UNSUPPORTED_VERSION and CHECKSUM_MISMATCH (UNKNOWN_ID and NO_REPAIR included), or one that
 * `Policy.build`, `policy.withEdition` or `inspect` was given but the module does not install,
 * comes as `requestedEdition`, with the installed edition IDs as `installedEditions`; both are
 * null otherwise. A cap that stopped a call (STATUS_INPUT_TOO_LARGE, STATUS_OUTPUT_CAPACITY,
 * STATUS_STORAGE_CAPACITY) gives `resource` ("input", "output" or "storage"), `limit`, the
 * configured maximum, `actual`, the size the call needed, exact when `actualExact` and
 * otherwise a lower bound, and `unit`, "bytes" or, for options from `policy.optionsForText`,
 * "utf16_units": enough to say "too large to check, maximum 64 KiB" without inventing a length
 * violation. All are null otherwise.
 */
export class TextPolicyError extends Error {
  #unavailable;

  constructor(status, message, kind = null, span = null, details = {}) {
    super(message);
    this.name = "TextPolicyError";
    this.status = status;
    this.statusName = STATUS_NAMES[status] === undefined ? null : `STATUS_${STATUS_NAMES[status]}`;
    this.kind = kind;
    this.kindName = kind === null ? null : POLICY_ERROR_NAMES[kind] ?? null;
    this.span = span;
    this.requestedEdition = details.requestedEdition ?? null;
    this.installedEditions = details.installedEditions ?? null;
    this.resource = details.resource ?? null;
    this.limit = details.limit ?? null;
    this.actual = details.actual ?? null;
    this.actualExact = details.actualExact ?? null;
    this.unit = details.unit ?? null;
    this.#unavailable = details.unavailable ?? false;
  }

  /**
   * True when `Policy.parse` refused the pin because it names a later format version, or an
   * edition or definition this module does not have: keep the pin, and change the module or
   * migrate the pin. False for an invalid pin and for every other error.
   */
  isUnavailable() {
    return this.#unavailable;
  }
}

function toU64BigInt(value, name) {
  if (typeof value === "bigint") {
    if (value < 0n || value > MAX_U64) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `${name} out of u64 range`);
    }
    return value;
  }
  if (typeof value === "number") {
    if (!Number.isSafeInteger(value) || value < 0) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        `${name} must be a non-negative safe integer or BigInt`,
      );
    }
    return BigInt(value);
  }
  throw new TypeError(`${name} must be a number or BigInt, got ${describe(value)}`);
}

function toU32(value, name) {
  if (typeof value !== "number") {
    throw new TypeError(`${name} must be a number, got ${describe(value)}`);
  }
  if (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff) {
    throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `${name} must be a uint32`);
  }
  return value >>> 0;
}

function u64ToSafeJsNumber(big) {
  return big <= MAX_SAFE_BIGINT ? Number(big) : big;
}

function checkStatus(status, context, detail) {
  if (status !== STATUS_OK) {
    throw statusError(status, context, detail);
  }
}

/** The error a failed `status` of the call `context` throws. */
function statusError(status, context, detail) {
  const name = STATUS_NAMES[status] ?? `UNKNOWN(${status})`;
  const msg = detail ? `${context} failed with ${name}: ${detail}` : `${context} failed with ${name}`;
  return new TextPolicyError(status, msg);
}

function choice(table, value, kind) {
  if (typeof value !== "string") {
    throw new TypeError(`${kind} must be a string, got ${describe(value)}`);
  }
  if (!Object.hasOwn(table, value)) {
    const names = Object.keys(table)
      .map((name) => JSON.stringify(name))
      .join(", ");
    throw new TextPolicyError(
      STATUS_INVALID_ARGUMENT,
      `${kind} must be one of ${names}, got ${JSON.stringify(value)}`,
    );
  }
  return table[value];
}

// The members each options object takes. Any other member throws a TypeError, as an unknown
// keyword does in Python, so a misspelled or guessed name, such as `rules` for `actions`, is never
// silently ignored. A bounds object is data, like Python's dict, so an unknown member of one
// throws STATUS_INVALID_ARGUMENT instead.
const LOAD_MEMBERS = ["simd"];
const BUILD_MEMBERS = ["edition", "repertoire", "preset", "refuseHiddenDeletions", "actions", "limits", "bom"];
const OPTIONS_MEMBERS = ["inputBytes", "outputBytes", "storageBytes"];
const ADMIT_MEMBERS = ["encoding", "diagnostic"];
const INSPECT_MEMBERS = [
  "encoding",
  "rules",
  "packs",
  "occurrences",
  "occurrencesPerFeature",
  "characters",
  "skipPlainWhitespace",
  "scalars",
];
const REVIEW_MEMBERS = ["encoding", "medium", "shown"];
const CLEAN_MEMBERS = ["encoding"];
const BOUND_MEMBERS = ["min", "max"];
/** `TP_MEDIUM_*`: where a reviewed text came from. */
const MEDIUMS = { file: 1, string: 2 };

/** Throw a TypeError unless `value` is a plain object. */
function plainObject(value, what) {
  if (Object.prototype.toString.call(value) !== "[object Object]") {
    throw new TypeError(`${what} must be a plain object, got ${describe(value)}`);
  }
  return value;
}

/**
 * Throw unless every own member of `value` is in `allowed`: a TypeError, or for a data object such
 * as a bounds object STATUS_INVALID_ARGUMENT.
 */
function checkMembers(value, allowed, what, data = false) {
  const unknown = Object.keys(value).find((key) => !allowed.includes(key));
  if (unknown !== undefined) {
    const message = `${what} has no member ${JSON.stringify(unknown)}; its members are ${allowed.join(", ")}`;
    throw data ? new TextPolicyError(STATUS_INVALID_ARGUMENT, message) : new TypeError(message);
  }
  return value;
}


function normalizeEncoding(encoding) {
  if (encoding === undefined || encoding === null) {
    return ENCODING_UTF8;
  }
  if (typeof encoding === "number" && Object.values(ENCODINGS).includes(encoding)) {
    return encoding;
  }
  if (typeof encoding === "string" && Object.hasOwn(ENCODINGS, encoding)) {
    return ENCODINGS[encoding];
  }
  if (typeof encoding !== "string" && typeof encoding !== "number") {
    throw new TypeError(`encoding must be a string or an ENCODING_ constant, got ${describe(encoding)}`);
  }
  const names = Object.keys(ENCODINGS)
    .map((name) => JSON.stringify(name))
    .join(", ");
  throw new TextPolicyError(
    STATUS_INVALID_ARGUMENT,
    `encoding must be one of ${names} or an ENCODING_ constant, got ${describe(encoding)}`,
  );
}

/** A value as an error message names it: a string quoted, an object by its kind. */
function describe(value) {
  if (typeof value === "string") return JSON.stringify(value);
  if (value === null || typeof value !== "object") return String(value);
  if (Array.isArray(value)) return "an array";
  if (Object.prototype.toString.call(value) === "[object Object]") return "a plain object";
  return `a ${value.constructor?.name ?? "value"}`;
}

/** `input` as a string or a Uint8Array: an ArrayBuffer is viewed, not copied. */
function asInput(input, what) {
  if (typeof input === "string" || input instanceof Uint8Array) return input;
  if (input instanceof ArrayBuffer) return new Uint8Array(input);
  throw new TypeError(`${what} must be a string, a Uint8Array or an ArrayBuffer, got ${describe(input)}`);
}

/**
 * `{ items, total, truncated }` as an array of its items with `total` and `truncated`, whose
 * JSON is the record's form again.
 */
function keptList(record) {
  const { items, total, truncated } = record;
  return Object.defineProperties(items, {
    total: { value: total, enumerable: true },
    truncated: { value: truncated, enumerable: true },
    toJSON: { value: () => ({ items: [...items], total, truncated }) },
  });
}

/** The longest string, in UTF-16 code units, options from `policy.optionsForText` take. */
const TEXT_LIMITS = new WeakMap();

/** The most bytes `tp_scalar_name` writes: room for any name in one call. */
const NAME_CAP = 128;

/**
 * Caps for one call, matching `tp_options_t`: the input (2 bytes per UTF-16 code unit), the
 * output text and the working storage, in bytes. Zero caps refuse every non-empty input. Any
 * member but `inputBytes`, `outputBytes` and `storageBytes`, given to the constructor or added
 * later, throws a TypeError.
 */
export class Options {
  constructor(fields = {}) {
    checkMembers(plainObject(fields, "the Options argument"), OPTIONS_MEMBERS, "the Options argument");
    this.inputBytes = toU64BigInt(fields.inputBytes ?? 0, "inputBytes");
    this.outputBytes = toU64BigInt(fields.outputBytes ?? 0, "outputBytes");
    this.storageBytes = toU64BigInt(fields.storageBytes ?? 0, "storageBytes");
  }
}

function requireOptions(options, context) {
  if (!(options instanceof Options)) {
    throw new TypeError(
      `${context} takes an Options, such as tp.Options.forMaxInput(maxInputBytes), got ${describe(options)}`,
    );
  }
  checkMembers(options, OPTIONS_MEMBERS, "an Options object");
}

/**
 * How `input` reaches the library: as native UTF-16 code units (a JS string, or bytes declared
 * "utf-16") or as bytes in `encoding`. An input longer than the input cap of
 * `options`, or than 4294967295 bytes whatever the cap, throws STATUS_INPUT_TOO_LARGE before
 * anything copies it into WASM memory.
 */
function inputForm(input, encoding, options) {
  let byteLength;
  let enc;
  if (typeof input === "string") {
    if (encoding !== undefined && normalizeEncoding(encoding) !== ENCODING_UTF16_NATIVE) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        'a string passes as its UTF-16 code units, encoding "utf-16"; pass bytes for another encoding',
      );
    }
    enc = ENCODING_UTF16_NATIVE;
    byteLength = input.length * 2;
  } else if (input instanceof Uint8Array) {
    enc = normalizeEncoding(encoding);
    if (enc === ENCODING_UTF16_NATIVE && input.byteLength % 2 !== 0) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, '"utf-16" bytes must have an even length');
    }
    byteLength = input.byteLength;
  }
  const maxUnits = TEXT_LIMITS.get(options);
  if (typeof input === "string" && maxUnits !== undefined && input.length > maxUnits) {
    throw new TextPolicyError(
      STATUS_INPUT_TOO_LARGE,
      `input not read: ${input.length} UTF-16 units, more than the ${maxUnits} the field takes`,
      null,
      null,
      { resource: "input", limit: maxUnits, actual: input.length, actualExact: true, unit: "utf16_units" },
    );
  }
  const given = toU64BigInt(options.inputBytes, "inputBytes");
  const cap = given < CAP_CEILING ? given : CAP_CEILING;
  if (BigInt(byteLength) > cap) {
    throw new TextPolicyError(
      STATUS_INPUT_TOO_LARGE,
      `input not read: ${byteLength} bytes, longer than the ${cap}-byte input cap`,
      null,
      null,
      { resource: "input", limit: u64ToSafeJsNumber(cap), actual: byteLength, actualExact: true, unit: "bytes" },
    );
  }
  return { units: enc === ENCODING_UTF16_NATIVE, enc };
}

/** Throw a module's output or storage cap failure with its resource and maximum. */
function checkCapacity(status, options) {
  const error = capacityError(status, options);
  if (error !== null) {
    throw error;
  }
}

/** A module's output or storage cap failure with its resource and maximum, or null. */
function capacityError(status, options) {
  const resource = { [STATUS_OUTPUT_CAPACITY]: "output", [STATUS_STORAGE_CAPACITY]: "storage" }[status];
  if (resource === undefined) {
    return null;
  }
  const limit = toU64BigInt(resource === "output" ? options.outputBytes : options.storageBytes, resource);
  return new TextPolicyError(status, `no decision: the call needs more ${resource} than its ${limit}-byte cap`, null, null, {
    resource,
    limit: u64ToSafeJsNumber(limit),
    actual: u64ToSafeJsNumber(limit + 1n),
    actualExact: false,
    unit: "bytes",
  });
}

/**
 * Rewrite in place each repair's `surviving`, which the library counts in UTF-8 bytes of the
 * accepted text `utf8`, as UTF-16 code units of the string it decodes to: the indices `slice`
 * takes. `before` counts UTF-8 bytes of a repair pass's input, which the caller never holds, and
 * stays as it is.
 */
function survivingInUtf16Units(repairs, utf8) {
  inUtf16Units(
    repairs.map(({ surviving }) => surviving).filter((surviving) => surviving !== null),
    utf8,
  );
}

/** Every range of an admission record into the admitted text: locations, repair sources, a consumed signature. */
function admittedSpans(record) {
  const spans = [];
  const add = (location) => {
    if (location.span !== undefined) {
      spans.push(location.span);
    }
    spans.push(...(location.spans ?? []));
  };
  if (record.ingress.consumed_signature !== null) {
    spans.push(record.ingress.consumed_signature);
  }
  for (const repair of record.repairs ?? []) {
    add(repair.source);
  }
  for (const violation of record.violations?.items ?? []) {
    add(violation.location);
  }
  return spans;
}

/** Every range of a refusal's findings into the admitted text: each location and edited character, a consumed signature. */
function findingSpans(findings) {
  const spans = [];
  if (findings.ingress.consumed_signature !== null) {
    spans.push(findings.ingress.consumed_signature);
  }
  for (const item of findings.items) {
    for (const location of [item.location, item.edited?.location ?? {}]) {
      if (location.span !== undefined) {
        spans.push(location.span);
      }
      spans.push(...(location.spans ?? []));
    }
  }
  return spans;
}

/**
 * Rewrite in place every offset of `spans`, which count UTF-8 bytes of `utf8`, as UTF-16 code
 * units of the string it decodes to: the indices `slice` takes. One pass over the bytes, up to
 * the last offset.
 */
function inUtf16Units(spans, utf8) {
  const slots = [];
  for (const span of spans) {
    slots.push([span[0], span, 0], [span[1], span, 1]);
  }
  slots.sort((a, b) => a[0] - b[0]);
  let byte = 0;
  let units = 0;
  for (const [offset, span, i] of slots) {
    while (byte < offset) {
      const lead = utf8[byte];
      byte += lead < 0x80 ? 1 : lead < 0xe0 ? 2 : lead < 0xf0 ? 3 : 4;
      units += lead < 0xf0 ? 1 : 2;
    }
    if (byte !== offset) {
      throw new TextPolicyError(STATUS_INTERNAL_ERROR, `offset ${offset} splits a character`);
    }
    span[i] = units;
  }
}

class WasmRuntime {
  constructor(instance) {
    this.exports = instance.exports;
    this.memory = instance.exports.memory;
    if (!this.memory || typeof this.exports.tp_abi_version !== "function") {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "invalid text-policy WASM module exports");
    }
    const ver = this.exports.tp_abi_version() >>> 0;
    const major = ver >>> 16;
    const minor = ver & 0xffff;
    if (major !== ABI_VERSION_MAJOR || minor < ABI_VERSION_MINOR) {
      throw new TextPolicyError(
        STATUS_UNSUPPORTED,
        `the module implements text-policy ABI ${major}.${minor}; this binding needs ABI ` +
          `${ABI_VERSION_MAJOR}.${ABI_VERSION_MINOR} or a later ${ABI_VERSION_MAJOR}.x`,
      );
    }
    // Whether the module implements the experimental tier this binding uses, with every call it
    // makes: never call an export that is not there.
    this.experimental =
      typeof this.exports.tp_experimental_api === "function" &&
      this.exports.tp_experimental_api(EXPERIMENTAL_ABI_VERSION) !== 0 &&
      EXPERIMENTAL_EXPORTS.every((name) => typeof this.exports[name] === "function");
    // Lazily probed on first catalogue()/explain() call so loading never invokes extra exports.
    this.hasCatalogue = null;
  }

  /** Probe once whether the module includes the shared catalogue (the `describe` feature). */
  checkCatalogue() {
    if (this.hasCatalogue === null) {
      this.hasCatalogue =
        typeof this.exports.tp_catalogue_json === "function" &&
        this.withAlloc(4, (outLen) => (this.exports.tp_catalogue_json(0, 0, outLen) >>> 0) !== STATUS_UNSUPPORTED);
    }
    if (!this.hasCatalogue) {
      throw new TextPolicyError(STATUS_UNSUPPORTED, "the module does not include the catalogue (describe feature)");
    }
  }

  /** Throw STATUS_UNSUPPORTED unless the module implements the experimental tier this binding uses. */
  checkExperimental() {
    if (!this.experimental) {
      throw new TextPolicyError(
        STATUS_UNSUPPORTED,
        `the module does not implement experimental tier ${EXPERIMENTAL_ABI_VERSION}, which this binding uses`,
      );
    }
  }

  /**
   * Throw STATUS_UNSUPPORTED unless the module takes the inspection request this binding writes
   * and writes the format it reads.
   */
  checkInspection() {
    this.checkExperimental();
    const tag = lossyUtf8Decoder.decode(
      this.readBorrowedBytes(
        (outPtr, outLen) => this.exports.tp_inspection_format(outPtr, outLen),
        "tp_inspection_format",
      ),
    );
    if (tag !== INSPECTION_FORMAT) {
      throw new TextPolicyError(
        STATUS_UNSUPPORTED,
        `the module writes inspection format ${JSON.stringify(tag)}; this binding reads ${JSON.stringify(INSPECTION_FORMAT)}`,
      );
    }
  }

  alloc(size) {
    const uSize = size >>> 0;
    const ptr = this.exports.tp_wasm_alloc(uSize) >>> 0;
    if (ptr === 0) {
      throw new TextPolicyError(STATUS_ALLOCATION_FAILED, `tp_wasm_alloc(${uSize}) returned NULL`);
    }
    return ptr;
  }

  dealloc(ptr, size) {
    if (ptr !== 0) {
      this.exports.tp_wasm_dealloc(ptr >>> 0, size >>> 0);
    }
  }

  withAlloc(size, fn) {
    const ptr = this.alloc(size);
    try {
      return fn(ptr);
    } finally {
      this.dealloc(ptr, size);
    }
  }

  view() {
    return new DataView(this.memory.buffer);
  }

  copyBytesToWasm(bytes) {
    if (bytes.length === 0) {
      return { ptr: 0, len: 0 };
    }
    const ptr = this.alloc(bytes.length);
    new Uint8Array(this.memory.buffer, ptr, bytes.length).set(bytes);
    return { ptr, len: bytes.length };
  }

  copyUtf16StringToWasm(str) {
    const unitsLen = str.length;
    if (unitsLen === 0) {
      return { ptr: 0, len: 0 };
    }
    const byteLen = unitsLen * 2;
    const ptr = this.alloc(byteLen);
    if (IS_LITTLE_ENDIAN) {
      const view = new Uint16Array(this.memory.buffer, ptr, unitsLen);
      for (let i = 0; i < unitsLen; i += 1) {
        view[i] = str.charCodeAt(i);
      }
    } else {
      const dv = this.view();
      for (let i = 0; i < unitsLen; i += 1) {
        dv.setUint16(ptr + i * 2, str.charCodeAt(i), true);
      }
    }
    return { ptr, len: byteLen };
  }

  /**
   * Run `fn(ptr, len)` with `input` in WASM memory, `len` counting code units for the native
   * UTF-16 form and bytes otherwise.
   */
  withInput(input, units, fn) {
    const { ptr, len } =
      typeof input === "string" ? this.copyUtf16StringToWasm(input) : this.copyBytesToWasm(input);
    try {
      return fn(ptr, units ? len / 2 : len);
    } finally {
      this.dealloc(ptr, len);
    }
  }

  withOptions(options, fn) {
    const inputBytes = toU64BigInt(options.inputBytes, "inputBytes");
    const outputBytes = toU64BigInt(options.outputBytes, "outputBytes");
    const storageBytes = toU64BigInt(options.storageBytes, "storageBytes");
    return this.withAlloc(OPTIONS_STRUCT_SIZE, (ptr) => {
      const dv = this.view();
      dv.setUint32(ptr + 0, OPTIONS_STRUCT_SIZE, true);
      dv.setUint32(ptr + 4, 0, true);
      dv.setBigUint64(ptr + 8, inputBytes, true);
      dv.setBigUint64(ptr + 16, outputBytes, true);
      dv.setBigUint64(ptr + 24, storageBytes, true);
      return fn(ptr);
    });
  }

  readSizedBytes(callFn, context, initialCap = 1024) {
    return this.withAlloc(4, (outLenPtr) => {
      let bufPtr = this.alloc(initialCap);
      let cap = initialCap;
      try {
        let status = callFn(bufPtr, cap, outLenPtr) >>> 0;
        let needed = this.view().getUint32(outLenPtr, true);
        if (status === STATUS_BUFFER_TOO_SMALL) {
          this.dealloc(bufPtr, cap);
          bufPtr = 0;
          cap = needed;
          if (cap === 0) {
            return new Uint8Array(0);
          }
          bufPtr = this.alloc(cap);
          status = callFn(bufPtr, cap, outLenPtr) >>> 0;
          needed = this.view().getUint32(outLenPtr, true);
        }
        checkStatus(status, context);
        if (needed === 0) {
          return new Uint8Array(0);
        }
        return new Uint8Array(this.memory.buffer, bufPtr, needed).slice();
      } finally {
        this.dealloc(bufPtr, cap);
      }
    });
  }

  readJson(callFn, context) {
    return JSON.parse(utf8Decoder.decode(this.readSizedBytes(callFn, context)));
  }

  readBorrowedBytes(callFn, context) {
    return this.withAlloc(8, (slotsPtr) => {
      const outPtrSlot = slotsPtr;
      const outLenSlot = slotsPtr + 4;
      const status = callFn(outPtrSlot, outLenSlot) >>> 0;
      checkStatus(status, context);
      const dv = this.view();
      const ptr = dv.getUint32(outPtrSlot, true);
      const len = dv.getUint32(outLenSlot, true);
      if (len === 0) {
        return new Uint8Array(0);
      }
      return new Uint8Array(this.memory.buffer, ptr, len).slice();
    });
  }

  /** Run a call that makes a handle in the slot it is given, and return the handle. */
  makeHandle(callFn, context) {
    return this.withAlloc(4, (slot) => {
      checkStatus(callFn(slot) >>> 0, context);
      const handle = this.view().getUint32(slot, true);
      if (handle === 0) {
        throw new TextPolicyError(STATUS_INTERNAL_ERROR, `${context} returned NULL`);
      }
      return handle;
    });
  }

  /**
   * Run `callFn(diagnostic)`, a call that takes a `tp_diagnostic_t *` last, and return its status
   * with the words the diagnostic got, "" for none. A failure whose words did not fit runs once
   * more with room for all of them; the calls that take a diagnostic are pure.
   */
  withDiagnostic(callFn) {
    let cap = DIAGNOSTIC_CAP;
    for (let attempt = 0; ; attempt += 1) {
      const result = this.withAlloc(DIAGNOSTIC_STRUCT_SIZE + cap, (diagnostic) => {
        const buf = diagnostic + DIAGNOSTIC_STRUCT_SIZE;
        const dv = this.view();
        dv.setUint32(diagnostic, DIAGNOSTIC_STRUCT_SIZE, true);
        dv.setUint32(diagnostic + 4, STATUS_OK, true);
        dv.setUint32(diagnostic + 8, buf, true);
        dv.setUint32(diagnostic + 12, cap, true);
        dv.setUint32(diagnostic + 16, 0, true);
        const status = callFn(diagnostic) >>> 0;
        const view = this.view();
        const wordsStatus = view.getUint32(diagnostic + 4, true);
        const len = view.getUint32(diagnostic + 16, true);
        if (wordsStatus === STATUS_OK) {
          return { status, words: lossyUtf8Decoder.decode(new Uint8Array(this.memory.buffer, buf, len)) };
        }
        if (wordsStatus === STATUS_BUFFER_TOO_SMALL && status !== STATUS_OK && attempt === 0) {
          return { needed: len };
        }
        return { status, words: "" };
      });
      if (result.needed === undefined) {
        return result;
      }
      cap = result.needed;
    }
  }

  editions() {
    return this.readJson(
      (bufPtr, cap, outLenPtr) => this.exports.tp_editions_json(bufPtr, cap, outLenPtr),
      "tp_editions_json",
    );
  }

  /** The error for an edition this module does not install, with the editions it does. */
  editionError(status, edition) {
    const installed = this.editions().map((entry) => entry.id);
    return new TextPolicyError(
      status,
      `this library does not install edition ${JSON.stringify(edition)}; it installs ${installed.join(", ") || "no edition"}`,
      null,
      null,
      { requestedEdition: edition, installedEditions: installed },
    );
  }

  /**
   * Throw for a builder setter that refused `what`: an ID the module does not know, or a setting
   * that makes no policy even alone, with the module's reason.
   */
  checkSetter(builder, status, context, what) {
    if (status === STATUS_UNSUPPORTED) {
      throw new TextPolicyError(status, `this library does not know ${what}`);
    }
    if (status === STATUS_POLICY_ERROR) {
      const message = this.readSizedBytes(
        (buf, cap, outLen) => this.exports.tp_policy_builder_message(builder, buf, cap, outLen),
        "tp_policy_builder_message",
      );
      throw new TextPolicyError(status, lossyUtf8Decoder.decode(message));
    }
    checkStatus(status, context, what);
  }

  optionsForMaxInput(maxInputBytes) {
    const uMax = toU64BigInt(maxInputBytes, "maxInputBytes");
    return this.readOptions((ptr) => this.exports.tp_options_for_max_input(uMax, ptr), "tp_options_for_max_input");
  }

  optionsForInput(policyPtr, maxInputBytes) {
    const uMax = toU64BigInt(maxInputBytes, "maxInputBytes");
    return this.readOptions(
      (ptr) => this.exports.tp_policy_options_for_input(policyPtr, uMax, ptr),
      "tp_policy_options_for_input",
    );
  }

  optionsForText(policyPtr, maxUnits) {
    const units = toU64BigInt(maxUnits, "maxUnits");
    // A UTF-16 code unit is two input bytes.
    const options = this.optionsForInput(policyPtr, units * 2n > MAX_U64 ? MAX_U64 : units * 2n);
    TEXT_LIMITS.set(options, u64ToSafeJsNumber(units));
    return options;
  }

  /** The `Options` a call writes into a `tp_options_t` the binding initializes. */
  readOptions(callFn, context) {
    return this.withAlloc(OPTIONS_STRUCT_SIZE, (ptr) => {
      const dv = this.view();
      dv.setUint32(ptr + 0, OPTIONS_STRUCT_SIZE, true);
      checkStatus(callFn(ptr) >>> 0, context);
      // Safe numbers when within Number.MAX_SAFE_INTEGER, for ergonomic inspection.
      const view = this.view();
      const options = new Options();
      options.inputBytes = u64ToSafeJsNumber(view.getBigUint64(ptr + 8, true));
      options.outputBytes = u64ToSafeJsNumber(view.getBigUint64(ptr + 16, true));
      options.storageBytes = u64ToSafeJsNumber(view.getBigUint64(ptr + 24, true));
      return options;
    });
  }

  catalogue() {
    this.checkCatalogue();
    return this.readJson((buf, cap, outLen) => this.exports.tp_catalogue_json(buf, cap, outLen), "tp_catalogue_json");
  }

  explain(id) {
    this.checkCatalogue();
    return this.withId(id, "the ID", (ptr, len) =>
      this.withAlloc(16, (slots) => {
        const status = this.exports.tp_explain(ptr, len, slots, slots + 4, slots + 8, slots + 12) >>> 0;
        if (status === STATUS_UNSUPPORTED) {
          return null;
        }
        checkStatus(status, "tp_explain");
        const dv = this.view();
        const text = (at) =>
          utf8Decoder.decode(new Uint8Array(this.memory.buffer, dv.getUint32(at, true), dv.getUint32(at + 4, true)));
        return { explanation: text(slots), nextStep: text(slots + 8) };
      }),
    );
  }

  /** Each code point of `text` as `U+XXXX NAME`, named under the installed `edition`. */
  scalarLabels(edition, text) {
    this.checkExperimental();
    if (typeof text !== "string") {
      throw new TypeError(`the text must be a string, got ${describe(text)}`);
    }
    return this.withId(edition, "edition", (edPtr, edLen) => {
      const labels = [];
      for (const ch of text) {
        const scalar = ch.codePointAt(0);
        const code = `U+${scalar.toString(16).toUpperCase().padStart(4, "0")}`;
        if (scalar >= 0xd800 && scalar <= 0xdfff) {
          labels.push(code);
          continue;
        }
        const name = utf8Decoder.decode(
          this.readSizedBytes(
            (buf, cap, outLen) => {
              const status = this.exports.tp_scalar_name(edPtr, edLen, scalar, buf, cap, outLen) >>> 0;
              if (status === STATUS_UNSUPPORTED) {
                throw this.editionError(status, edition);
              }
              return status;
            },
            "tp_scalar_name",
            NAME_CAP,
          ),
        );
        labels.push(name === code ? code : `${code} ${name}`);
      }
      return labels;
    });
  }

  /** Run `fn(ptr, len)` with the UTF-8 bytes of the ID `id` in WASM memory. */
  withId(id, kind, fn) {
    if (typeof id !== "string") {
      throw new TypeError(`${kind} must be a string, got ${describe(id)}`);
    }
    const { ptr, len } = this.copyBytesToWasm(utf8Encoder.encode(id));
    try {
      return fn(ptr, len);
    } finally {
      this.dealloc(ptr, len);
    }
  }

  /** Parse a pinned string, given as a string or as its bytes as stored, without a line ending. */
  parsePolicy(pinned) {
    const given = asInput(pinned, "the policy string");
    const bytes = typeof given === "string" ? utf8Encoder.encode(given) : given;
    return this.withAlloc(POLICY_ERROR_STRUCT_SIZE, (errorPtr) => {
      this.view().setUint32(errorPtr, POLICY_ERROR_STRUCT_SIZE, true);
      const { ptr, len } = this.copyBytesToWasm(bytes);
      try {
        return this.#makePolicy(
          (outPolicy, diagnostic) => this.exports.tp_policy_parse(ptr, len, outPolicy, errorPtr, diagnostic),
          "tp_policy_parse",
          errorPtr,
          bytes,
        );
      } finally {
        this.dealloc(ptr, len);
      }
    });
  }

  buildPolicy(options) {
    checkMembers(plainObject(options, "the Policy.build argument"), BUILD_MEMBERS, "the Policy.build argument");
    const { edition, preset, refuseHiddenDeletions = false, actions = {}, repertoire, limits = {}, bom } = options;
    if (typeof refuseHiddenDeletions !== "boolean") {
      throw new TypeError(`refuseHiddenDeletions must be a boolean, got ${describe(refuseHiddenDeletions)}`);
    }
    plainObject(actions, "actions");
    plainObject(limits, "limits");
    const builder = this.withAlloc(4, (slot) => {
      const status =
        this.withId(edition, "edition", (ptr, len) => this.exports.tp_policy_builder_new(ptr, len, slot)) >>> 0;
      if (status === STATUS_UNSUPPORTED) {
        throw this.editionError(status, edition);
      }
      checkStatus(status, "tp_policy_builder_new");
      return this.view().getUint32(slot, true);
    });
    const check = (status, context, what) => this.checkSetter(builder, status >>> 0, context, what);
    try {
      if (preset !== undefined) {
        const status = this.withId(preset, "preset", (ptr, len) =>
          this.exports.tp_policy_builder_preset(builder, ptr, len),
        );
        check(status, "tp_policy_builder_preset", `preset ${JSON.stringify(preset)}`);
      }
      if (refuseHiddenDeletions) {
        check(
          this.exports.tp_policy_builder_refuse_hidden_deletions(builder),
          "tp_policy_builder_refuse_hidden_deletions",
          "",
        );
      }
      for (const [rule, action] of Object.entries(actions)) {
        const code = choice(ACTIONS, action, "action");
        const status = this.withId(rule, "rule", (ptr, len) =>
          this.exports.tp_policy_builder_action(builder, ptr, len, code),
        );
        check(status, "tp_policy_builder_action", `rule ${JSON.stringify(rule)}`);
      }
      if (repertoire === "any") {
        check(this.exports.tp_policy_builder_repertoire_any(builder), "tp_policy_builder_repertoire_any", "");
      } else if (Array.isArray(repertoire)) {
        if (repertoire.length === 0) {
          throw new TextPolicyError(STATUS_POLICY_ERROR, "select at least one repertoire pack");
        }
        for (const pack of repertoire) {
          const span = parseScalarSpan(pack);
          if (span !== null) {
            check(
              this.exports.tp_policy_builder_repertoire_scalar_range(builder, span[0], span[1]),
              "tp_policy_builder_repertoire_scalar_range",
              `scalar span ${JSON.stringify(pack)}`,
            );
          } else {
            const status = this.withId(pack, "pack", (ptr, len) =>
              this.exports.tp_policy_builder_repertoire_pack(builder, ptr, len),
            );
            check(status, "tp_policy_builder_repertoire_pack", `pack ${JSON.stringify(pack)}`);
          }
        }
      } else if (typeof repertoire === "string") {
        throw new TextPolicyError(
          STATUS_INVALID_ARGUMENT,
          `repertoire must be "any" or an array of pack IDs, got ${JSON.stringify(repertoire)}`,
        );
      } else if (repertoire !== undefined) {
        throw new TypeError(`repertoire must be "any" or an array of pack IDs, got ${describe(repertoire)}`);
      }
      for (const [unit, bounds] of Object.entries(limits)) {
        const code = choice(UNITS, unit, "unit");
        checkMembers(plainObject(bounds, `the ${unit} bounds object`), BOUND_MEMBERS, `the ${unit} bounds object`, true);
        const min = bounds.min ?? null;
        const max = bounds.max ?? null;
        const status = this.exports.tp_policy_builder_limit(
          builder,
          code,
          min === null ? 0 : 1,
          min === null ? 0n : toU64BigInt(min, `${unit} min`),
          max === null ? 0 : 1,
          max === null ? 0n : toU64BigInt(max, `${unit} max`),
        );
        check(status, "tp_policy_builder_limit", `${unit} bounds`);
      }
      if (bom !== undefined) {
        check(this.exports.tp_policy_builder_bom(builder, choice(BOMS, bom, "bom")), "tp_policy_builder_bom", "");
      }
      return new WasmPolicy(
        this,
        this.makeHandle((slot) => this.exports.tp_policy_builder_build(builder, slot), "tp_policy_builder_build"),
      );
    } finally {
      this.exports.tp_policy_builder_free(builder);
    }
  }

  /**
   * Run `callFn(outPolicy, diagnostic)`, a call that makes a policy, throwing its diagnostic on a
   * policy error. For the refused pin `pinned`, the error has the kind, the span and the edition
   * the call wrote at `errorPtr`.
   */
  #makePolicy(callFn, context, errorPtr = 0, pinned = null) {
    return this.withAlloc(4, (outPolicyPtr) => {
      const { status, words } = this.withDiagnostic((diagnostic) => callFn(outPolicyPtr, diagnostic));
      const dv = this.view();
      if ((status === STATUS_POLICY_ERROR || status === STATUS_UNSUPPORTED) && words !== "") {
        if (errorPtr === 0 || status !== STATUS_POLICY_ERROR) {
          throw new TextPolicyError(status, words);
        }
        const at = (offset) => Number(dv.getBigUint64(errorPtr + offset, true));
        const kind = dv.getUint32(errorPtr + 4, true);
        const named = lossyUtf8Decoder.decode(pinned.subarray(at(24), at(32)));
        throw new TextPolicyError(STATUS_POLICY_ERROR, words, kind, [at(8), at(16)], {
          unavailable: this.exports.tp_policy_error_is_unavailable(kind) === 1,
          requestedEdition: named === "" ? null : named,
          installedEditions: named === "" ? null : this.editions().map((entry) => entry.id),
        });
      }
      checkStatus(status, context);
      const policyHandle = dv.getUint32(outPolicyPtr, true);
      if (policyHandle === 0) {
        throw new TextPolicyError(STATUS_INTERNAL_ERROR, `${context} returned NULL`);
      }
      return new WasmPolicy(this, policyHandle);
    });
  }

  withEdition(policyPtr, edition) {
    try {
      return this.withId(edition, "edition", (ptr, len) =>
        this.#makePolicy(
          (outPolicy, diagnostic) => this.exports.tp_policy_with_edition(policyPtr, ptr, len, outPolicy, diagnostic),
          "tp_policy_with_edition",
        ),
      );
    } catch (error) {
      if (error instanceof TextPolicyError && error.status === STATUS_UNSUPPORTED) {
        throw this.editionError(STATUS_UNSUPPORTED, edition);
      }
      throw error;
    }
  }

  check(policyPtr, input, options, args) {
    this.checkExperimental();
    requireOptions(options, "check");
    checkMembers(plainObject(args, "check's third argument"), CLEAN_MEMBERS, "check's third argument");
    const { encoding } = args;
    input = asInput(input, "the input");
    const { units, enc } = inputForm(input, encoding, options);
    const record = this.withInput(input, units, (inPtr, len) =>
      this.withOptions(options, (optionsPtr) =>
        this.readJson((buf, cap, outLen) => {
          const status = units
            ? this.exports.tp_check_utf16(policyPtr, inPtr, len, optionsPtr, buf, cap, outLen)
            : this.exports.tp_check_bytes(policyPtr, enc, inPtr, len, optionsPtr, buf, cap, outLen);
          checkCapacity(status >>> 0, options);
          return status;
        }, "tp_check"),
      ),
    );
    if (record.changes.length > 0) {
      inUtf16Units(
        record.changes.map((change) => change.output),
        utf8Encoder.encode(record.text),
      );
    }
    return record;
  }

  admit(policyPtr, input, options, args) {
    requireOptions(options, "admit");
    checkMembers(plainObject(args, "admit's third argument"), ADMIT_MEMBERS, "admit's third argument");
    const { encoding, diagnostic = false } = args;
    input = asInput(input, "the input");
    const { units, enc } = inputForm(input, encoding, options);
    const keep = diagnostic ? 1 : 0;
    const handle = this.withInput(input, units, (inPtr, len) =>
      this.withOptions(options, (optionsPtr) =>
        this.makeHandle((slot) => {
          const status = units
            ? this.exports.tp_admit_utf16(policyPtr, inPtr, len, optionsPtr, keep, slot)
            : this.exports.tp_admit_bytes(policyPtr, enc, inPtr, len, optionsPtr, keep, slot);
          checkCapacity(status >>> 0, options);
          return status;
        }, "tp_admit"),
      ),
    );
    try {
      return this.readAdmission(handle, null);
    } finally {
      this.exports.tp_admission_free(handle);
    }
  }

  /**
   * Admit each of `values` as `admit` admits it alone, in one call to the module: each item is
   * the result, or the TextPolicyError `admit` throws for that value. What the call itself gets
   * wrong throws before any value is admitted.
   */
  admitMany(policyPtr, values, options, args) {
    this.checkExperimental();
    requireOptions(options, "admitMany");
    checkMembers(plainObject(args, "admitMany's third argument"), ADMIT_MEMBERS, "admitMany's third argument");
    const { encoding, diagnostic = false } = args;
    if (!Array.isArray(values)) {
      throw new TypeError(`admitMany takes an array of values, got ${describe(values)}`);
    }
    if (encoding !== undefined) {
      normalizeEncoding(encoding);
    }
    const inputs = values.map((value, index) => asInput(value, `value ${index}`));
    const results = new Array(inputs.length);
    // The values the module admits, each at an even offset of one block for UTF-16 code units.
    const admitted = [];
    let size = 0;
    inputs.forEach((input, index) => {
      let form;
      try {
        form = inputForm(input, encoding, options);
      } catch (error) {
        if (!(error instanceof TextPolicyError)) throw error;
        results[index] = error;
        return;
      }
      const bytes = typeof input === "string" ? input.length * 2 : input.byteLength;
      admitted.push({ index, input, ...form, offset: size, bytes });
      size += bytes + (bytes % 2);
    });
    if (admitted.length === 0) {
      return results;
    }
    const count = admitted.length;
    const blocks = [
      [this.alloc(size), size],
      [this.alloc(count * INPUT_STRUCT_SIZE), count * INPUT_STRUCT_SIZE],
      [this.alloc(count * 4), count * 4],
      [this.alloc(count * 4), count * 4],
    ];
    const [[data], [entries], [handles], [statuses]] = blocks;
    try {
      const dv = this.view();
      const memory = new Uint8Array(this.memory.buffer);
      admitted.forEach(({ input, units, enc, offset, bytes: length }, slot) => {
        const at = data + offset;
        if (typeof input === "string") {
          for (let i = 0; i < input.length; i += 1) {
            dv.setUint16(at + i * 2, input.charCodeAt(i), true);
          }
        } else {
          memory.set(input, at);
        }
        const entry = entries + slot * INPUT_STRUCT_SIZE;
        dv.setUint32(entry, enc, true);
        dv.setUint32(entry + 4, length === 0 ? 0 : at, true);
        dv.setUint32(entry + 8, units ? length / 2 : length, true);
        dv.setUint32(handles + slot * 4, 0, true);
      });
      const keep = diagnostic ? 1 : 0;
      const status = this.withOptions(options, (optionsPtr) =>
        this.exports.tp_admit_many(policyPtr, entries, count, optionsPtr, keep, handles, statuses),
      );
      checkStatus(status >>> 0, "tp_admit_many");
      admitted.forEach(({ index }, slot) => {
        const view = this.view();
        const failed = view.getUint32(statuses + slot * 4, true);
        const handle = view.getUint32(handles + slot * 4, true);
        if (failed !== STATUS_OK) {
          results[index] = capacityError(failed, options) ?? statusError(failed, "tp_admit");
          return;
        }
        try {
          results[index] = this.readAdmission(handle, null);
        } catch (error) {
          if (!(error instanceof TextPolicyError)) throw error;
          results[index] = error;
        }
      });
    } finally {
      for (let slot = 0; slot < count; slot += 1) {
        const handle = this.view().getUint32(handles + slot * 4, true);
        if (handle !== 0) {
          this.exports.tp_admission_free(handle);
        }
      }
      for (const [ptr, length] of blocks) {
        this.dealloc(ptr, length);
      }
    }
    return results;
  }

  /**
   * The result the admission `handle` holds. With `admitted`, the UTF-8 bytes of the text it
   * admitted, its ranges into that text, which the module counts in those bytes, become UTF-16
   * code units of the string they decode to, and its `ingress` says so.
   */
  readAdmission(handle, admitted) {
    const record = this.readJson(
      (buf, cap, outLen) => this.exports.tp_admission_json(handle, buf, cap, outLen),
      "tp_admission_json",
    );
    if (admitted !== null) {
      inUtf16Units(admittedSpans(record), admitted);
      record.ingress.offset_unit = "utf16_units";
    }
    const code = this.exports.tp_admission_outcome(handle) >>> 0;
    const outcome = ADMISSION_OUTCOMES[code];
    if (outcome === OUTCOME_PASS) {
      const accepted = this.readBorrowedBytes(
        (outPtr, outLen) => this.exports.tp_admission_accepted_utf8(handle, outPtr, outLen),
        "tp_admission_accepted_utf8",
      );
      survivingInUtf16Units(record.repairs, accepted);
      return { outcome, text: utf8Decoder.decode(accepted), ...record };
    }
    if (outcome === OUTCOME_REFUSE) {
      const findings = this.experimental
        ? this.readJson(
            (buf, cap, outLen) => this.exports.tp_admission_findings_json(handle, buf, cap, outLen),
            "tp_admission_findings_json",
          )
        : null;
      const descriptions = findings === null ? null : this.describeFindings(handle);
      if (findings !== null && admitted !== null) {
        inUtf16Units(findingSpans(findings), admitted);
        findings.ingress.offset_unit = "utf16_units";
      }
      return {
        outcome,
        diagnostic: null,
        ...record,
        violations: keptList(record.violations),
        findings,
        descriptions,
      };
    }
    throw new TextPolicyError(STATUS_INTERNAL_ERROR, `tp_admission_outcome returned ${code}`);
  }

  /** Each finding of the refusal `handle` in the words its admission alone gives, in order. */
  describeFindings(handle) {
    const count = this.withAlloc(4, (outCount) => {
      checkStatus(this.exports.tp_admission_finding_count(handle, outCount) >>> 0, "tp_admission_finding_count");
      return this.view().getUint32(outCount, true);
    });
    return Array.from({ length: count }, (_, index) =>
      utf8Decoder.decode(
        this.readSizedBytes(
          (buf, cap, outLen) => this.exports.tp_admission_finding_describe(handle, index, buf, cap, outLen),
          "tp_admission_finding_describe",
          256,
        ),
      ),
    );
  }

  /**
   * Run `recipe` over `input` and, with `policyPtr` nonzero, admit the proposed text under that
   * policy: `{ outcome: "complete", proposed, changes, history, ingress }`, with `admission` for a
   * cleaning, or `{ outcome: "invalid_encoding", error, ingress, location }`.
   */
  runRecipe(policyPtr, recipe, input, options, args, context) {
    this.checkExperimental();
    requireOptions(options, context);
    checkMembers(plainObject(args, `${context}'s fourth argument`), CLEAN_MEMBERS, `${context}'s fourth argument`);
    const { encoding } = args;
    input = asInput(input, "the input");
    const { units, enc } = inputForm(input, encoding, options);
    const handle = this.withOptions(options, (optionsPtr) =>
      this.withId(recipe, "the recipe", (recipePtr, recipeLen) =>
        this.withInput(input, units, (inPtr, len) =>
          this.makeHandle((slot) => {
            const { status, words } = this.withDiagnostic((diagnostic) => {
              const tail = [optionsPtr, slot, diagnostic];
              if (policyPtr === 0) {
                return units
                  ? this.exports.tp_transform_utf16(recipePtr, recipeLen, inPtr, len, ...tail)
                  : this.exports.tp_transform_bytes(recipePtr, recipeLen, enc, inPtr, len, ...tail);
              }
              return units
                ? this.exports.tp_clean_utf16(policyPtr, recipePtr, recipeLen, inPtr, len, ...tail)
                : this.exports.tp_clean_bytes(policyPtr, recipePtr, recipeLen, enc, inPtr, len, ...tail);
            });
            const named = recipe.split(":", 3);
            if (
              status === STATUS_UNSUPPORTED &&
              named.length === 3 &&
              !this.editions().some((entry) => entry.id === named[1])
            ) {
              throw this.editionError(status, named[1]);
            }
            if (status !== STATUS_OK && words !== "") {
              throw new TextPolicyError(status, words);
            }
            checkCapacity(status, options);
            return status;
          }, policyPtr === 0 ? "tp_transform" : "tp_clean"),
        ),
      ),
    );
    try {
      const record = this.readJson(
        (buf, cap, outLen) => this.exports.tp_cleaning_json(handle, buf, cap, outLen),
        "tp_cleaning_json",
      );
      const code = this.exports.tp_cleaning_outcome(handle) >>> 0;
      const outcome = CLEANING_OUTCOMES[code];
      if (outcome === CLEANING_INVALID_ENCODING) {
        return { outcome, ...record };
      }
      if (outcome !== CLEANING_COMPLETE) {
        throw new TextPolicyError(STATUS_INTERNAL_ERROR, `tp_cleaning_outcome returned ${code}`);
      }
      const proposed = this.readBorrowedBytes(
        (outPtr, outLen) => this.exports.tp_cleaning_proposed_utf8(handle, outPtr, outLen),
        "tp_cleaning_proposed_utf8",
      );
      const { changes, history, ingress } = record;
      if (policyPtr === 0) {
        inUtf16Units(
          changes.map((change) => change.output),
          proposed,
        );
        return { outcome, proposed: utf8Decoder.decode(proposed), changes, history, ingress };
      }
      const admission = this.readAdmission(this.exports.tp_cleaning_admission(handle) >>> 0, proposed);
      if (changes !== null) {
        inUtf16Units(
          changes.map((change) => change.output),
          utf8Encoder.encode(admission.text),
        );
      }
      return { outcome, proposed: utf8Decoder.decode(proposed), admission, changes, history, ingress };
    } finally {
      this.exports.tp_cleaning_free(handle);
    }
  }

  inspect(edition, input, options, request) {
    this.checkInspection();
    requireOptions(options, "inspect");
    checkMembers(plainObject(request, "inspect's fourth argument"), INSPECT_MEMBERS, "inspect's fourth argument");
    const {
      encoding,
      rules = null,
      packs = true,
      occurrences = 0,
      occurrencesPerFeature = 0,
      characters = 0,
      skipPlainWhitespace = false,
      scalars = 0,
    } = request;
    const counts = {
      occurrences: toU32(occurrences, "occurrences"),
      occurrences_per_feature: toU32(occurrencesPerFeature, "occurrencesPerFeature"),
      characters: toU32(characters, "characters"),
      scalars: toU32(scalars, "scalars"),
    };
    if (rules !== null && !(Array.isArray(rules) && rules.every((rule) => typeof rule === "string"))) {
      throw new TypeError("rules must be an array of rule ID strings or null");
    }
    input = asInput(input, "the input");
    const { units, enc } = inputForm(input, encoding, options);
    const { offsets, size } = INSPECTION_REQUEST;
    const handle = this.withAlloc(size, (requestPtr) =>
      this.withId((rules ?? []).join(","), "rules", (rulesPtr, rulesLen) => {
        new Uint8Array(this.memory.buffer, requestPtr, size).fill(0);
        const dv = this.view();
        for (const [name, count] of Object.entries(counts)) {
          dv.setUint32(requestPtr + offsets[name], count, true);
        }
        dv.setUint8(requestPtr + offsets.every_rule, rules === null ? 1 : 0);
        dv.setUint8(requestPtr + offsets.packs, packs ? 1 : 0);
        dv.setUint8(requestPtr + offsets.skip_plain_whitespace, skipPlainWhitespace ? 1 : 0);
        dv.setUint32(requestPtr + offsets.rules, rulesPtr, true);
        dv.setUint32(requestPtr + offsets.rules_len, rulesLen, true);
        return this.withOptions(options, (optionsPtr) =>
          this.withId(edition, "edition", (edPtr, edLen) =>
            this.withInput(input, units, (inPtr, len) =>
              this.makeHandle((slot) => {
                const status = units
                  ? this.exports.tp_inspect_utf16(edPtr, edLen, inPtr, len, requestPtr, optionsPtr, slot)
                  : this.exports.tp_inspect_bytes(edPtr, edLen, enc, inPtr, len, requestPtr, optionsPtr, slot);
                checkCapacity(status >>> 0, options);
                if (status >>> 0 === STATUS_UNSUPPORTED) {
                  if (!this.editions().some((entry) => entry.id === edition)) {
                    throw this.editionError(STATUS_UNSUPPORTED, edition);
                  }
                  throw new TextPolicyError(
                    STATUS_UNSUPPORTED,
                    `this library does not know a rule in ${JSON.stringify(rules ?? [])}`,
                  );
                }
                return status;
              }, "tp_inspect"),
            ),
          ),
        );
      }),
    );
    try {
      const record = this.readJson(
        (buf, cap, outLen) => this.exports.tp_inspection_json(handle, buf, cap, outLen),
        "tp_inspection_json",
      );
      const code = this.exports.tp_inspection_outcome(handle) >>> 0;
      const outcome = INSPECTION_OUTCOMES[code];
      if (outcome === undefined) {
        throw new TextPolicyError(STATUS_INTERNAL_ERROR, `tp_inspection_outcome returned ${code}`);
      }
      return { outcome, ...record };
    } finally {
      this.exports.tp_inspection_free(handle);
    }
  }

  review(edition, input, options, request) {
    this.checkInspection();
    requireOptions(options, "review");
    checkMembers(plainObject(request, "review's fourth argument"), REVIEW_MEMBERS, "review's fourth argument");
    const { encoding, medium = "string", shown = 64 } = request;
    if (typeof medium !== "string") {
      throw new TypeError(`medium must be "file" or "string", got ${describe(medium)}`);
    }
    if (!Object.hasOwn(MEDIUMS, medium)) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, `medium must be "file" or "string", got ${describe(medium)}`);
    }
    const shownCount = toU32(shown, "shown");
    input = asInput(input, "the input");
    const { units, enc } = inputForm(input, encoding, options);
    const handle = this.withOptions(options, (optionsPtr) =>
      this.withId(edition, "edition", (edPtr, edLen) =>
        this.withInput(input, units, (inPtr, len) =>
          this.makeHandle((slot) => {
            const status = units
              ? this.exports.tp_review_utf16(edPtr, edLen, inPtr, len, MEDIUMS[medium], shownCount, optionsPtr, slot)
              : this.exports.tp_review_bytes(edPtr, edLen, enc, inPtr, len, MEDIUMS[medium], shownCount, optionsPtr, slot);
            checkCapacity(status >>> 0, options);
            if (status >>> 0 === STATUS_UNSUPPORTED && !this.editions().some((entry) => entry.id === edition)) {
              throw this.editionError(STATUS_UNSUPPORTED, edition);
            }
            return status;
          }, "tp_review"),
        ),
      ),
    );
    try {
      const document = this.readJson(
        (buf, cap, outLen) => this.exports.tp_review_json(handle, buf, cap, outLen),
        "tp_review_json",
      );
      const code = this.exports.tp_review_outcome(handle) >>> 0;
      if (REVIEW_OUTCOMES[code] !== document.outcome || document.format !== INSPECTION_FORMAT) {
        throw new TextPolicyError(
          STATUS_INTERNAL_ERROR,
          `tp_review_outcome returned ${code} for a ${JSON.stringify(document.outcome)} review in ${JSON.stringify(document.format)}`,
        );
      }
      return document;
    } finally {
      this.exports.tp_review_free(handle);
    }
  }
}

class WasmPolicy {
  #rt;
  #ptr;

  constructor(rt, ptr) {
    this.#rt = rt;
    this.#ptr = ptr;
  }

  #requirePtr() {
    if (this.#ptr === 0) {
      throw new TextPolicyError(STATUS_INVALID_ARGUMENT, "Policy handle is disposed");
    }
    return this.#ptr;
  }

  dispose() {
    if (this.#ptr !== 0) {
      const ptr = this.#ptr;
      this.#ptr = 0;
      this.#rt.exports.tp_policy_free(ptr);
    }
  }

  /** The pinned `tp1:` string, with edition and checksum. Equal strings mean equal policies. */
  policyString() {
    const ptr = this.#requirePtr();
    const bytes = this.#rt.readBorrowedBytes(
      (outPtr, outLen) => this.#rt.exports.tp_policy_string(ptr, outPtr, outLen),
      "tp_policy_string",
    );
    return utf8Decoder.decode(bytes);
  }

  /** Whether `other` is a policy with the same pinned string: the same policy. */
  equals(other) {
    return other instanceof WasmPolicy && other.policyString() === this.policyString();
  }

  /**
   * What the policy is made of, as the object `Policy.build` takes: `{ edition, repertoire,
   * actions, limits, bom }`, with the rules that reject or repair and the units with a bound.
   * `Policy.build(policy.settings())` makes the same policy again.
   */
  settings() {
    const ptr = this.#requirePtr();
    return this.#rt.readJson(
      (buf, cap, outLen) => this.#rt.exports.tp_policy_settings_json(ptr, buf, cap, outLen),
      "tp_policy_settings_json",
    );
  }

  /**
   * A new policy with these settings under the installed `edition`, with its own pin. Another
   * edition's Unicode data can change decisions, so admit your stored values under the new policy
   * before storing its pin. Nothing chooses an edition for you: an edition the module does not
   * install throws STATUS_UNSUPPORTED with `requestedEdition` and `installedEditions`.
   */
  withEdition(edition) {
    return this.#rt.withEdition(this.#requirePtr(), edition);
  }

  /**
   * Admit `input` within the caps in `options`: `admit(input, options, { encoding, diagnostic })`.
   * A JS string passes as its UTF-16 code units, so a lone surrogate is refused at ingress, and
   * its ranges into it (violation locations, repair `source`) count them; bytes, a Uint8Array or
   * an ArrayBuffer, are UTF-8 unless `encoding` says otherwise, located in bytes, or in code
   * units for "utf-16".
   * Repair `surviving` is a range of UTF-16 code units of the accepted `text` whatever the
   * input; `before` counts UTF-8 bytes of the repair pass's input. Returns a pass, `{ outcome: "pass", text, counts, ingress,
   * repairs }`, or a refusal, `{ outcome: "refuse", at, counts, ingress, violations, diagnostic,
   * findings, descriptions }`, with `violations` an array that has `total` and `truncated`, where
   * `diagnostic` is the refused text at the failing stage when `diagnostic: true` asked for it,
   * else null; it is never accepted text. `ingress` names the input's form and the unit its
   * ranges count. Experimental, null without the tier: `findings` groups the violations by
   * location, and `descriptions` puts each in words from the refusal alone, such as "contains an
   * invisible character (U+200B ZERO WIDTH SPACE)"; `check` adds the text before each. Only these
   * two carry a decision: on any thrown error, withhold the text. An input longer than its cap
   * throws STATUS_INPUT_TOO_LARGE before it is copied; a call that needs more output or storage
   * than its cap throws STATUS_OUTPUT_CAPACITY or STATUS_STORAGE_CAPACITY.
   */
  admit(input, options, args = {}) {
    return this.#rt.admit(this.#requirePtr(), input, options, args);
  }

  /**
   * Experimental: admit every value of `values`, an array of strings and bytes, in one call to the
   * module, with one `options`, `encoding` and `diagnostic` for all: `admitMany(values, options,
   * { encoding, diagnostic })`. Returns an array with one item per value, in order: what `admit`
   * returns for it, or the TextPolicyError `admit` would throw for it, unthrown, so a value over a
   * cap or refused changes no other value's result. Only an item whose `outcome` is "pass"
   * carries accepted text; an error has no `outcome`. The caps apply to each value, not to their
   * total. Throws before admitting anything when the call itself is wrong: TypeError for `values`
   * that are not an array, a value that is neither a string nor bytes, `options` that are not
   * `Options` or another member; STATUS_INVALID_ARGUMENT for an unknown encoding or a disposed
   * policy; STATUS_UNSUPPORTED for a module without the experimental tier this binding uses.
   */
  admitMany(values, options, args = {}) {
    return this.#rt.admitMany(this.#requirePtr(), values, options, args);
  }

  /**
   * Experimental: admit `input` and give what a form shows, in one call:
   * `check(input, options, { encoding })` returns `{ accepted, text, messages, checks_not_run,
   * changes, ingress }`. `accepted` is true for a pass, and `text` is then the accepted text, the
   * only text to store, else null. `messages` gives each finding of a refusal as `{ id, next_step,
   * span, text }`: the reason's catalogue ID, its next step, its range in the input's units (null
   * for the whole field) and the words a refusal's `descriptions` gives followed by the text before
   * the finding on its line, as in "contains an invisible character (U+200B ZERO WIDTH SPACE)
   * after 'Jo'"; it is empty for a pass. `checks_not_run` lists the checks a refusal never
   * reached. `changes` lists what a pass changed, as `clean` with an empty recipe gives it, and is
   * empty for a refusal. `ingress` names the input's form and units as `admit`'s does. The input,
   * the encoding and the caps throw as in `admit`; a module without the experimental tier this
   * binding uses throws STATUS_UNSUPPORTED.
   */
  check(input, options, args = {}) {
    return this.#rt.check(this.#requirePtr(), input, options, args);
  }

  /**
   * Experimental: run `recipe`, a recipe's text form such as
   * "tx-experimental-1:u18.0r1:remove=U+0003", over `input`, then admit the
   * whole proposed text under this policy: `clean(recipe, input, options, { encoding })`.
   * Returns `{ outcome: "complete", proposed, admission, changes, history, ingress }`, where
   * `admission` is a pass or refusal as `admit` gives them, with ranges in UTF-16 code units of
   * `proposed`. Only a pass's `text` is accepted text; show `proposed` only labelled as proposed.
   * `changes` lists what changed from the input to the accepted text, null when the policy refused
   * the proposed text: each `original` range counts the input as `admit` does, as `ingress` names
   * it, each `output` code units of the accepted text. `history` gives each operation's edits in UTF-8 bytes. A
   * malformed input gives `{ outcome: "invalid_encoding", error, ingress, location }`: no recipe
   * ran. Throws STATUS_POLICY_ERROR for a recipe that does not parse, STATUS_UNSUPPORTED for a
   * recipe edition the module does not install (with `requestedEdition` and `installedEditions`)
   * or an operation it cannot run, and STATUS_INVALID_ARGUMENT for a recipe under another edition
   * than the policy's; the input and the caps throw as in `admit`.
   */
  clean(recipe, input, options, args = {}) {
    return this.#rt.runRecipe(this.#requirePtr(), recipe, input, options, args, "clean");
  }

  /**
   * The caps for admitting inputs of up to `maxInputBytes` bytes under this policy, two per
   * UTF-16 code unit: `Options.forMaxInput`'s, with an output cap of one and a half times the input, rounded
   * down, for a policy that repairs nothing. Size it from what the field takes, never from the input at hand.
   */
  optionsForInput(maxInputBytes) {
    return this.#rt.optionsForInput(this.#requirePtr(), maxInputBytes);
  }

  /**
   * The caps for admitting a string of up to `maxUnits` UTF-16 code units, `value.length`, the
   * length `maxlength` counts. A longer string throws STATUS_INPUT_TOO_LARGE with `unit`
   * "utf16_units", `limit` `maxUnits` and `actual` `value.length`, before it is copied.
   */
  optionsForText(maxUnits) {
    return this.#rt.optionsForText(this.#requirePtr(), maxUnits);
  }
}

if (typeof Symbol !== "undefined" && Symbol.dispose) {
  WasmPolicy.prototype[Symbol.dispose] = WasmPolicy.prototype.dispose;
}

/**
 * Experimental: `LINE:COLUMN (bytes START-END): MESSAGE [ID]`, or `MESSAGE [ID]` for the whole
 * field: the form every binding's adapter writes a field violation in.
 */
export function formatViolation(violation) {
  const where = violation.line === null ? "" : `${violation.line}:${violation.column} (bytes ${violation.bytes[0]}-${violation.bytes[1]}): `;
  return `${where}${violation.message} [${violation.id}]`;
}

/** A check message as a field violation, located in UTF-8 bytes and by line and column too. */
function fieldViolation(value, message) {
  const violation = {
    id: message.id, message: message.text, next_step: message.next_step,
    line: null, column: null, bytes: null, span: message.span,
  };
  if (message.span === null) return violation;
  const [start, end] = message.span;
  const before = value.slice(0, start);
  const lineStart = before.lastIndexOf("\n") + 1;
  violation.line = before.split("\n").length;
  // A column counts code points, as the other bindings' columns do.
  violation.column = [...before.slice(lineStart)].length + 1;
  const byteStart = utf8Encoder.encode(before).length;
  violation.bytes = [byteStart, byteStart + utf8Encoder.encode(value.slice(start, end)).length];
  return violation;
}

/** The Standard Schema v1 object of one field; see `standardSchema` on the loaded module. */
function fieldSchema(policy, maxInput) {
  const options = policy.optionsForText(maxInput);
  const validate = (value) => {
    if (typeof value !== "string") {
      return { issues: [{ message: `is ${describe(value)}, not a string [type]` }] };
    }
    let result;
    try {
      result = policy.admit(value, options);
    } catch (error) {
      if (!(error instanceof TextPolicyError) || error.status !== STATUS_INPUT_TOO_LARGE) throw error;
      const message = `is too long to check (more than ${error.limit} UTF-16 units)`;
      return issuesResult([{
        id: "input-too-large", message, next_step: "", line: null, column: null, bytes: null, span: null,
      }]);
    }
    if (result.outcome === OUTCOME_PASS) return { value: result.text };
    return issuesResult(policy.check(value, options).messages.map((message) => fieldViolation(value, message)));
  };
  return {
    "~standard": { version: 1, vendor: "text-policy", validate },
    policy,
    dispose() {
      policy.dispose();
    },
  };
}

function issuesResult(violations) {
  return { issues: violations.map((violation) => ({ message: formatViolation(violation), violation })) };
}

/**
 * Experimental: a Zod 4 transform for a field schema from `standardSchema`:
 * `z.string().transform(zodTransform(schema))` gives the accepted text, or adds each violation as
 * a custom issue whose `params.violation` is the violation.
 */
export function zodTransform(schema) {
  return (value, ctx) => {
    const result = schema["~standard"].validate(value);
    if (!result.issues) return result.value;
    for (const issue of result.issues) {
      ctx.addIssue({ code: "custom", message: issue.message, params: { violation: issue.violation }, input: value });
    }
    return value;
  };
}

/**
 * Experimental: a Valibot action for a field schema from `standardSchema`:
 * `v.pipe(v.string(), v.rawTransform(valibotTransform(schema)))` gives the accepted text, or adds
 * each violation as an issue.
 */
export function valibotTransform(schema) {
  return ({ dataset, addIssue, NEVER }) => {
    const result = schema["~standard"].validate(dataset.value);
    if (!result.issues) return result.value;
    for (const issue of result.issues) addIssue({ message: issue.message });
    return NEVER;
  };
}

/**
 * Experimental: check an `<input>` or `<textarea>` with a field schema from `standardSchema` on
 * every edit, and give it the first violation's words with `setCustomValidity`, or clear it, so
 * the browser blocks submission and shows why. Returns a function that stops checking. Store the
 * accepted text the schema gives on submission, not the element's value.
 */
export function bindInputValidity(element, schema) {
  const update = () => {
    const result = schema["~standard"].validate(element.value);
    const first = result.issues?.[0];
    element.setCustomValidity(first === undefined ? "" : `The text ${first.violation?.message ?? first.message}.`);
  };
  element.addEventListener("input", update);
  update();
  return () => element.removeEventListener("input", update);
}

async function instantiateWasm(wasmSource) {
  if (wasmSource instanceof WebAssembly.Module) {
    return WebAssembly.instantiate(wasmSource, {});
  }
  if (wasmSource instanceof ArrayBuffer || ArrayBuffer.isView(wasmSource)) {
    const result = await WebAssembly.instantiate(wasmSource, {});
    return result.instance;
  }
  if (typeof Response !== "undefined" && wasmSource instanceof Response) {
    if (typeof WebAssembly.instantiateStreaming === "function") {
      try {
        const result = await WebAssembly.instantiateStreaming(wasmSource, {});
        return result.instance;
      } catch {
        const buf = await wasmSource.arrayBuffer();
        const result = await WebAssembly.instantiate(buf, {});
        return result.instance;
      }
    }
    const buf = await wasmSource.arrayBuffer();
    const result = await WebAssembly.instantiate(buf, {});
    return result.instance;
  }

  const source = wasmSource;

  if (typeof process !== "undefined" && process.versions?.node) {
    const { readFile } = await import("node:fs/promises");
    const bytes = await readFile(source);
    const result = await WebAssembly.instantiate(bytes, {});
    return result.instance;
  }

  if (typeof fetch === "function") {
    const response = await fetch(source);
    if (!response.ok) {
      throw new TextPolicyError(
        STATUS_INVALID_ARGUMENT,
        `failed to fetch WASM module: ${response.status} ${response.statusText}`,
      );
    }
    return instantiateWasm(response);
  }

  throw new TypeError(
    "unsupported wasmSource; pass Uint8Array, ArrayBuffer, WebAssembly.Module, Response, or path/URL",
  );
}

/**
 * Instantiate the text-policy WebAssembly module and return the bound API surface. With no
 * argument, load beside this module `text_policy_ffi_simd.wasm`, the build that uses WebAssembly
 * SIMD, if the engine supports SIMD, and `text_policy_ffi.wasm` otherwise; `options.simd` set to
 * false loads the baseline build whatever the engine supports (the two give identical results).
 * Otherwise pass the module's bytes (a Uint8Array or ArrayBuffer), a WebAssembly.Module, a fetch
 * Response, or a path or URL, which loads as given. A module of another ABI version is refused
 * with STATUS_UNSUPPORTED.
 */
export async function loadTextPolicy(wasmSource, options = {}) {
  checkMembers(plainObject(options, "the loadTextPolicy argument"), LOAD_MEMBERS, "the loadTextPolicy argument");
  if (options.simd !== undefined && typeof options.simd !== "boolean") {
    throw new TypeError(`simd must be true, false or omitted, got ${describe(options.simd)}`);
  }
  let simd = null;
  if (wasmSource === undefined || wasmSource === null) {
    ({ source: wasmSource, simd } = chooseWasmModule(
      new URL("./text_policy_ffi.wasm", import.meta.url),
      new URL("./text_policy_ffi_simd.wasm", import.meta.url),
      options.simd,
    ));
  }
  const instance = await instantiateWasm(wasmSource);
  const rt = new WasmRuntime(instance);

  class BoundOptions extends Options {
    /** The default caps for inputs up to `maxInputBytes`; size them from what you accept. */
    static forMaxInput(maxInputBytes) {
      return rt.optionsForMaxInput(maxInputBytes);
    }
  }

  return {
    ABI_VERSION_MAJOR,
    ABI_VERSION_MINOR,
    EXPERIMENTAL_ABI_VERSION,
    INSPECTION_FORMAT,
    STATUS_OK,
    STATUS_INVALID_ARGUMENT,
    STATUS_POLICY_ERROR,
    STATUS_ALLOCATION_FAILED,
    STATUS_BUFFER_TOO_SMALL,
    STATUS_UNSUPPORTED,
    STATUS_INTERNAL_ERROR,
    STATUS_INPUT_TOO_LARGE,
    STATUS_OUTPUT_CAPACITY,
    STATUS_STORAGE_CAPACITY,
    OUTCOME_PASS,
    OUTCOME_REFUSE,
    INSPECTION_COMPLETE,
    INSPECTION_INVALID_ENCODING,
    CLEANING_COMPLETE,
    CLEANING_INVALID_ENCODING,
    REVIEW_CLEAR,
    REVIEW_ATTENTION,
    REVIEW_INVALID_ENCODING,
    ENCODING_UTF8,
    ENCODING_UTF16_NATIVE,
    ENCODING_UTF16_LE,
    ENCODING_UTF16_BE,
    POLICY_ERROR_INVALID_SYNTAX,
    POLICY_ERROR_UNSUPPORTED_VERSION,
    POLICY_ERROR_UNSUPPORTED_EDITION,
    POLICY_ERROR_UNKNOWN_ID,
    POLICY_ERROR_DUPLICATE,
    POLICY_ERROR_REDUNDANT_SETTING,
    POLICY_ERROR_NONCANONICAL,
    POLICY_ERROR_CHECKSUM_MISMATCH,
    POLICY_ERROR_UNEXPECTED_CHECKSUM,
    POLICY_ERROR_NO_REPAIR,
    POLICY_ERROR_CONFLICTING_LIMITS,
    POLICY_ERROR_INTEGER_OUT_OF_RANGE,
    POLICY_ERROR_FEATURE_DISABLED,
    POLICY_ERROR_INVALID_REPERTOIRE_SCALAR,
    TextPolicyError,
    Options: BoundOptions,
    Policy: {
      /**
       * Parse a pinned `tp1:` string, as `policyString()` gives it, from a string or from its
       * bytes as stored, as a Uint8Array. The string has no line ending: a file that
       * `text-inspect --print-policy-string` writes ends in one LF, so remove it first. Every
       * other spelling is refused, including a short form such as `prose:any`, with a
       * TextPolicyError whose `kind` says what is wrong and `span` which bytes show it; make a
       * new policy with `build`.
       */
      parse(pinned) {
        return rt.parsePolicy(pinned);
      },
      /**
       * Build a policy: `{ edition, repertoire, preset, actions, limits, bom }`.
       * `repertoire` is "any" or pack IDs such as ["latin-text"]. `preset`, such as "prose",
       * gives the starting rules; `actions` then sets each named rule to "reject", "repair" or
       * "permit", which removes it. `limits` maps a unit ("bytes", "scalars", "utf16" or
       * "graphemes") to inclusive bounds such as `{ max: 80 }`. `bom` is "text" or "strip",
       * which removes an exact initial signature of the declared encoding; left out, it is the
       * preset's, "strip" for source and "text" otherwise. Any other
       * member throws a TypeError, and in a bounds object STATUS_INVALID_ARGUMENT.
       */
      build(options) {
        return rt.buildPolicy(options);
      },
    },
    /**
     * Experimental: a field's pinned policy as a Standard Schema v1 validator, for validation
     * libraries: `standardSchema(pinned, { maxInput })` reads the pinned `tp1:` string once (a
     * short form is refused) and caps values at `maxInput` UTF-16 units. Its
     * `["~standard"].validate(value)` gives `{ value }`, the accepted text with repairs applied,
     * the only text to store, or `{ issues }`, one per finding, each `{ message, violation }`:
     * the message as `formatViolation` writes it, and the violation located by line and column
     * and in UTF-8 bytes and UTF-16 units. A pass costs one admission; only a refusal runs
     * `check` for the words, so a module without the experimental tier, such as `text-policy/admit`,
     * throws STATUS_UNSUPPORTED here. `dispose()` frees its policy.
     */
    standardSchema(pinned, options) {
      checkMembers(plainObject(options, "the standardSchema options"), ["maxInput"], "the standardSchema options");
      // A refusal's words come from `check`: fail here, at startup, not on the first refusal.
      rt.checkExperimental();
      return fieldSchema(rt.parsePolicy(pinned), options.maxInput);
    },
    editions() {
      return rt.editions();
    },
    /**
     * The shared catalogue: installed editions, presets, packs, rules with whether each can
     * repair, units, the checks a refusal can leave unrun, and for each rule and reason a
     * one-line English explanation and a suggested next step. The words can change in any
     * release; key your own translations by the IDs.
     */
    catalogue() {
      return rt.catalogue();
    },
    /**
     * `{ explanation, nextStep }` for a rule ID, a reason ID such as a finding reason's `id`, or a
     * `review` reason; null for an ID this module does not know, such as one from a later
     * release: show the ID as it is.
     */
    explain(id) {
      return rt.explain(id);
    },
    /**
     * Each code point of `text` as `U+XXXX NAME`, with its name under the installed `edition`,
     * such as `["U+0065 LATIN SMALL LETTER E", "U+0301 COMBINING ACUTE ACCENT"]` for "e\u0301": a
     * way to show a change whose removed and replacement texts look alike. A scalar without a
     * name gets a label such as `PRIVATE USE`, and a lone surrogate, or any scalar in a module
     * without names, only its `U+XXXX`. Experimental. Throws STATUS_UNSUPPORTED for an edition the
     * module does not install, or a module without the experimental tier this binding uses.
     */
    scalarLabels(edition, text) {
      return rt.scalarLabels(edition, text);
    },
    /**
     * Count what `input` contains under the installed `edition`, with no policy:
     * `inspect(edition, input, options, { encoding, rules, packs, occurrences,
     * occurrencesPerFeature, characters, skipPlainWhitespace, scalars })`. Experimental: the
     * result has the format `INSPECTION_FORMAT`. Scalar properties and scripts are always
     * counted. `rules` names the rules whose matches are counted, such as `["controls"]`; null
     * (the default) counts every rule and `[]` none. `packs` (true unless false) also counts each
     * pack's repertoire matches. Each rule and pack counted runs a matcher over the text. The
     * detail counts keep that many occurrences in all and of each feature, that many characters
     * with an inspection class, and the facts of the lowest `scalars` distinct scalars. Returns
     * `{ outcome: "complete", characters, counts, features, format, ingress,
     * occurrences, scalars, scripts }`, with `scalars` null unless asked for, or `{ outcome:
     * "invalid_encoding", error, format, ingress, location }` for a malformed input. Locations
     * count as in `admit`. Throws STATUS_UNSUPPORTED when the module lacks the experimental tier or its inspection format
     * is not the one this binding reads (before calling its inspection), for an edition it does
     * not install or a rule ID it does not know; the caps throw as in `admit`.
     */
    inspect(edition, input, options, request = {}) {
      return rt.inspect(edition, input, options, request);
    },
    /**
     * Classify what in `input` deserves a reader's attention with `review`, under the installed
     * `edition`, with no policy: `review(edition, input, options, { encoding, medium, shown })`.
     * Experimental: the result has the format `INSPECTION_FORMAT`. `medium` is "string" (the
     * default), where a leading U+FEFF is hidden spacing, or "file", where it is the file's
     * signature. `shown` (64 unless given) bounds the locations kept; every count stays exact.
     * Returns the review document the command and the debugger read: `{ classification, edition,
     * format, medium, outcome, classes, counts, ingress, locations: { items, total, truncated },
     * reasons, rules, warnings }`, with `outcome` "clear" or "attention", or `{ classification,
     * edition, error, format, limit, location, medium, outcome: "invalid" }` for a malformed
     * input. Locations count as in `admit`: UTF-16 code units for a string. A review that cannot
     * finish throws as `admit` does (STATUS_INPUT_TOO_LARGE, STATUS_OUTPUT_CAPACITY,
     * STATUS_STORAGE_CAPACITY), so it never reads as clear; STATUS_UNSUPPORTED as `inspect`.
     */
    review(edition, input, options, request = {}) {
      return rt.review(edition, input, options, request);
    },
    /**
     * Experimental: run `recipe`, a recipe's text form, over `input` with no policy:
     * `transform(recipe, input, options, { encoding })`. Returns `{ outcome: "complete",
     * proposed, changes, history, ingress }`, as `policy.clean` without `admission`; `proposed` is no
     * accepted text, so admit it, or use `policy.clean`, before storing it. Each change's
     * `output` counts code units of `proposed`. A malformed input gives `{ outcome:
     * "invalid_encoding", error, ingress, location }`. Throws as `policy.clean` does.
     */
    transform(recipe, input, options, args = {}) {
      return rt.runRecipe(0, recipe, input, options, args, "transform");
    },
    wasm: {
      simd,
      memory: rt.memory,
      exports: rt.exports,
      alloc(size) {
        return rt.alloc(size);
      },
      dealloc(ptr, size) {
        rt.dealloc(ptr, size);
      },
    },
  };
}
