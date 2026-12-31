import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFile, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import test from "node:test";
import * as binding from "./text-policy.mjs";
import {
  ABI_VERSION_MAJOR,
  ABI_VERSION_MINOR,
  CLEANING_COMPLETE,
  CLEANING_INVALID_ENCODING,
  EXPERIMENTAL_ABI_VERSION,
  INSPECTION_COMPLETE,
  INSPECTION_FORMAT,
  INSPECTION_INVALID_ENCODING,
  OUTCOME_PASS,
  OUTCOME_REFUSE,
  Options,
  POLICY_ERROR_CHECKSUM_MISMATCH,
  STATUS_INPUT_TOO_LARGE,
  STATUS_INVALID_ARGUMENT,
  STATUS_OUTPUT_CAPACITY,
  STATUS_POLICY_ERROR,
  STATUS_STORAGE_CAPACITY,
  STATUS_UNSUPPORTED,
  TextPolicyError,
  bindInputValidity,
  formatViolation,
  loadTextPolicy,
  valibotTransform,
  zodTransform,
} from "./text-policy.mjs";

const REPO_ROOT = new URL("../../../", import.meta.url);
// The suite runs on the baseline modules, and again with TEXT_POLICY_TEST_WASM=simd on the modules
// built with WebAssembly SIMD (the gate does both); the module paths below are the ones it uses.
const BASELINE_WASM_URL = new URL("target/wasm32-unknown-unknown/release/text_policy_ffi.wasm", REPO_ROOT);
const SIMD_WASM_URL = new URL("target/wasm-simd/wasm32-unknown-unknown/release/text_policy_ffi.wasm", REPO_ROOT);
const BASELINE_ADMIT_WASM_URL = new URL("target/wasm32-unknown-unknown/wasm-size/text_policy_ffi.wasm", REPO_ROOT);
const SIMD_ADMIT_WASM_URL = new URL("target/wasm-simd/wasm32-unknown-unknown/wasm-size/text_policy_ffi.wasm", REPO_ROOT);
const SIMD_RUN = process.env.TEXT_POLICY_TEST_WASM === "simd";
const WASM_URL = SIMD_RUN ? SIMD_WASM_URL : BASELINE_WASM_URL;
const SIMD_PROBE_URL = new URL("web/shared/wasm-simd.mjs", REPO_ROOT);
const VECTORS_URL = new URL("text-policy/spec/vectors/semantic-core-1.json", REPO_ROOT);
const README_URL = new URL("text-policy-ffi/README.md", REPO_ROOT);
const POLICY_STRING_VECTORS_URL = new URL("text-policy/spec/vectors/vectors.json", REPO_ROOT);

const EDITION_ID = "u18.0r1";
const EDITION_DIGEST = "89a772f732d54cee75484d0534adf822bf7bac1f7a8fbeddde61163a6c9f86de";

const PROSE_STRIP = { edition: EDITION_ID, preset: "prose@1", repertoire: "any", bom: "strip" };
const LABEL_ANY = { edition: EDITION_ID, preset: "label@1", repertoire: "any" };
const NO_RULES = { edition: EDITION_ID, repertoire: "any" };
/** Working storage the default options allow per input byte, above a fixed 64 KiB. */
const STORAGE_PER_INPUT_BYTE = 72;

const tp = await loadTextPolicy(await readFile(WASM_URL));
const REMOVE_ETX = `tx-experimental-1:${EDITION_ID}:remove=U+0003`;

/** Run `fn` with a policy built from `options`, disposing it afterwards. */
function withPolicy(options, fn) {
  const policy = tp.Policy.build(options);
  try {
    return fn(policy);
  } finally {
    policy.dispose();
  }
}

function u16ArrayToNativeBytes(units) {
  return new Uint8Array(new Uint16Array(units).buffer);
}

function ruleViolation(rule, span, scalar, name, classes) {
  return {
    at: { stage: "candidate" },
    location: { kind: "exact", span },
    reason: { kind: "rule", match: { classes, kind: "scalar", name, scalar }, rule },
  };
}

/** A result's value as JSON gives it back: a kept list in its record form, `{ items, total, truncated }`. */
const asRecord = (value) => JSON.parse(JSON.stringify(value));

function acceptedRecord({ counts, ingress, repairs }) {
  return { counts, ingress, repairs };
}

function refusalRecord({ at, counts, diagnostic, ingress, violations }) {
  const record = asRecord({ at, counts, ingress, violations });
  return diagnostic === null ? record : { ...record, diagnostic };
}

const tooLarge = (err) => err instanceof TextPolicyError && err.status === STATUS_INPUT_TOO_LARGE;

const GUARANTEES_URL = new URL("text-policy/docs/guarantees.md", REPO_ROOT);

/**
 * The identifiers in the code spans of the stability inventory's bullets that start with
 * `surface`, such as "JavaScript". A span such as `STATUS_` names every identifier with that
 * prefix; a span naming a file or package, such as `text-policy.d.ts`, names none.
 */
async function inventoryNames(surface) {
  const text = await readFile(GUARANTEES_URL, "utf8");
  const section = text.split("\n## Stability tiers\n")[1].split("\n## ")[0];
  const names = new Set();
  for (const [, bullet] of section.matchAll(/^- (.*)\n {2}- \*\*Tier\.\*\* .*$/gm)) {
    if (!bullet.startsWith(surface)) continue;
    for (const [, span] of bullet.matchAll(/`([^`]+)`/g)) {
      if (span.includes("-")) continue;
      for (const [name] of span.matchAll(/[A-Za-z_][A-Za-z0-9_]*/g)) names.add(name);
    }
  }
  return names;
}

test("the stability inventory lists every JavaScript export", async () => {
  const listed = await inventoryNames("JavaScript");
  const prefixes = [...listed].filter((name) => name.endsWith("_"));
  const covered = (name) => listed.has(name) || prefixes.some((prefix) => name.startsWith(prefix));
  const methods = (object) => Object.getOwnPropertyNames(object).filter((name) => name !== "constructor");
  const exported = withPolicy(LABEL_ANY, (policy) => [
    ...Object.keys(binding),
    ...Object.keys(tp),
    ...Object.keys(tp.Policy),
    ...Object.keys(tp.wasm),
    ...methods(Object.getPrototypeOf(policy)),
    "forMaxInput",
  ]);
  assert.deepEqual(exported.filter((name) => !covered(name)), [], "exports guarantees.md does not list");
  // What a listed name can be: an export, a member of a refusal or an error, or a module name.
  const refused = withPolicy(LABEL_ANY, (policy) => policy.admit("a\u202Eb", tp.Options.forMaxInput(64)));
  const error = (() => {
    try {
      tp.Policy.parse("tp1:");
    } catch (err) {
      return err;
    }
    throw new Error("a bad pin parsed");
  })();
  const members = new Set([
    ...exported,
    ...Object.keys(refused),
    ...Object.keys(refused.violations),
    "total",
    "truncated",
    ...Object.keys(error),
    ...methods(TextPolicyError.prototype),
  ]);
  assert.deepEqual(
    [...listed].filter((name) => !members.has(name) && !name.endsWith("_")),
    [],
    "names guarantees.md lists that the binding lacks",
  );
  assert.deepEqual(prefixes.filter((prefix) => !exported.some((name) => name.startsWith(prefix))), []);
});

test("ABI metadata, editions, default options and wasm alloc(0)", async () => {
  assert.deepEqual(
    [ABI_VERSION_MAJOR, ABI_VERSION_MINOR, EXPERIMENTAL_ABI_VERSION, INSPECTION_FORMAT],
    [1, 0, 7, "inspection-experimental-3"],
  );
  assert.deepEqual(
    [tp.ABI_VERSION_MAJOR, tp.ABI_VERSION_MINOR, tp.EXPERIMENTAL_ABI_VERSION, tp.INSPECTION_FORMAT],
    [ABI_VERSION_MAJOR, ABI_VERSION_MINOR, EXPERIMENTAL_ABI_VERSION, INSPECTION_FORMAT],
  );
  assert.equal(tp.wasm.exports.tp_abi_version(), (ABI_VERSION_MAJOR << 16) | ABI_VERSION_MINOR);
  assert.notEqual(tp.wasm.exports.tp_experimental_api(EXPERIMENTAL_ABI_VERSION), 0);
  assert.equal(tp.wasm.exports.tp_experimental_api(EXPERIMENTAL_ABI_VERSION - 1), 0);

  // With no argument the binding loads a module beside itself, where a package puts it; this source
  // directory has none. It asks for the SIMD build where the engine validates SIMD, which Node does.
  await assert.rejects(loadTextPolicy(), (err) => err.code === "ENOENT" && err.path.endsWith("/js/text_policy_ffi_simd.wasm"));
  await assert.rejects(
    loadTextPolicy(undefined, { simd: false }),
    (err) => err.code === "ENOENT" && err.path.endsWith("/js/text_policy_ffi.wasm"),
  );
  assert.equal(tp.wasm.simd, null, "a module the caller supplied is not known to be either build");
  assert.equal((await loadTextPolicy(WASM_URL)).ABI_VERSION_MAJOR, 1);
  const compiled = new WebAssembly.Module(await readFile(WASM_URL));
  const tpFromModule = await loadTextPolicy(compiled);
  assert.equal(tpFromModule.EXPERIMENTAL_ABI_VERSION, 7);

  const eds = tp.editions();
  assert.ok(Array.isArray(eds) && eds.length >= 1);
  assert.ok(eds.some((e) => e.id === EDITION_ID && e.digest === EDITION_DIGEST));

  const options = tp.Options.forMaxInput(1024);
  assert.equal(options.inputBytes, 1024);
  assert.equal(options.outputBytes, 4096);
  assert.equal(options.storageBytes, STORAGE_PER_INPUT_BYTE * 1024 + 65_536);

  const zeroPtr = tp.wasm.alloc(0);
  assert.notEqual(zeroPtr, 0);
  assert.equal(zeroPtr % 8, 0);
  tp.wasm.dealloc(zeroPtr, 0);
});

test("a refusal lists its violations in order and names their characters", () => {
  const actions = { "direction-overrides@1": "reject", "space-variants@1": "reject" };
  const options = tp.Options.forMaxInput(1024);
  const text = "a\u{A0}b\u{A0}c\u{202E}d";
  const [refused, plain] = withPolicy({ ...NO_RULES, actions }, (policy) => [
    policy.admit(text, options, { diagnostic: true }),
    policy.admit(text, options),
  ]);
  assert.equal(refused.outcome, OUTCOME_REFUSE);
  assert.deepEqual(refused.at, { stage: "candidate" });
  const nbsp = ["space-variants@1", 0xa0, "NO-BREAK SPACE", ["White_Space"]];
  const rlo = ["direction-overrides@1", 0x202e, "RIGHT-TO-LEFT OVERRIDE", ["Cf", "Bidi_Control", "Default_Ignorable_Code_Point"]];
  // A JS string passes as UTF-16: each of these characters takes one code unit.
  assert.deepEqual(asRecord(refused.violations), {
    items: [
      ruleViolation(nbsp[0], [1, 2], ...nbsp.slice(1)),
      ruleViolation(nbsp[0], [3, 4], ...nbsp.slice(1)),
      ruleViolation(rlo[0], [5, 6], ...rlo.slice(1)),
    ],
    total: 3,
    truncated: false,
  });
  // A kept list is an array of the violations, with `total` and `truncated`.
  assert.ok(Array.isArray(refused.violations));
  assert.deepEqual(
    refused.violations.map((violation) => violation.reason.rule),
    [nbsp[0], nbsp[0], rlo[0]],
  );
  assert.deepEqual([refused.violations.length, refused.violations.total, refused.violations.truncated], [3, 3, false]);
  assert.deepEqual(refused.counts, [
    { count: 1, subject: { kind: "rule", rule: "direction-overrides@1" } },
    { count: 2, subject: { kind: "rule", rule: "space-variants@1" } },
  ]);
  assert.deepEqual(refused.diagnostic, { at: { stage: "candidate" }, text });
  assert.equal(plain.diagnostic, null);
  assert.deepEqual(plain.violations, refused.violations);
});

test("inspect counts each Script_Extensions value once", () => {
  const options = tp.Options.forMaxInput(4096);
  // Seven Thai letters beside an Arabic word with a comma.
  const text = "\u{E20}\u{E32}\u{E29}\u{E32}\u{E44}\u{E17}\u{E22} \u{645}\u{631}\u{62D}\u{628}\u{627}\u{60C}";
  const result = tp.inspect(EDITION_ID, text, options, { rules: [], packs: false });
  assert.equal(result.outcome, INSPECTION_COMPLETE);
  const codes = result.scripts.map((entry) => [entry.scalars, entry.scripts.map((script) => script.code)]);
  assert.deepEqual(codes, [
    [7, ["Thai"]],
    [5, ["Arab"]],
    [1, ["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"]],
  ]);
  assert.deepEqual(result.scripts[0].scripts, [{ code: "Thai", name: "Thai" }]);
  assert.deepEqual(
    result.scripts[2].scripts.map((script) => script.name),
    ["Arabic", "Garay", "Nko", "Hanifi_Rohingya", "Syriac", "Thaana", "Yezidi"],
  );
  assert.deepEqual(result.ingress, { consumed_signature: null, encoding: "utf-16", offset_unit: "utf16_units" });
  assert.deepEqual([result.format, result.scalars], [INSPECTION_FORMAT, null]);
  assert.ok(!result.features.some((f) => f.feature.startsWith("rule/")));
  const fromBytes = tp.inspect(EDITION_ID, new TextEncoder().encode(text), options, { rules: [], packs: false });
  assert.deepEqual([fromBytes.scripts, fromBytes.counts], [result.scripts, result.counts]);

  assert.deepEqual(tp.inspect(EDITION_ID, "a\u{DC00}", options), {
    outcome: INSPECTION_INVALID_ENCODING,
    error: "unpaired_low_surrogate",
    format: INSPECTION_FORMAT,
    ingress: { consumed_signature: null, encoding: "utf-16", offset_unit: "utf16_units" },
    location: { kind: "exact", span: [1, 2] },
  });
  assert.throws(() => tp.inspect(EDITION_ID, text, {}), TypeError);
  assert.throws(
    () => tp.inspect("u99", text, options),
    (err) => err instanceof TextPolicyError && err.status === STATUS_UNSUPPORTED,
  );
  assert.throws(
    () => tp.inspect(EDITION_ID, text, options, { occurrences: -1 }),
    (err) => err instanceof TextPolicyError && err.status === STATUS_INVALID_ARGUMENT,
  );
  // Calls refused after their buffers are in WASM memory free them.
  const memBefore = tp.wasm.memory.buffer.byteLength;
  for (let i = 0; i < 10_000; i += 1) {
    assert.throws(() => tp.inspect("u99", text, options), TextPolicyError);
  }
  assert.equal(tp.wasm.memory.buffer.byteLength, memBefore);
});

test("inspect keeps the lowest distinct scalars with their facts", () => {
  const options = tp.Options.forMaxInput(4096);
  // Two Latin a's, a digit, a space, VARIATION SELECTOR-1 (Inherited and nothing else), ROMAN
  // NUMERAL EIGHT (Latin, Nl), SUPERSCRIPT TWO (Common, No), an unassigned scalar, the Arabic
  // comma (Common, with seven Script_Extensions), a Thai letter and the combining acute accent
  // (Inherited, with eight Script_Extensions).
  const text = "aa1 \u{FE00}\u{2167}\u{B2}\u{378}\u{60C}\u{E01}\u{301}";
  const request = { rules: [], packs: false, scalars: 64 };
  const full = tp.inspect(EDITION_ID, text, options, request);
  const arabicComma = ["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"];
  const acute = ["Cher", "Cyrl", "Grek", "Latn", "Osge", "Sunu", "Tale", "Todr"];
  const scriptsOf = (item) =>
    item.script_set === null ? null : full.scripts[item.script_set].scripts.map((script) => script.code);
  assert.deepEqual(
    full.scalars.items.map((item) => [item.scalar, item.category, item.white_space, scriptsOf(item)]),
    [
      [0x20, "Zs", true, null],
      [0x31, "Nd", false, null],
      [0x61, "Ll", false, ["Latn"]],
      [0xb2, "No", false, null],
      [0x301, "Mn", false, acute],
      [0x378, "Cn", false, null],
      [0x60c, "Po", false, arabicComma],
      [0xe01, "Lo", false, ["Thai"]],
      [0x2167, "Nl", false, ["Latn"]],
      [0xfe00, "Mn", false, null],
    ],
  );
  assert.deepEqual([full.scalars.total, full.scalars.truncated], [10, false]);
  assert.deepEqual(
    full.scripts.map((entry) => entry.scalars),
    [3, 1, 1, 1],
  );
  // Keeping fewer keeps the lowest, with the exact total, and changes no count.
  const four = tp.inspect(EDITION_ID, text, options, { ...request, scalars: 4 });
  assert.deepEqual(four.scalars, { items: full.scalars.items.slice(0, 4), total: 10, truncated: true });
  assert.deepEqual([four.counts, four.features, four.scripts], [full.counts, full.features, full.scripts]);
  assert.deepEqual(tp.inspect(EDITION_ID, text, options, { ...request, scalars: 10 }).scalars, full.scalars);
  assert.deepEqual(tp.inspect(EDITION_ID, new TextEncoder().encode(text), options, request).scalars, full.scalars);
  assert.deepEqual(asRecord(tp.inspect(EDITION_ID, "", options, { scalars: 4 }).scalars), {
    items: [],
    total: 0,
    truncated: false,
  });
  assert.throws(
    () => tp.inspect(EDITION_ID, text, options, { scalars: 2 ** 32 }),
    (err) => err instanceof TextPolicyError && err.status === STATUS_INVALID_ARGUMENT,
  );
});

test("inspect counts only the rules and packs it asks for", () => {
  const options = tp.Options.forMaxInput(4096);
  // A right-to-left override, a zero width space and a Cyrillic letter.
  const text = "a\u{202E}b\u{200B}c\u{430}";
  const matched = (result) =>
    result.features.map((f) => f.feature).filter((id) => id.startsWith("rule/") || id.startsWith("repertoire/"));
  const listed = tp.inspect(EDITION_ID, text, options, { rules: ["direction-overrides@1"], packs: false });
  assert.deepEqual(matched(listed), ["rule/direction-overrides@1"]);
  const withPacks = matched(tp.inspect(EDITION_ID, text, options, { rules: ["direction-overrides@1"] }));
  assert.ok(withPacks.includes("repertoire/latin-text@1") && !withPacks.includes("rule/invisibles@1"));
  assert.ok(matched(tp.inspect(EDITION_ID, text, options)).includes("rule/invisibles@1"));
  assert.throws(
    () => tp.inspect(EDITION_ID, text, options, { rules: ["no-such-rule"] }),
    (error) => error.status === STATUS_UNSUPPORTED,
  );
});

test("inspect locates occurrences and characters in the input's units", () => {
  const options = tp.Options.forMaxInput(4096);
  // U+1F600 takes two UTF-16 units and four UTF-8 bytes before the zero width space.
  const text = "\u{1F600}a\u{200B}b";
  const zwsp = { classes: ["Cf", "Default_Ignorable_Code_Point"], kind: "scalar", name: "ZERO WIDTH SPACE", scalar: 0x200b };
  const detail = { occurrences: 64, occurrencesPerFeature: 8, characters: 8 };
  for (const [input, span] of [
    [text, [3, 4]],
    [new TextEncoder().encode(text), [5, 8]],
  ]) {
    const result = tp.inspect(EDITION_ID, input, options, detail);
    const location = { kind: "exact", span };
    assert.ok(
      result.occurrences.items.some(
        (o) => JSON.stringify(o) === JSON.stringify({ feature: "rule/invisibles@1", location, match: zwsp }),
      ),
      JSON.stringify(result.occurrences),
    );
    assert.deepEqual(asRecord(result.characters), {
      items: [{ classes: zwsp.classes, location, name: "ZERO WIDTH SPACE", scalar: 0x200b }],
      total: 1,
      truncated: false,
    });
    assert.ok(result.features.some((f) => f.feature === "rule/emoji@1" && f.count === 1));
  }
  // Keeping less changes no count.
  const counted = tp.inspect(EDITION_ID, text, options);
  assert.deepEqual(counted.features, tp.inspect(EDITION_ID, text, options, detail).features);
  assert.deepEqual(asRecord(counted.characters), { items: [], total: 1, truncated: true });
  // A JS string is located in its own code units: the indices `slice` takes.
  assert.equal(text.slice(3, 4), "\u{200B}");
  // skipPlainWhitespace leaves U+0020 and U+000A out of the characters kept.
  const spaced = "a b\nc\u{A0}";
  const kept = (skipPlainWhitespace) =>
    tp.inspect(EDITION_ID, spaced, options, { characters: 8, skipPlainWhitespace }).characters.items.map((c) => c.scalar);
  assert.deepEqual([kept(false), kept(true)], [[0x20, 0x0a, 0xa0], [0xa0]]);
});

test("a JS string is located in the UTF-16 code units that slice it", () => {
  const options = tp.Options.forMaxInput(1024);
  // Two supplementary code points: four UTF-16 units.
  const astral = "\u{1D400}\u{1F600}";
  const actions = { "space-variants@1": "reject", "direction-overrides@1": "reject" };
  withPolicy({ ...NO_RULES, actions }, (policy) => {
    const text = `${astral}a\u{A0}b${astral}\u{202E}`;
    const spans = policy.admit(text, options).violations.map((item) => item.location.span);
    assert.deepEqual(spans, [[5, 6], [11, 12]]);
    assert.deepEqual(spans.map(([start, end]) => text.slice(start, end)), ["\u{A0}", "\u{202E}"]);
  });
  withPolicy({ ...NO_RULES, actions: { "space-variants@1": "repair" } }, (policy) => {
    const text = `${astral}a\u{A0}b`;
    const repaired = policy.admit(text, options);
    assert.deepEqual(repaired.repairs, [
      {
        before: [9, 11],
        replacement: " ",
        rule: "space-variants@1",
        source: { kind: "exact", span: [5, 6] },
        surviving: [5, 6],
      },
    ]);
    assert.deepEqual([text.slice(5, 6), repaired.text.slice(5, 6)], ["\u{A0}", " "]);
    // From bytes, the source counts bytes and `surviving` still the accepted string's units;
    // `before` counts UTF-8 bytes of the pass input either way.
    const [fromBytes] = policy.admit(new TextEncoder().encode(text), options).repairs;
    assert.deepEqual([fromBytes.before, fromBytes.source.span, fromBytes.surviving], [[9, 11], [9, 11], [5, 6]]);
  });
  // Several repairs, in pass order, each surviving where it says in the accepted text.
  withPolicy(LABEL_ANY, (policy) => {
    const accepted = policy.admit("  \u{20BB7}\u{20BB7}\u{E9}e\u{301} x  ", options);
    assert.equal(accepted.outcome, OUTCOME_PASS);
    for (const repair of accepted.repairs.filter((r) => r.surviving !== null)) {
      assert.equal(accepted.text.slice(...repair.surviving), repair.replacement, JSON.stringify(repair));
    }
    assert.ok(accepted.repairs.some((r) => JSON.stringify(r.surviving) === "[5,6]"));
  });
  withPolicy({ ...NO_RULES, actions: { "paste-debris@1": "repair" } }, (policy) => {
    const text = `${astral}e\u{200B}\u{301}`;
    const { location } = policy.admit(text, options).violations[0];
    assert.deepEqual(location, { kind: "disjoint", spans: [[4, 5], [6, 7]] });
    assert.deepEqual(location.spans.map(([start, end]) => text.slice(start, end)), ["e", "\u{301}"]);
  });
  const lone = `a${astral}\u{DC00}`;
  assert.deepEqual(tp.inspect(EDITION_ID, lone, options).location, { kind: "exact", span: [5, 6] });
  assert.equal(lone.slice(5, 6), "\u{DC00}");
});

test("Policy.build refuses what it cannot make", () => {
  const cases = [
    [{ preset: "prose@1", repertoire: [] }, STATUS_POLICY_ERROR, "select at least one repertoire pack"],
    [{ repertoire: "any", actions: { "emoji@1": "repair" } }, STATUS_POLICY_ERROR, "emoji@1 has no repair"],
    [
      { repertoire: "any", limits: { graphemes: { min: 3, max: 2 } } },
      STATUS_POLICY_ERROR,
      "graphemes minimum limit exceeds maximum",
    ],
    [
      { repertoire: "any", limits: { bytes: { max: 2n ** 53n } } },
      STATUS_POLICY_ERROR,
      "bytes limit exceeds the maximum 9007199254740991",
    ],
    [
      { repertoire: "any", actions: { "emoij": "reject" } },
      STATUS_UNSUPPORTED,
      'this library does not know rule "emoij"',
    ],
    [{ repertoire: ["klingon"] }, STATUS_UNSUPPORTED, 'this library does not know pack "klingon"'],
    [{ preset: "prose@9", repertoire: "any" }, STATUS_UNSUPPORTED, 'this library does not know preset "prose@9"'],
    [
      { repertoire: "any", actions: { "emoji@1": "off" } },
      STATUS_INVALID_ARGUMENT,
      'action must be one of "permit", "reject", "repair", got "off"',
    ],
    [
      { repertoire: "latin-text" },
      STATUS_INVALID_ARGUMENT,
      'repertoire must be "any" or an array of pack IDs, got "latin-text"',
    ],
    [
      { repertoire: "any", limits: { lines: { max: 1 } } },
      STATUS_INVALID_ARGUMENT,
      'unit must be one of "bytes", "scalars", "utf16", "graphemes", got "lines"',
    ],
    [
      { repertoire: "any", limits: { bytes: { maximum: 1 } } },
      STATUS_INVALID_ARGUMENT,
      'the bytes bounds object has no member "maximum"; its members are min, max',
    ],
    [
      { repertoire: "any", limits: { bytes: { max: -1 } } },
      STATUS_INVALID_ARGUMENT,
      "bytes max must be a non-negative safe integer or BigInt",
    ],
    [
      { repertoire: "any", bom: "signature" },
      STATUS_INVALID_ARGUMENT,
      'bom must be one of "text", "strip", got "signature"',
    ],
  ];
  for (const [options, status, message] of cases) {
    assert.throws(
      () => tp.Policy.build({ edition: EDITION_ID, ...options }),
      (err) => err instanceof TextPolicyError && err.status === status && err.message === message,
      message,
    );
  }
  const absent = "u99";
  assert.throws(
    () => tp.Policy.build({ edition: absent, repertoire: "any" }),
    (err) =>
      err instanceof TextPolicyError &&
      err.status === STATUS_UNSUPPORTED &&
      err.message === `this library does not install edition "${absent}"; it installs ${EDITION_ID}` &&
      err.requestedEdition === absent &&
      err.installedEditions.join() === EDITION_ID &&
      !err.isUnavailable(),
  );
});

test("a preset sets its byte-order-mark handling unless bom is given", () => {
  withPolicy({ edition: EDITION_ID, preset: "source@1" }, (source) => assert.equal(source.settings().bom, "strip"));
  withPolicy({ edition: EDITION_ID, preset: "source@1", bom: "text" }, (literal) =>
    assert.equal(literal.settings().bom, "text"),
  );
  withPolicy({ edition: EDITION_ID, preset: "prose@1" }, (prose) => assert.equal(prose.settings().bom, "text"));
});

test("a policy reads back its settings, compares by its pin and migrates only to a named edition", () => {
  const settings = {
    actions: { "cr@1": "repair", "emoji@1": "reject" },
    bom: "strip",
    edition: EDITION_ID,
    limits: { bytes: { max: 64 }, graphemes: { max: 20, min: 3 } },
    repertoire: ["greek-text@1", "latin-text@1"],
  };
  withPolicy(settings, (built) => {
    const parsed = tp.Policy.parse(built.policyString());
    try {
      assert.deepEqual(parsed.settings(), settings);
      assert.ok(parsed.equals(built) && built.equals(parsed));
      assert.ok(!parsed.equals(parsed.policyString()));
      withPolicy({ ...settings, bom: "text" }, (other) => assert.ok(!other.equals(built)));
      const same = parsed.withEdition(EDITION_ID);
      assert.ok(same.equals(parsed));
      same.dispose();
      const absent = "u99";
      assert.throws(
        () => parsed.withEdition(absent),
        (err) =>
          err.status === STATUS_UNSUPPORTED &&
          err.requestedEdition === absent &&
          err.installedEditions.join() === EDITION_ID,
      );
    } finally {
      parsed.dispose();
    }
    built.dispose();
    assert.throws(() => built.settings(), TextPolicyError);
  });
});

test("every options object refuses a member it does not take with a TypeError, as Python refuses a keyword", () => {
  const COMMONMARK = { edition: EDITION_ID, preset: "prose@1", repertoire: "any" };
  const invalid = (message) => (err) => err instanceof TypeError && err.message === message;
  const buildMembers = "its members are edition, repertoire, preset, refuseHiddenDeletions, actions, limits, bom";
  // `rules` for `actions` used to build the plain prose policy without a word.
  assert.throws(
    () => tp.Policy.build({ ...COMMONMARK, rules: { "line-end-whitespace@1": "permit" } }),
    invalid(`the Policy.build argument has no member "rules"; ${buildMembers}`),
  );
  withPolicy({ ...COMMONMARK, actions: { "line-end-whitespace@1": "permit" } }, (policy) => {
    assert.ok(policy.policyString().endsWith(":00b1b4ff875f315f"));
  });
  assert.throws(
    () => tp.Policy.build({ ...COMMONMARK, limts: { graphemes: { max: 80 } } }),
    invalid(`the Policy.build argument has no member "limts"; ${buildMembers}`),
  );
  const notObjects = [
    [null, "null"],
    [undefined, "undefined"],
    ["prose", '"prose"'],
    [[COMMONMARK], "an array"],
    [new Map(Object.entries(COMMONMARK)), "a Map"],
  ];
  for (const [notObject, shown] of notObjects) {
    assert.throws(
      () => tp.Policy.build(notObject),
      invalid(`the Policy.build argument must be a plain object, got ${shown}`),
    );
  }
  const actionMap = new Map([["line-end-whitespace", "permit"]]);
  assert.throws(
    () => tp.Policy.build({ ...COMMONMARK, actions: actionMap }),
    invalid("actions must be a plain object, got a Map"),
  );
  assert.throws(() => tp.Policy.build({ ...COMMONMARK, actions: null }), invalid("actions must be a plain object, got null"));
  assert.throws(() => tp.Policy.build({ ...COMMONMARK, limits: [80] }), invalid("limits must be a plain object, got an array"));
  assert.throws(
    () => tp.Policy.build({ ...COMMONMARK, limits: { graphemes: 80 } }),
    invalid("the graphemes bounds object must be a plain object, got 80"),
  );
  // A bounds object is data, as Python's dict is, so a member it does not have is a wrong value.
  assert.throws(
    () => tp.Policy.build({ ...COMMONMARK, limits: { graphemes: { maximum: 80 } } }),
    (err) =>
      err instanceof TextPolicyError &&
      err.status === STATUS_INVALID_ARGUMENT &&
      err.message === 'the graphemes bounds object has no member "maximum"; its members are min, max',
  );

  const optionMembers = "its members are inputBytes, outputBytes, storageBytes";
  assert.throws(
    () => new tp.Options({ input_bytes: 64 }),
    invalid(`the Options argument has no member "input_bytes"; ${optionMembers}`),
  );
  assert.throws(() => new tp.Options(4096), invalid("the Options argument must be a plain object, got 4096"));
  const options = tp.Options.forMaxInput(64);
  withPolicy(COMMONMARK, (policy) => {
    assert.equal(policy.admit("a", options, { encoding: "utf-16", diagnostic: true }).text, "a");
    assert.throws(
      () => policy.admit("a", options, { diagnostics: true }),
      invalid('admit\'s third argument has no member "diagnostics"; its members are encoding, diagnostic'),
    );
    assert.throws(
      () => policy.admit("a", options, "utf-8"),
      invalid('admit\'s third argument must be a plain object, got "utf-8"'),
    );
    const changed = tp.Options.forMaxInput(64);
    changed.output_bytes = 1;
    assert.throws(
      () => policy.admit("a", changed),
      invalid(`an Options object has no member "output_bytes"; ${optionMembers}`),
    );
  });
  assert.throws(
    () => tp.inspect(EDITION_ID, "a", options, { occurrences_per_feature: 1 }),
    invalid(
      'inspect\'s fourth argument has no member "occurrences_per_feature"; its members are encoding, rules, packs, ' +
        "occurrences, occurrencesPerFeature, characters, skipPlainWhitespace, scalars",
    ),
  );
});

/** The entry lists of the README section under `heading`, each as entries of one bold key; a
 * paragraph ends a list. */
async function referenceTables(heading) {
  const text = await readFile(README_URL, "utf8");
  const start = text.indexOf(`\n${heading}\n`);
  assert.ok(start >= 0, heading);
  const end = text.indexOf("\n## ", start + 1);
  const tables = [];
  let current = null;
  for (const line of text.slice(start, end).split("\n")) {
    if (line.startsWith("- **")) {
      if (current === null) {
        current = [];
        tables.push(current);
      }
      const key = /^- \*\*(.*?)\*\*(?: |$)/.exec(line);
      assert.ok(key, line);
      current.push([key[1]]);
    } else if (line !== "" && !line.startsWith("  ")) {
      current = null;
    }
  }
  return tables;
}

const codeSpans = (cell) => [...cell.matchAll(/`([^`]+)`/g)].map((match) => match[1]);

/** `policy.admit(input, options, { encoding, diagnostic })` as its path and parameters: names,
 * and member lists for an options object; no parameters for a property. */
function jsSignature(shown) {
  const match = /^((?:new )?[\w.]+)(?:\((.*)\))?$/.exec(shown);
  assert.ok(match, shown);
  const [, path, params] = match;
  if (params === undefined) return [path, null];
  const found = [...params.matchAll(/\{([^}]*)\}|(\w+)/g)].map(([, group, name]) =>
    group === undefined ? name : group.split(",").map((member) => member.trim()),
  );
  return [path, found];
}

test("the README's JavaScript reference names every call with its real parameters", async () => {
  const [calls, parameters] = await referenceTables("## JavaScript reference");
  const shown = calls.flatMap((row) => codeSpans(row[0]).map(jsSignature));
  const documented = new Map(shown);
  assert.equal(documented.size, shown.length, "a call is listed twice");

  const policy = tp.Policy.build(LABEL_ANY);
  const resolve = {
    loadTextPolicy: binding.loadTextPolicy,
    "tp.editions": tp.editions,
    "new tp.Options": tp.Options,
    "tp.Options.forMaxInput": tp.Options.forMaxInput,
    "tp.Policy.parse": tp.Policy.parse,
    "tp.Policy.build": tp.Policy.build,
    "policy.policyString": policy.policyString,
    "policy.admit": policy.admit,
    "policy.admitMany": policy.admitMany,
    "policy.dispose": policy.dispose,
    "tp.inspect": tp.inspect,
    "tp.review": tp.review,
    "tp.transform": tp.transform,
    "policy.clean": policy.clean,
    "tp.standardSchema": tp.standardSchema,
    formatViolation: binding.formatViolation,
    zodTransform: binding.zodTransform,
    valibotTransform: binding.valibotTransform,
    bindInputValidity: binding.bindInputValidity,
  };
  const publicCalls = new Set();
  for (const [name, value] of Object.entries(binding)) {
    if (typeof value === "function" && /^[a-z]/.test(name)) publicCalls.add(name);
  }
  for (const [name, value] of Object.entries(tp)) {
    if (typeof value === "function" && /^[a-z]/.test(name)) publicCalls.add(`tp.${name}`);
  }
  for (const [name, value] of Object.entries(tp.Policy)) {
    if (typeof value === "function") publicCalls.add(`tp.Policy.${name}`);
  }
  publicCalls.add("new tp.Options");
  for (const name of Object.getOwnPropertyNames(tp.Options)) {
    if (typeof tp.Options[name] === "function") publicCalls.add(`tp.Options.${name}`);
  }
  for (const name of Object.getOwnPropertyNames(Object.getPrototypeOf(policy))) {
    if (name !== "constructor") publicCalls.add(`policy.${name}`);
  }
  for (const name of Object.keys(tp.wasm)) publicCalls.add(`tp.wasm.${name}`);
  assert.deepEqual([...documented.keys()].sort(), [...publicCalls].sort());

  // An options object's members are the ones its call takes: a probe member is refused with the
  // list of the members, which must be the documented list.
  const probes = {
    "new tp.Options": (group) => new tp.Options(group),
    loadTextPolicy: (group) => binding.loadTextPolicy(undefined, group),
    "tp.Policy.build": (group) => tp.Policy.build(group),
    "policy.admit": (group) => policy.admit("a", tp.Options.forMaxInput(8), group),
    "policy.admitMany": (group) => policy.admitMany(["a"], tp.Options.forMaxInput(8), group),
    "tp.inspect": (group) => tp.inspect(EDITION_ID, "a", tp.Options.forMaxInput(8), group),
    "tp.review": (group) => tp.review(EDITION_ID, "a", tp.Options.forMaxInput(8), group),
    "tp.transform": (group) => tp.transform(REMOVE_ETX, "a", tp.Options.forMaxInput(8), group),
    "policy.clean": (group) => policy.clean(REMOVE_ETX, "a", tp.Options.forMaxInput(8), group),
    "policy.check": (group) => policy.check("a", tp.Options.forMaxInput(8), group),
    "tp.standardSchema": (group) => tp.standardSchema(policy.policyString(), group),
  };
  for (const [path, params] of documented) {
    if (params === null) continue;
    const fn = resolve[path];
    if (fn !== undefined) {
      const optionalGroup = Array.isArray(params.at(-1)) && fn.length === params.length - 1;
      assert.ok(fn.length === params.length || optionalGroup, `${path} takes ${fn.length} parameters`);
    }
    const groups = params.filter(Array.isArray);
    if (groups.length === 0) continue;
    assert.ok(probes[path] !== undefined, `no probe for the members of ${path}`);
    let message = "";
    try {
      await probes[path]({ probeMember: 1 });
    } catch (error) {
      message = error.message;
    }
    const taken = /its members are (.*)$/.exec(message);
    assert.ok(taken, `${path}: ${message}`);
    assert.deepEqual(groups[0], taken[1].split(", "), path);
  }
  policy.dispose();

  const named = new Set([...documented.values()].flatMap((params) => (params ?? []).flat()));
  const listedNames = parameters.flatMap((row) => codeSpans(row[0]));
  const listed = new Set(listedNames);
  assert.equal(listed.size, listedNames.length, "a parameter is listed twice");
  assert.deepEqual([...listed].sort(), [...named].sort());
});

test("Policy.parse reads a pinned string's bytes, UTF-8 or not", () => {
  const pinned = withPolicy(LABEL_ANY, (policy) => policy.policyString());
  const parsed = tp.Policy.parse(new TextEncoder().encode(pinned));
  try {
    assert.equal(parsed.policyString(), pinned);
  } finally {
    parsed.dispose();
  }
  // The grammar is bytes: a byte that is not UTF-8 is refused there, as the specification says.
  const file = new Uint8Array([...new TextEncoder().encode("tp1:"), 0xff, ...new TextEncoder().encode(pinned.slice(4))]);
  assert.throws(
    () => tp.Policy.parse(file),
    (err) =>
      err instanceof TextPolicyError &&
      err.status === STATUS_POLICY_ERROR &&
      err.kind === tp.POLICY_ERROR_INVALID_SYNTAX &&
      err.span[0] === 4 &&
      err.span[1] === 5,
  );
  assert.throws(() => tp.Policy.parse(new Uint16Array(4)), TypeError);
});

test("a built policy round-trips through its pinned string, and dispose is idempotent", () => {
  const policy = tp.Policy.build({
    edition: EDITION_ID,
    preset: "prose@1",
    actions: { "emoji@1": "reject", "line-end-whitespace@1": "permit" },
    repertoire: ["latin-text@1", "greek-text@1"],
    limits: { graphemes: { max: 80 }, bytes: { min: 0, max: null } },
    bom: "strip",
  });
  try {
    const pinned = policy.policyString();
    assert.equal(
      pinned.slice(0, pinned.lastIndexOf(":")),
      `tp1:${EDITION_ID}:greek-text@1+latin-text@1:bom=strip,bytes=0..,` +
        "controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject," +
        "direction-isolates@1=reject,direction-overrides@1=reject,emoji@1=reject," +
        "excessive-marks@1=reject,graphemes=..80,ideographic-space@1=reject,invisibles@1=reject," +
        "non-nfc@1=repair," +
        "nonstandard-separators@1=reject,object-replacements@1=reject,paste-debris@1=repair,private-use@1=reject," +
        "replacement-characters@1=reject,tag-payloads@1=reject,unassigned@1=reject",
    );
    const parsed = tp.Policy.parse(pinned);
    try {
      assert.equal(parsed.policyString(), pinned);
    } finally {
      parsed.dispose();
    }
  } finally {
    policy.dispose();
    policy.dispose();
  }
  assert.throws(() => policy.policyString(), TextPolicyError);
  assert.throws(() => policy.admit("a", tp.Options.forMaxInput(8)), TextPolicyError);
});

test("refuseHiddenDeletions keeps substitutions and refuses hidden-character deletions", () => {
  assert.throws(
    () => tp.Policy.build({ edition: EDITION_ID, preset: "prose@1", refuseHiddenDeletions: 1 }),
    TypeError,
  );
  for (const preset of ["prose@1", "label@1"]) {
    withPolicy({ edition: EDITION_ID, preset, refuseHiddenDeletions: true }, (policy) => {
      const pin = policy.policyString();
      assert.ok(pin.includes("paste-debris@1=reject"), `${preset}: ${pin}`);
      assert.ok(pin.includes("non-nfc@1=repair"), `${preset}: ${pin}`);
      const parsed = tp.Policy.parse(pin);
      try {
        assert.ok(parsed.equals(policy));
      } finally {
        parsed.dispose();
      }
      assert.equal(
        policy.admit("Jo\u200Bhn", policy.optionsForText(16)).outcome,
        "refuse",
      );
    });
  }
  withPolicy({ edition: EDITION_ID, preset: "label@1", refuseHiddenDeletions: true }, (policy) => {
    const accepted = policy.admit("12\u2009b\u00A7", policy.optionsForText(16));
    assert.equal(accepted.outcome, "pass");
    assert.equal(accepted.text, "12 b\u00A7");
    assert.equal(
      policy.admit("hand\u00ADbook", policy.optionsForText(16)).outcome,
      "refuse",
    );
    assert.equal(policy.settings().actions["soft-hyphens@1"], "reject");
    assert.equal(policy.settings().actions["space-variants@1"], "repair");
  });
  withPolicy(
    {
      edition: EDITION_ID,
      preset: "label@1",
      refuseHiddenDeletions: true,
      actions: { "soft-hyphens@1": "repair" },
    },
    (policy) => {
      assert.equal(policy.settings().actions["soft-hyphens@1"], "repair");
      assert.equal(policy.settings().actions["paste-debris@1"], "reject");
    },
  );
});

test("policy strings parse, build and refuse like the vectors", async () => {
  const vectors = JSON.parse(await readFile(POLICY_STRING_VECTORS_URL, "utf8")).policy_strings;
  for (const [name, entry] of Object.entries(vectors.valid)) {
    const parsed = tp.Policy.parse(entry.string);
    try {
      assert.equal(parsed.policyString(), entry.string, name);
      // A parsed policy reads back the settings it was built from, and they build it again.
      const limits = Object.fromEntries(
        Object.entries(entry.limits).map(([unit, bounds]) => [
          unit,
          Object.fromEntries(Object.entries(bounds).filter(([, bound]) => bound !== null)),
        ]),
      );
      const { edition, repertoire, bom, rules: actions } = entry;
      assert.deepEqual(parsed.settings(), { actions, bom, edition, limits, repertoire }, name);
      withPolicy(parsed.settings(), (again) => assert.ok(again.equals(parsed), name));
    } finally {
      parsed.dispose();
    }
    const built = tp.Policy.build({
      edition: entry.edition,
      repertoire: entry.repertoire,
      actions: entry.rules,
      limits: entry.limits,
      bom: entry.bom,
    });
    try {
      assert.equal(built.policyString(), entry.string, name);
    } finally {
      built.dispose();
    }
  }
  // Each refused string gives the kind the vector names and the bytes its message ends with.
  for (const [name, entry] of Object.entries(vectors.invalid)) {
    const kind = tp[`POLICY_ERROR_${entry.error.replace(/(?<!^)(?=[A-Z])/g, "_").toUpperCase()}`];
    assert.ok(kind !== undefined, entry.error);
    const unavailable = ["UnsupportedVersion", "UnsupportedEdition", "UnknownId", "FeatureDisabled"];
    // From the reader's edition step on, the error names the pin's edition.
    const named = ["InvalidSyntax", "UnsupportedVersion", "ChecksumMismatch"].includes(entry.error)
      ? null
      : entry.string.split(":")[1];
    assert.throws(
      () => tp.Policy.parse(entry.string),
      (error) =>
        error instanceof TextPolicyError &&
        error.status === STATUS_POLICY_ERROR &&
        error.kind === kind &&
        error.message.endsWith(`(bytes ${error.span[0]}..${error.span[1]})`) &&
        error.isUnavailable() === unavailable.includes(entry.error) &&
        error.requestedEdition === named &&
        JSON.stringify(error.installedEditions) === JSON.stringify(named === null ? null : [EDITION_ID]),
      name,
    );
  }
  // The strict reader refuses every short form, even one that expands to a valid policy.
  for (const [name, entry] of Object.entries(vectors.short)) {
    assert.throws(
      () => tp.Policy.parse(entry.short),
      (error) =>
        error instanceof TextPolicyError &&
        error.status === STATUS_POLICY_ERROR &&
        error.kind > 0 &&
        error.message.includes("(bytes ") &&
        !error.message.includes("parse_or_expand"),
      name,
    );
    const pinned = tp.Policy.parse(entry.pinned);
    try {
      assert.equal(pinned.policyString(), entry.pinned, name);
    } finally {
      pinned.dispose();
    }
  }
  assert.throws(
    () => tp.Policy.parse("prose:any"),
    (error) => error.message.includes("pin it with Policy.build"),
  );
  const prose = vectors.valid["prose-any"].string;
  const start = prose.length - 16;
  assert.throws(
    () => tp.Policy.parse(`${prose.slice(0, -1)}${prose.endsWith("0") ? "1" : "0"}`),
    (error) =>
      error.message === `checksum does not match the policy (bytes ${start}..${start + 16})` &&
      error.kind === POLICY_ERROR_CHECKSUM_MISMATCH &&
      error.kindName === "POLICY_ERROR_CHECKSUM_MISMATCH" &&
      tp[error.kindName] === error.kind &&
      error.span[0] === start &&
      error.span[1] === start + 16,
  );
  assert.throws(() => tp.Policy.parse(new Uint8Array(4)), TextPolicyError);
  // An error that is not about a policy string has no kind.
  assert.throws(
    () => tp.Options.forMaxInput(-1),
    (error) => error.kind === null && error.kindName === null,
  );
});

test("large input forcing WebAssembly.Memory growth avoids stale ArrayBuffer detachment", () => {
  withPolicy(PROSE_STRIP, (policy) => {
    const initialBytes = tp.wasm.memory.buffer.byteLength;
    // Exceed initial WASM memory (~1.8 MB) to force WebAssembly.Memory.grow during admission.
    const size = 2_500_000;
    const result = policy.admit("a".repeat(size), tp.Options.forMaxInput(size * 2));
    assert.ok(
      tp.wasm.memory.buffer.byteLength > initialBytes,
      `expected memory.grow (${tp.wasm.memory.buffer.byteLength} > ${initialBytes})`,
    );
    assert.equal(result.outcome, OUTCOME_PASS);
    assert.equal(result.text.length, size);
    assert.equal(result.counts.scalars, size);
  });
});

test("JS string lone surrogates are preserved verbatim with exact UTF-16 unit spans", () => {
  const options = tp.Options.forMaxInput(1024);
  withPolicy(PROSE_STRIP, (policy) => {
    for (const [sample, error, span] of [
      ["\u{D800}", "unpaired_high_surrogate", [0, 1]],
      ["a\u{DC00}b", "unpaired_low_surrogate", [1, 2]],
    ]) {
      const result = policy.admit(sample, options);
      assert.equal(result.outcome, OUTCOME_REFUSE);
      assert.deepEqual(result.at, { stage: "ingress" });
      assert.deepEqual(result.counts, [{ count: 1, subject: { kind: "encoding" } }]);
      assert.deepEqual([...result.violations], [
        {
          at: { stage: "ingress" },
          location: { kind: "exact", span },
          reason: { error, kind: "invalid_encoding" },
        },
      ]);
    }
  });
});

test("UTF-8, UTF-16LE, UTF-16BE + BOM + NFC and embedded NUL", () => {
  const options = tp.Options.forMaxInput(1024);
  const decomposed = [0x65, 0x301, 0x20, 0x40, 0x6e, 0x61, 0x6d, 0x65];
  const utf16 = (littleEndian) => {
    const bytes = new Uint8Array(2 + decomposed.length * 2);
    const dv = new DataView(bytes.buffer);
    [0xfeff, ...decomposed].forEach((unit, i) => dv.setUint16(i * 2, unit, littleEndian));
    return bytes;
  };
  withPolicy(PROSE_STRIP, (prose) => {
    for (const [bytes, encoding, signature] of [
      [new Uint8Array([0xef, 0xbb, 0xbf, ...new TextEncoder().encode(String.fromCodePoint(...decomposed))]), "utf-8", [0, 3]],
      [utf16(true), "utf-16le", [0, 2]],
      [utf16(false), "utf-16be", [0, 2]],
    ]) {
      const result = prose.admit(bytes, options, { encoding });
      assert.equal(result.text, "\u{E9} @name", encoding);
      assert.deepEqual(result.ingress.consumed_signature, signature, encoding);
      assert.deepEqual(
        result.repairs.map((r) => r.rule),
        ["non-nfc@1"],
        encoding,
      );
    }

    // Embedded NUL bytes are kept when allowed, and refused by prose.
    const nulBytes = new Uint8Array([0x61, 0x00, 0x62]);
    assert.equal(withPolicy(NO_RULES, (allowNul) => allowNul.admit(nulBytes, options).text), "a\x00b");
    assert.deepEqual(
      prose.admit(nulBytes, options).violations[0],
      ruleViolation("controls-except-tab-lf@1", [1, 2], 0, "NULL", ["Cc"]),
    );

    // Zeroed Options admit the empty input and nothing longer.
    assert.equal(prose.admit("", new Options()).outcome, OUTCOME_PASS);
    assert.throws(() => prose.admit("hello", new Options()), tooLarge);
  });
});

test("label unrestricted multilingual display names and prose", () => {
  const options = tp.Options.forMaxInput(4096);
  const firstRule = (result) => {
    assert.equal(result.outcome, OUTCOME_REFUSE);
    return result.violations[0].reason.rule;
  };
  withPolicy(LABEL_ANY, (label) => {
    for (const sample of [
      "\u{20BB7}\u{7530}",
      "\u{645}\u{62D}\u{645}\u{62F}",
      "Kal\u{101}\u{2BB}au",
      "\u{E2A}\u{E27}\u{E31}\u{E2A}\u{E14}\u{E35}\u{200B}\u{E04}\u{E23}\u{E31}\u{E1A}",
    ]) {
      const result = label.admit(sample, options);
      assert.equal(result.outcome, OUTCOME_PASS);
      assert.equal(result.text, sample);
    }
    const trimmed = label.admit("  Caf\u{E9} de Paris  ", options);
    assert.equal(trimmed.text, "Caf\u{E9} de Paris");
    const collapsed = label.admit("Caf\u{E9}   de Paris", options);
    assert.equal(collapsed.text, "Caf\u{E9} de Paris");
    assert.deepEqual(collapsed.repairs.map((r) => r.rule), ["repeated-spaces@1"]);
    const crlf = label.admit("a\r\nb", options);
    assert.equal(firstRule(crlf), "line-breaks@1");
    assert.equal(crlf.violations[0].reason.match.kind, "hard_break");
  });
  withPolicy(PROSE_STRIP, (prose) => {
    const result = prose.admit("Hyv\u{E4}\u{E4} p\u{E4}iv\u{E4}\u{E4}!\r\nKuinka voit?", options);
    assert.equal(result.text, "Hyv\u{E4}\u{E4} p\u{E4}iv\u{E4}\u{E4}!\nKuinka voit?");
    assert.equal(result.repairs[0].rule, "cr@1");
    assert.equal(firstRule(prose.admit("a \u{301} \n", options)), "detached-marks@1");
  });
});

/** The UTF-16 code unit index of each UTF-8 byte offset of `text` that starts or ends a code point. */
function unitsOfBytes(text) {
  const index = new Map([[0, 0]]);
  let bytes = 0;
  let units = 0;
  for (const ch of text) {
    bytes += new TextEncoder().encode(ch).length;
    units += ch.length;
    index.set(bytes, units);
  }
  return (offset) => {
    assert.ok(index.has(offset), `offset ${offset} of ${JSON.stringify(text)}`);
    return index.get(offset);
  };
}

const same = (offset) => offset;

/**
 * `record` with every range into the input moved through `inputs` and each `surviving` range
 * through `outputs`; `before`, which counts UTF-8 bytes of a repair pass's input, is left as it is.
 */
function relocated(record, inputs, outputs = same) {
  if (Array.isArray(record)) {
    return record.map((item) => relocated(item, inputs, outputs));
  }
  if (record === null || typeof record !== "object") {
    return record;
  }
  return Object.fromEntries(
    Object.entries(record).map(([key, value]) => {
      if ((key === "span" || key === "consumed_signature") && value !== null) {
        return [key, value.map(inputs)];
      }
      if (key === "spans") {
        return [key, value.map((span) => span.map(inputs))];
      }
      if (key === "surviving" && value !== null) {
        return [key, value.map(outputs)];
      }
      if (key === "before") {
        return [key, value];
      }
      return [key, relocated(value, inputs, outputs)];
    }),
  );
}

test("full semantic parity across all vectors in semantic-core-1.json", async () => {
  const doc = JSON.parse(await readFile(VECTORS_URL, "utf8"));
  assert.equal(doc.schema, 2);
  assert.equal(doc.semantics, "core@1");
  assert.ok(doc.vectors.length >= 44);
  const options = tp.Options.forMaxInput(65_536);
  const encodings = { utf8_bytes: "utf-8", utf16le_bytes: "utf-16le", utf16be_bytes: "utf-16be" };

  const admit = (policy, inp) => {
    if (inp.kind === "str") {
      return policy.admit(new TextEncoder().encode(inp.text), options, { encoding: "utf-8", diagnostic: true });
    }
    if (inp.kind === "utf16_units") {
      return policy.admit(u16ArrayToNativeBytes(inp.units), options, { encoding: "utf-16", diagnostic: true });
    }
    assert.ok(inp.kind in encodings, inp.kind);
    return policy.admit(new Uint8Array(inp.bytes), options, { encoding: encodings[inp.kind], diagnostic: true });
  };
  const verify = (result, exp, ctx) => {
    if (exp.outcome === "pass") {
      assert.equal(result.outcome, OUTCOME_PASS, ctx);
      assert.equal(result.text, exp.output, ctx);
      // Locations count the input's bytes or units, and `surviving` the accepted string's units.
      assert.deepEqual(acceptedRecord(result), relocated(exp.accepted, same, unitsOfBytes(exp.output)), ctx);
    } else {
      assert.equal(result.outcome, OUTCOME_REFUSE, ctx);
      assert.deepEqual(refusalRecord(result), exp.refusal, ctx);
    }
  };

  for (const vec of doc.vectors) {
    const { id, input, expected } = vec;
    const policy = tp.Policy.parse(vec.policy);
    try {
      verify(admit(policy, input), expected, id);
      if (input.kind !== "str") {
        continue;
      }
      // A JS string passes as UTF-16 and is located in its code units: the same record, with
      // each UTF-8 location moved to the code unit it starts or ends.
      const native = policy.admit(input.text, options, { diagnostic: true });
      const inputs = unitsOfBytes(input.text);
      if (expected.outcome === "pass") {
        assert.equal(native.outcome, OUTCOME_PASS, id);
        assert.equal(native.text, expected.output, id);
        const want = relocated(expected.accepted, inputs, unitsOfBytes(expected.output));
        want.ingress = { ...want.ingress, encoding: "utf-16", offset_unit: "utf16_units" };
        assert.deepEqual(acceptedRecord(native), want, id);
      } else {
        assert.equal(native.outcome, OUTCOME_REFUSE, id);
        const want = relocated(expected.refusal, inputs);
        want.ingress = { ...want.ingress, encoding: "utf-16", offset_unit: "utf16_units" };
        assert.deepEqual(refusalRecord(native), want, id);
      }
    } finally {
      policy.dispose();
    }
  }

  for (const pair of doc.equivalence_pairs) {
    const policy = tp.Policy.parse(pair.policy);
    try {
      const [first, second] = [admit(policy, pair.first), admit(policy, pair.second)];
      assert.equal(first.text === second.text, pair.relation === "same", pair.id);
    } finally {
      policy.dispose();
    }
  }

  for (const reentry of doc.reentry_cases) {
    const policy = tp.Policy.parse(reentry.policy);
    try {
      const first = admit(policy, reentry.input);
      verify(first, reentry.first_pass, `${reentry.id}.first_pass`);
      verify(admit(policy, { kind: "str", text: first.text }), reentry.reentry, `${reentry.id}.reentry`);
    } finally {
      policy.dispose();
    }
  }
});

test("browser demo.html stays offline and imports valid bindings", async () => {
  const html = await readFile(new URL("demo.html", import.meta.url), "utf8");
  assert.doesNotMatch(html, /https?:\/\//i, "demo.html must not reference external HTTP/HTTPS URLs");

  const importMatch = html.match(/import\s*\{([^}]+)\}\s*from\s*["']\.\/text-policy\.mjs["']/);
  assert.ok(importMatch, "demo.html must import bindings from ./text-policy.mjs");

  const moduleExports = await import("./text-policy.mjs");
  const importedNames = importMatch[1]
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean);
  assert.ok(importedNames.length > 0, "demo.html must import at least one symbol");
  for (const name of importedNames) {
    assert.ok(name in moduleExports, `missing export ${name} in text-policy.mjs`);
  }
});

/** A Uint8Array that fails the test when any of its bytes is read. */
function unreadable(bytes) {
  return new Proxy(bytes, {
    get(target, key) {
      if (typeof key === "string" && /^[0-9]+$/.test(key)) {
        throw new Error("the binding read an input over its cap");
      }
      const value = Reflect.get(target, key, target);
      return typeof value === "function" ? value.bind(target) : value;
    },
  });
}

test("an input over its cap is refused before it is copied, however it starts", () => {
  withPolicy(PROSE_STRIP, (policy) => {
    const malformed = {
      "utf-8": new Uint8Array(64).fill(0xff),
      "utf-16le": new Uint8Array(64).map((_, i) => (i % 2 === 0 ? 0x00 : 0xdc)),
      "utf-16be": new Uint8Array(64).map((_, i) => (i % 2 === 0 ? 0xdc : 0x00)),
      "utf-16": new Uint8Array(new Uint16Array(32).fill(0xdc00).buffer),
    };
    const over = new Options({ ...tp.Options.forMaxInput(64), inputBytes: 63 });
    const at = tp.Options.forMaxInput(64);
    for (const [encoding, bytes] of Object.entries(malformed)) {
      for (const input of [bytes, new Uint8Array(64).fill(0x61)]) {
        assert.throws(() => policy.admit(unreadable(input), over, { encoding }), tooLarge, encoding);
        assert.throws(() => tp.inspect(EDITION_ID, unreadable(input), over, { encoding }), tooLarge, encoding);
        assert.ok([OUTCOME_PASS, OUTCOME_REFUSE].includes(policy.admit(input, at, { encoding }).outcome));
        assert.ok(
          [INSPECTION_COMPLETE, INSPECTION_INVALID_ENCODING].includes(
            tp.inspect(EDITION_ID, input, at, { encoding }).outcome,
          ),
        );
      }
    }

    // A string twice the size of WASM memory, starting with a lone surrogate, one unit over its
    // cap: copying it would have to grow the memory.
    const memory = tp.wasm.memory.buffer.byteLength;
    const units = memory + 1;
    const text = `\u{DC00}${"a".repeat(units - 1)}`;
    const cap = new Options({ ...tp.Options.forMaxInput(64), inputBytes: units * 2 - 1 });
    assert.throws(() => policy.admit(text, cap), tooLarge);
    assert.throws(() => tp.inspect(EDITION_ID, text, cap), tooLarge);
    assert.equal(tp.wasm.memory.buffer.byteLength, memory);
    const short = `\u{DC00}${"a".repeat(31)}`;
    assert.throws(() => policy.admit(short, new Options({ ...at, inputBytes: 63 })), tooLarge);
    assert.deepEqual(policy.admit(short, at).at, { stage: "ingress" });
  });
});

test("output and storage caps stop a call with their status and no result", () => {
  withPolicy({ ...NO_RULES, actions: { "space-variants@1": "repair" } }, (policy) => {
    const caps = tp.Options.forMaxInput(64);
    const bytes = new TextEncoder().encode("a\u{A0}b");
    assert.equal(policy.admit(bytes, new Options({ ...caps, outputBytes: 3 })).text, "a b");
    for (const [limits, status] of [
      [{ outputBytes: 2 }, STATUS_OUTPUT_CAPACITY],
      [{ storageBytes: 0 }, STATUS_STORAGE_CAPACITY],
    ]) {
      assert.throws(
        () => policy.admit(bytes, new Options({ ...caps, ...limits })),
        (err) => err instanceof TextPolicyError && err.status === status,
      );
    }
    assert.throws(
      () => tp.inspect(EDITION_ID, "\u{E20}\u{E32}", new Options({ ...caps, storageBytes: 0 })),
      (err) => err instanceof TextPolicyError && err.status === STATUS_STORAGE_CAPACITY,
    );
  });
});

/** Unsigned LEB128, which also encodes these small `i32.const` values. */
function leb(value) {
  const out = [];
  let rest = value;
  do {
    let byte = rest & 0x7f;
    rest >>>= 7;
    if (rest !== 0) {
      byte |= 0x80;
    }
    out.push(byte);
  } while (rest !== 0);
  return out;
}

const vec = (items) => [...leb(items.length), ...items.flat()];
const wasmName = (text) => vec([...new TextEncoder().encode(text)].map((byte) => [byte]));
const wasmSection = (id, body) => [id, ...leb(body.length), ...body];

/**
 * A WebAssembly module with one page of memory, a data segment at 1024, and the given exports:
 * `name -> [parameter count, instructions]`, each taking i32 parameters and returning one i32.
 */
function stubModule(functions, data) {
  const entries = Object.entries(functions);
  const types = entries.map(([, [params]]) => [0x60, ...vec(Array(params).fill([0x7f])), 1, 0x7f]);
  const bodies = entries.map(([, [, code]]) => {
    const body = [0, ...code, 0x0b];
    return [...leb(body.length), ...body];
  });
  return new Uint8Array([
    0x00, 0x61, 0x73, 0x6d, 1, 0, 0, 0,
    ...wasmSection(1, vec(types)),
    ...wasmSection(3, vec(entries.map((_, i) => leb(i)))),
    ...wasmSection(5, vec([[0, 1]])),
    ...wasmSection(
      7,
      vec([[...wasmName("memory"), 2, 0], ...entries.map(([name], i) => [...wasmName(name), 0, ...leb(i)])]),
    ),
    ...wasmSection(10, vec(bodies)),
    ...wasmSection(11, vec([[0, 0x41, ...leb(1024), 0x0b, ...vec([...data].map((byte) => [byte]))]])),
  ]);
}

const i32 = (value) => [0x41, ...leb(value)];
const UNREACHABLE = [0x00];

/** The functions the real module exports, which a stub module exports too. */
const MODULE_FUNCTIONS = WebAssembly.Module.exports(new WebAssembly.Module(await readFile(WASM_URL)))
  .filter((entry) => entry.kind === "function")
  .map((entry) => entry.name);

/**
 * A module of ABI `abi` that exports every function the real module does, each trapping when
 * called, except that `tp_experimental_api(7)` is nonzero only when `experimental` and the
 * inspection format is `tag`.
 */
function stubLibrary(abi, experimental, tag) {
  const bytes = new TextEncoder().encode(tag);
  // local.get 0; i32.const 1024; i32.store; local.get 1; i32.const len; i32.store; i32.const 0
  const lend = [0x20, 0, ...i32(1024), 0x36, 2, 0, 0x20, 1, ...i32(bytes.length), 0x36, 2, 0, ...i32(0)];
  // (local.get 0 == 7) * 1024: a table pointer for tier 7 alone.
  const table = [0x20, 0, ...i32(EXPERIMENTAL_ABI_VERSION), 0x46, ...i32(1024), 0x6c];
  return stubModule(
    {
      ...Object.fromEntries(MODULE_FUNCTIONS.map((name) => [name, [0, UNREACHABLE]])),
      tp_abi_version: [0, i32(abi)],
      tp_experimental_api: [1, experimental ? table : i32(0)],
      tp_inspection_format: [2, lend],
      tp_wasm_alloc: [1, i32(2048)],
      tp_wasm_dealloc: [2, i32(0)],
    },
    bytes,
  );
}

const unsupported = (message) => (err) =>
  err instanceof TextPolicyError && err.status === STATUS_UNSUPPORTED && err.message === message;
const NO_TIER = `the module does not implement experimental tier ${EXPERIMENTAL_ABI_VERSION}, which this binding uses`;

test("a module of another ABI is refused when it loads", async () => {
  // Another major version, older or newer, or the ABI numbers before major and minor. No minor
  // version is earlier than 1.0, the first publication.
  for (const [abi, shown] of [[0x2_0000, "2.0"], [0x2_0005, "2.5"], [5, "0.5"], [0, "0.0"]]) {
    await assert.rejects(
      loadTextPolicy(stubLibrary(abi, true, INSPECTION_FORMAT)),
      unsupported(`the module implements text-policy ABI ${shown}; this binding needs ABI 1.0 or a later 1.x`),
    );
  }
  // A later minor version of the same major loads.
  await loadTextPolicy(stubLibrary(0x1_0007, true, INSPECTION_FORMAT));
});

test("inspection without the tier or of another format is refused before the module inspects", async () => {
  const caps = new Options({ inputBytes: 64, outputBytes: 256, storageBytes: 1 << 20 });
  for (const [experimental, tag, message] of [
    [false, INSPECTION_FORMAT, NO_TIER],
    [
      true,
      "inspection-experimental-4",
      'the module writes inspection format "inspection-experimental-4"; this binding reads "inspection-experimental-3"',
    ],
  ]) {
    const stub = await loadTextPolicy(stubLibrary((ABI_VERSION_MAJOR << 16) | ABI_VERSION_MINOR, experimental, tag));
    for (const input of ["a", new Uint8Array([0x61])]) {
      assert.throws(() => stub.inspect(EDITION_ID, input, caps), unsupported(message));
      assert.throws(() => stub.review(EDITION_ID, input, caps), unsupported(message));
      if (!experimental) {
        assert.throws(() => stub.transform(REMOVE_ETX, input, caps), unsupported(message));
      }
    }
  }
  // A compatible stub gets as far as its inspection entry point, which traps.
  const compatible = await loadTextPolicy(stubLibrary((ABI_VERSION_MAJOR << 16) | ABI_VERSION_MINOR, true, INSPECTION_FORMAT));
  assert.throws(() => compatible.inspect(EDITION_ID, "a", caps), WebAssembly.RuntimeError);
  assert.throws(() => compatible.review(EDITION_ID, "a", caps), WebAssembly.RuntimeError);
  // The real module reports what the binding reads, and every result carries the format.
  assert.equal(tp.inspect(EDITION_ID, "a", caps).format, INSPECTION_FORMAT);
});

test("caps stop at the most the library addresses", () => {
  const ceiling = 2 ** 32 - 1;
  for (const [maximum, input, output] of [
    [2n ** 64n - 1n, ceiling, ceiling],
    [2n ** 32n, ceiling, ceiling],
    [ceiling, ceiling, ceiling],
    [2 ** 30, 2 ** 30, ceiling],
    [2 ** 30 - 1, 2 ** 30 - 1, 4 * (2 ** 30 - 1)],
    [0, 0, 0],
  ]) {
    const options = tp.Options.forMaxInput(maximum);
    assert.deepEqual(
      [options.inputBytes, options.outputBytes, options.storageBytes],
      [input, output, 72 * input + 65_536],
      String(maximum),
    );
  }
  assert.throws(
    () => tp.Options.forMaxInput(2n ** 64n),
    (err) => err instanceof TextPolicyError && err.status === STATUS_INVALID_ARGUMENT,
  );

  // A cap above the ceiling counts as the ceiling: an input one byte longer is refused before
  // the binding reads or copies it. The array claims a length it does not have.
  class Unbacked extends Uint8Array {
    get byteLength() {
      return ceiling + 1;
    }
  }
  const unlimited = new Options({ inputBytes: 2n ** 64n - 1n, outputBytes: 2n ** 64n - 1n, storageBytes: 2n ** 64n - 1n });
  withPolicy(PROSE_STRIP, (policy) => {
    for (const encoding of ["utf-8", "utf-16le", "utf-16"]) {
      const huge = unreadable(new Unbacked(0));
      assert.throws(() => policy.admit(huge, unlimited, { encoding }), tooLarge, encoding);
      assert.throws(() => tp.inspect(EDITION_ID, huge, unlimited, { encoding }), tooLarge, encoding);
    }
  });
});

test("a wrong type throws TypeError, a wrong value STATUS_INVALID_ARGUMENT with a status name, and bytes may be an ArrayBuffer", () => {
  const options = tp.Options.forMaxInput(64);
  const wrongType = (message) => (err) =>
    err instanceof TypeError && !(err instanceof TextPolicyError) && err.message === message;
  const invalid = (message) => (err) =>
    err instanceof TextPolicyError &&
    err.status === STATUS_INVALID_ARGUMENT &&
    err.statusName === "STATUS_INVALID_ARGUMENT" &&
    tp[err.statusName] === err.status &&
    err.message === message;
  withPolicy(LABEL_ANY, (policy) => {
    assert.throws(
      () => policy.admit("a", { inputBytes: 64 }),
      wrongType("admit takes an Options, such as tp.Options.forMaxInput(maxInputBytes), got a plain object"),
    );
    assert.throws(
      () => policy.admit("a", 4096),
      wrongType("admit takes an Options, such as tp.Options.forMaxInput(maxInputBytes), got 4096"),
    );
    // The field application's cases: a JS app that catches TypeError for a programming slip gets it.
    for (const [input, shown] of [[123, "123"], [null, "null"], [new String("abc"), "a String"]]) {
      assert.throws(
        () => policy.admit(input, options),
        wrongType(`the input must be a string, a Uint8Array or an ArrayBuffer, got ${shown}`),
      );
    }
    assert.throws(() => policy.optionsForText("5"), wrongType('maxUnits must be a number or BigInt, got "5"'));
    assert.throws(
      () => policy.optionsForText(-1),
      invalid("maxUnits must be a non-negative safe integer or BigInt"),
    );
    assert.throws(() => policy.admit(new Uint8Array([0x61]), options, { encoding: true }), TypeError);
    assert.throws(() => tp.explain(5), wrongType("the ID must be a string, got 5"));
    // One spelling per encoding: the one the record's `ingress.encoding` uses.
    for (const alias of ["utf-16-le", "UTF-8", "utf8", "utf-16-native"]) {
      assert.throws(
        () => policy.admit(new Uint8Array([0x61]), options, { encoding: alias }),
        invalid(
          `encoding must be one of "utf-8", "utf-16le", "utf-16be", "utf-16" or an ENCODING_ constant, got "${alias}"`,
        ),
      );
    }
    for (const encoding of ["utf-8", "utf-16le", "utf-16be", "utf-16"]) {
      const bytes = encoding === "utf-8" ? new Uint8Array([0x61]) : new Uint8Array([0x61, 0x00].slice(0, 2));
      const result = policy.admit(bytes.buffer, options, { encoding });
      assert.equal(result.ingress.encoding, encoding);
    }
    const fromBuffer = policy.admit(new TextEncoder().encode("Caf\u{E9}").buffer, options);
    assert.equal(fromBuffer.text, "Caf\u{E9}");
    const pinned = new TextEncoder().encode(policy.policyString()).buffer;
    const parsed = tp.Policy.parse(pinned);
    assert.ok(parsed.equals(policy));
    parsed.dispose();
  });
  assert.equal(tp.inspect(EDITION_ID, new Uint8Array([0x61]).buffer, options).counts.bytes, 1);
  assert.throws(
    () => tp.Policy.build({ edition: "u99", repertoire: "any" }),
    (err) => err.statusName === "STATUS_UNSUPPORTED",
  );
});

test("every result names its outcome, as a log line shows it", () => {
  const options = tp.Options.forMaxInput(64);
  withPolicy(LABEL_ANY, (policy) => {
    assert.equal(policy.admit("a", options).outcome, "pass");
    assert.equal(policy.admit("a\u202Eb", options).outcome, "refuse");
    assert.equal(JSON.parse(JSON.stringify(policy.admit("a", options))).outcome, tp.OUTCOME_PASS);
    assert.equal(policy.clean(REMOVE_ETX, "a\u0003", options).outcome, "complete");
    const malformed = new Uint8Array([0x61, 0xff]);
    assert.deepEqual(policy.clean(REMOVE_ETX, malformed, options), {
      outcome: "invalid_encoding",
      error: "invalid_utf8",
      ingress: policy.admit(malformed, options).ingress,
      location: { kind: "exact", span: [1, 2] },
    });
  });
  assert.equal(tp.inspect(EDITION_ID, "a", options).outcome, "complete");
  assert.equal(tp.inspect(EDITION_ID, new Uint8Array([0xff]), options).outcome, "invalid_encoding");
  assert.deepEqual(
    ["a", "a\u202Eb", new Uint8Array([0xff])].map((text) => tp.review(EDITION_ID, text, options).outcome),
    [tp.REVIEW_CLEAR, tp.REVIEW_ATTENTION, tp.REVIEW_INVALID_ENCODING],
  );
  assert.deepEqual(
    [tp.REVIEW_CLEAR, tp.REVIEW_ATTENTION, tp.REVIEW_INVALID_ENCODING],
    ["clear", "attention", "invalid"],
  );
});

test("scalarLabels tells apart a change whose texts look alike", () => {
  withPolicy(LABEL_ANY, (policy) => {
    const cleaned = policy.clean(`tx-experimental-1:${EDITION_ID}:`, "Jose\u0301", policy.optionsForText(16));
    const [change] = cleaned.changes;
    assert.deepEqual(
      [tp.scalarLabels(EDITION_ID, change.removed), tp.scalarLabels(EDITION_ID, change.replacement)],
      [["U+0065 LATIN SMALL LETTER E", "U+0301 COMBINING ACUTE ACCENT"], ["U+00E9 LATIN SMALL LETTER E WITH ACUTE"]],
    );
  });
  assert.deepEqual(tp.scalarLabels(EDITION_ID, "\0\uE000\u0378\uD800\u{1F600}"), [
    "U+0000 NULL",
    "U+E000 PRIVATE USE",
    "U+0378 UNASSIGNED",
    "U+D800",
    "U+1F600 GRINNING FACE",
  ]);
  assert.throws(
    () => tp.scalarLabels("u99", "a"),
    (err) => err.status === STATUS_UNSUPPORTED && err.requestedEdition === "u99",
  );
  assert.throws(() => tp.scalarLabels(EDITION_ID, 5), TypeError);
  assert.throws(() => tp.scalarLabels(null, "a"), TypeError);
});

test("a check gives what admit, descriptions and an empty-recipe cleaning give", () => {
  const texts = [
    "Alice",
    "  Jo\u200Bhn\u00A0Smith  ",
    "a\u200Fb",
    "\u200Ex",
    "Jose\u0301",
    "Ali\u202Ece",
    "e\u200B\u0301",
    "",
    "   ",
    "a\r\nb",
    "line\u0003feed",
    "\u{1F469}\u200D\u{1F52C} and \u{1F1EB}\u{1F1EE}",
    "p\u0430ypal",
    "x\u{E0041}\u{E0042}y",
    "a\uD800b",
    "a very long name that is over the limit of twenty graphemes",
  ];
  const label = tp.catalogue().presets.find((preset) => preset.id === "label@1").rules;
  const rejecting = Object.fromEntries(
    Object.entries(label)
      .filter(([, action]) => action === "repair")
      .map(([rule]) => [rule, "reject"]),
  );
  const settings = [
    { ...LABEL_ANY, limits: { graphemes: { min: 1, max: 20 } } },
    { edition: EDITION_ID, preset: "prose@1" },
    { edition: EDITION_ID, preset: "label@1", repertoire: ["latin-text@1"] },
    { ...LABEL_ANY, actions: rejecting },
  ];
  const options = tp.Options.forMaxInput(4096);
  for (const each of settings) {
    withPolicy(each, (policy) => {
      for (const text of texts) {
        for (const input of [text, new TextEncoder().encode(text)]) {
          const admitted = policy.admit(input, options);
          const messages = (refused) =>
            refused.findings.items.map((item, i) => {
              const id = item.reasons[0].id;
              const { kind } = item.location;
              const span =
                kind === "whole_field"
                  ? null
                  : kind === "disjoint"
                    ? [item.location.spans[0][0], item.location.spans.at(-1)[1]]
                    : item.location.span;
              return { id, next_step: tp.explain(id).nextStep, span, text: refused.descriptions[i] };
            });
          const expected =
            admitted.outcome === "pass"
              ? {
                  accepted: true,
                  changes: policy.clean(`tx-experimental-1:${EDITION_ID}:`, input, options).changes,
                  checks_not_run: [],
                  ingress: admitted.ingress,
                  messages: [],
                  text: admitted.text,
                }
              : {
                  accepted: false,
                  changes: [],
                  checks_not_run: admitted.findings.checks_not_run,
                  ingress: admitted.ingress,
                  messages: messages(admitted),
                  text: null,
                };
          // A check's words start with the description and add what needs the input, such as the
          // text before the finding, which a description, from the refusal alone, leaves out.
          const checked = policy.check(input, options);
          checked.messages.forEach((message, i) => {
            const description = expected.messages[i]?.text;
            assert.ok(
              typeof description === "string" && message.text.startsWith(description),
              `${JSON.stringify(message.text)} for ${JSON.stringify(description)}`,
            );
            message.text = description;
          });
          assert.deepEqual(checked, expected, JSON.stringify(text));
        }
      }
    });
  }
  withPolicy(LABEL_ANY, (policy) => {
    assert.throws(
      () => policy.check("too long", policy.optionsForText(2)),
      (err) => err.status === STATUS_INPUT_TOO_LARGE,
    );
    assert.throws(() => policy.check("a", tp.Options.forMaxInput(8), { diagnostic: true }), TypeError);
  });
});

test("a check writes every hidden character of its quote as a code point", () => {
  // A message spelled in supplementary variation selectors, a joiner, a variation selector in an
  // emoji sequence and a tag character: none stays raw in the words a form shows.
  const hidden = Array.from({ length: 28 }, (_, n) => String.fromCodePoint(0xe0100 + n)).join("");
  const text = `Thanks${hidden}ab\u{200D}c\u{1F600}\u{FE0F}\u{E0041}\u{202E}`;
  withPolicy({ edition: EDITION_ID, preset: "source@1" }, (policy) => {
    const { messages } = policy.check(text, policy.optionsForText(100));
    const last = messages.at(-1).text;
    assert.ok(last.includes("<U+E0100><U+E0101>"), last);
    assert.ok(last.includes("ab<U+200D>c\u{1F600}<U+FE0F><U+E0041>"), last);
    for (const { text: said } of messages) {
      assert.ok(!/[\p{Cc}\p{Cf}\p{Co}\p{Cn}\p{Mn}\p{Zs}]/u.test(said.replace(/ /g, "")), JSON.stringify(said));
    }
  });
});

test("a check has a message for every length limit that failed", () => {
  withPolicy({ ...LABEL_ANY, limits: { graphemes: { min: 3, max: 5 }, utf16: { max: 6 } } }, (policy) => {
    const options = policy.optionsForText(100);
    const both = policy.check("abcdefgh", options).messages;
    assert.deepEqual(
      both.map((message) => message.text).sort(),
      [
        "is longer than this field allows (8 UTF-16 units, at most 6)",
        "is longer than this field allows (8 graphemes, at most 5)",
      ].sort(),
    );
    assert.deepEqual(both.map((message) => message.span), [null, null]);
    assert.equal(policy.admit("abcdefgh", options).violations.total, 2);
    assert.equal(policy.check("abcdef", options).messages.length, 1);
  });
});

test("review gives the review document, located in the input's units", () => {
  const caps = tp.Options.forMaxInput(4096);
  const text = "\u{1F600}a\u202Eb";
  const asString = tp.review(EDITION_ID, text, caps);
  assert.equal(asString.classification, "review@1");
  assert.equal(asString.format, INSPECTION_FORMAT);
  assert.equal(asString.edition.id, EDITION_ID);
  assert.equal(asString.medium, "string");
  assert.equal(asString.outcome, "attention");
  assert.equal(asString.warnings, 1);
  const first = asString.locations.items[0];
  assert.equal(first.reason, "review:direction-override");
  // UTF-16 code units of the string; bytes of UTF-8 bytes.
  assert.deepEqual(first.span, [3, 4]);
  assert.equal(text.slice(...first.span), "\u202E");
  const asBytes = tp.review(EDITION_ID, new TextEncoder().encode(text), caps);
  assert.deepEqual(asBytes.locations.items[0].span, [5, 8]);
  assert.equal(asString.reasons[0].label, "Direction override");

  // The medium decides a leading U+FEFF.
  assert.equal(tp.review(EDITION_ID, "\uFEFF# title\n", caps, { medium: "file" }).outcome, "clear");
  assert.equal(tp.review(EDITION_ID, "\uFEFF# title\n", caps).outcome, "attention");
  // Counts stay exact however few locations are shown.
  const capped = tp.review(EDITION_ID, `${"\u200B".repeat(150)}x\u202E`, caps, { shown: 2 });
  assert.equal(capped.warnings, 151);
  assert.deepEqual(
    [capped.locations.items.length, capped.locations.total, capped.locations.truncated],
    [2, 151, true],
  );
  assert.deepEqual(capped.locations.items.map((item) => item.reason), ["review:direction-override", "review:zero-width-space"]);
  // Repetitive layout conventions are summarized with exact counts and line-range departures.
  const crlfText = "\u{1F600} line\n" + "key = val\r\n".repeat(6);
  const crlfRev = tp.review(EDITION_ID, crlfText, caps, { medium: "file" });
  assert.equal(crlfRev.layout_conventions.length, 1);
  assert.equal(crlfRev.layout_conventions[0].kind, "crlf-line-endings");
  assert.equal(crlfRev.layout_conventions[0].uniform, false);
  assert.deepEqual(crlfRev.layout_conventions[0].departures, {
    items: [{ start_line: 1, end_line: 1 }],
    total: 1,
    truncated: false,
  });
  const rangedCrlf = "\u{1F600} a\nb\nc\n" + "key = val\r\n".repeat(15);
  const rangedRev = tp.review(EDITION_ID, rangedCrlf, caps, { medium: "file" });
  assert.deepEqual(rangedRev.layout_conventions[0].departures, {
    items: [{ start_line: 1, end_line: 3 }],
    total: 3,
    truncated: false,
  });
  // Malformed input is invalid, never clear, and carries ingress.
  const invalid = tp.review(EDITION_ID, "a\uDC00", caps);
  assert.deepEqual([invalid.outcome, invalid.error, invalid.location.span], ["invalid", "unpaired_low_surrogate", [1, 2]]);
  assert.deepEqual(invalid.ingress, { consumed_signature: null, encoding: "utf-16", offset_unit: "utf16_units" });
  const invalidBytes = tp.review(EDITION_ID, new Uint8Array([0x61, 0xff]), caps, { medium: "file" });
  assert.deepEqual(
    [invalidBytes.outcome, invalidBytes.error, invalidBytes.location.span],
    ["invalid", "invalid_utf8", [1, 2]],
  );
  assert.deepEqual(invalidBytes.ingress, { consumed_signature: null, encoding: "utf-8", offset_unit: "bytes" });
  // A review that cannot finish throws.
  assert.throws(() => tp.review(EDITION_ID, "abcdef", tp.Options.forMaxInput(2)), tooLarge);
  const tight = new Options({ inputBytes: 1 << 16, outputBytes: 1 << 18, storageBytes: 0 });
  assert.throws(
    () => tp.review(EDITION_ID, "\u200B".repeat(4000), tight),
    (err) => err instanceof TextPolicyError && err.status === STATUS_STORAGE_CAPACITY,
  );
  assert.throws(
    () => tp.review(EDITION_ID, "a", caps, { medium: "paper" }),
    (err) => err instanceof TextPolicyError && err.status === STATUS_INVALID_ARGUMENT,
  );
  assert.throws(() => tp.review(EDITION_ID, "a", caps, { shwn: 3 }), TypeError);
  assert.throws(() => tp.review(EDITION_ID, "a", caps, { medium: 1 }), TypeError);
  assert.throws(
    () => tp.review("u99", "a", caps),
    (err) => err.statusName === "STATUS_UNSUPPORTED",
  );
});

const DTS_URL = new URL("text-policy.d.ts", import.meta.url);

test("text-policy.d.ts declares every export, every API member and every policy method", async () => {
  const dts = await readFile(DTS_URL, "utf8");
  const declared = [...dts.matchAll(/^export declare (?:const|function|class) (\w+)/gm)].map((m) => m[1]);
  assert.deepEqual(declared.sort(), Object.keys(binding).sort());
  const block = (name) => {
    const start = dts.indexOf(`export interface ${name} {`);
    assert.ok(start >= 0, name);
    let depth = 0;
    for (let i = dts.indexOf("{", start); i < dts.length; i += 1) {
      if (dts[i] === "{") depth += 1;
      if (dts[i] === "}" && --depth === 0) return dts.slice(dts.indexOf("{", start) + 1, i);
    }
    throw new Error(name);
  };
  // Members at the block's own level: two spaces in, then a name.
  const members = (body) => [...body.matchAll(/^ {2}(?:readonly )?(\w+|\[Symbol\.\w+\])\??[(:]/gm)].map((m) => m[1]);
  assert.deepEqual(members(block("TextPolicy")).sort(), Object.keys(tp).sort());
  const policy = tp.Policy.build(LABEL_ANY);
  const methods = Object.getOwnPropertyNames(Object.getPrototypeOf(policy)).filter((name) => name !== "constructor");
  assert.deepEqual(members(block("Policy")).filter((name) => !name.startsWith("[")).sort(), methods.sort());
  assert.equal(typeof policy[Symbol.dispose], "function");
  policy.dispose();
  const errorMembers = members(dts.slice(dts.indexOf("export declare class TextPolicyError")));
  const error = new TextPolicyError(STATUS_INVALID_ARGUMENT, "x");
  for (const name of Object.keys(error)) assert.ok(errorMembers.includes(name), name);

  // The declarations are TypeScript that strips to nothing: Node.js parses them as a module.
  const dir = await mkdtemp(join(tmpdir(), "text-policy-dts-"));
  try {
    const copy = join(dir, "declarations.mts");
    await writeFile(copy, dts);
    const run = spawnSync(process.execPath, [copy], { encoding: "utf8" });
    assert.equal(run.status, 0, run.stderr);
  } finally {
    await rm(dir, { recursive: true });
  }
});

test("JavaScript records have the types the Python binding declares", async () => {
  const doc = JSON.parse(await readFile(VECTORS_URL, "utf8"));
  const options = tp.Options.forMaxInput(65_536);
  const encodings = { utf8_bytes: "utf-8", utf16le_bytes: "utf-16le", utf16be_bytes: "utf-16be" };
  const entries = [];
  const add = (result) => {
    const { outcome, text, proposed, admission, ...record } = result;
    const inspected = record.format !== undefined;
    const shape = inspected
      ? outcome === INSPECTION_COMPLETE
        ? "inspection"
        : "invalid_encoding"
      : record.history !== undefined
        ? "cleaning"
        : record.error !== undefined
          ? "malformed_input"
          : text !== undefined
            ? "pass"
            : "refusal";
    entries.push({ shape, record: asRecord(record) });
    if (admission !== undefined) add(admission);
  };
  for (const vec of doc.vectors) {
    const policy = tp.Policy.parse(vec.policy);
    try {
      entries.push({ shape: "settings", record: policy.settings() });
      const inp = vec.input;
      if (inp.kind === "str") {
        add(policy.admit(inp.text, options, { diagnostic: true }));
      } else if (inp.kind === "utf16_units") {
        add(policy.admit(u16ArrayToNativeBytes(inp.units), options, { encoding: "utf-16" }));
      } else {
        add(policy.admit(new Uint8Array(inp.bytes), options, { encoding: encodings[inp.kind] }));
      }
    } finally {
      policy.dispose();
    }
  }
  for (const input of ["Caf\u{E9} \u{430}\u{200B}\u{1F600}", new Uint8Array([0x61, 0xff])]) {
    add(tp.inspect(EDITION_ID, input, options, { occurrences: 8, characters: 8, scalars: 8 }));
  }
  withPolicy({ edition: EDITION_ID, preset: "prose@1" }, (policy) => {
    for (const input of ["a\u0003b", "a\u0003\u0007", new Uint8Array([0x61, 0xff])]) {
      add(policy.clean(REMOVE_ETX, input, options));
    }
  });
  add(tp.transform(REMOVE_ETX, "\u{1F600}\u0003", options));
  assert.deepEqual(
    [...new Set(entries.map((entry) => entry.shape))].sort(),
    ["cleaning", "inspection", "invalid_encoding", "malformed_input", "pass", "refusal", "settings"],
  );
  const dir = await mkdtemp(join(tmpdir(), "text-policy-records-"));
  try {
    const file = join(dir, "records.json");
    await writeFile(file, JSON.stringify(entries));
    const checker = fileURLToPath(new URL("../record_types.py", import.meta.url));
    const run = spawnSync(
      "uv",
      ["run", "--offline", "--no-project", "--no-python-downloads", "--python", ">=3.11", "python", "-I", checker, "records", file],
      { encoding: "utf8" },
    );
    assert.equal(run.error, undefined, "uv runs the record check");
    assert.equal(run.status, 0, run.stderr);
  } finally {
    await rm(dir, { recursive: true });
  }
});

test("a refusal groups its findings in UTF-16 units and says what it did not check", () => {
  const username = tp.Policy.build({
    edition: EDITION_ID,
    preset: "label@1",
    repertoire: ["latin-text@1"],
    actions: { "paste-debris@1": "reject" },
    limits: { graphemes: { min: 3, max: 20 } },
  });
  try {
    // An emoji takes two UTF-16 units, so the zero width space after it is at [3, 4].
    const refused = username.admit("A\u{1F600}​ice", username.optionsForText(40));
    assert.equal(refused.outcome, OUTCOME_REFUSE);
    const [first, second] = refused.findings.items;
    assert.deepEqual(first.location, { kind: "exact", span: [1, 3] });
    assert.deepEqual(second.location, { kind: "exact", span: [3, 4] });
    assert.deepEqual([second.scalar, second.name], [0x200b, "ZERO WIDTH SPACE"]);
    assert.deepEqual(
      second.reasons.map((reason) => reason.id),
      ["invisibles@1", "paste-debris@1"],
    );
    assert.deepEqual(refused.findings.checks_not_run, ["normalization", "limits"]);
    const { explanation, nextStep } = tp.explain(second.reasons[0].id);
    assert.ok(explanation.length > 0 && nextStep.startsWith("Remove"));
    assert.equal(tp.explain("cr@2"), null);
    // Each finding in words, from the catalogue's phrases and what the refusal kept alone.
    const { rules, reasons } = tp.catalogue();
    const found = (id) => [...rules, ...reasons].find((entry) => entry.id === id).found;
    assert.deepEqual(refused.descriptions, [
      `${found("repertoire:emoji")} (U+1F600 GRINNING FACE)`,
      `${found("invisibles@1")} (U+200B ZERO WIDTH SPACE)`,
    ]);
    // A check, which has the input, quotes the text before each finding.
    const texts = (input) => username.check(input, username.optionsForText(40)).messages.map((message) => message.text);
    assert.deepEqual(texts("A\u{1F600}\u{200B}ice"), [
      `${found("repertoire:emoji")} (U+1F600 GRINNING FACE) after 'A'`,
      `${found("invisibles@1")} (U+200B ZERO WIDTH SPACE) after 'A\u{1F600}'`,
    ]);
    // The quoted text is cut between graphemes, never inside an emoji's two UTF-16 units.
    assert.equal(
      texts(`a${"\u{1F600}".repeat(5)}b\u{200B}`).at(-1),
      `${found("invisibles@1")} (U+200B ZERO WIDTH SPACE) after 'a${"\u{1F600}".repeat(5)}b'`,
    );
    const short = username.admit("ab", username.optionsForText(40));
    assert.deepEqual(short.descriptions, [`${found("limit:min")} (2 graphemes, at least 3)`]);
    // A cleaning's refusal describes itself as any refusal does.
    const cleaned = username.clean(REMOVE_ETX, "\u0003Jo\u{200B}hn", username.optionsForText(40));
    assert.deepEqual(cleaned.admission.descriptions, [`${found("invisibles@1")} (U+200B ZERO WIDTH SPACE)`]);
  } finally {
    username.dispose();
  }
  const catalogue = tp.catalogue();
  assert.deepEqual(
    catalogue.checks.map((check) => check.id),
    ["repairs", "rules", "normalization", "limits"],
  );
  assert.ok(catalogue.rules.every((rule) => rule.next_step.length > 0));
  for (const preset of catalogue.presets) {
    withPolicy({ edition: EDITION_ID, preset: preset.id }, (built) => {
      const settings = built.settings();
      assert.equal(preset.bom, settings.bom, preset.id);
      assert.deepEqual(preset.rules, settings.actions, preset.id);
    });
  }
});

test("too large to check names the resource, its maximum and the size", () => {
  const comment = tp.Policy.build({ edition: EDITION_ID, preset: "prose@1", limits: { utf16: { max: 4000 } } });
  try {
    const options = comment.optionsForText(4000);
    assert.equal(options.inputBytes, 8000);
    assert.throws(
      () => comment.admit("x".repeat(4001), options),
      (err) =>
        err.status === STATUS_INPUT_TOO_LARGE &&
        err.resource === "input" &&
        err.limit === 4000 &&
        err.actual === 4001 &&
        err.actualExact === true &&
        err.unit === "utf16_units",
    );
    assert.throws(
      () => comment.admit(new Uint8Array(8001), options),
      (err) => err.resource === "input" && err.limit === 8000 && err.actual === 8001 && err.unit === "bytes",
    );
    const tight = comment.optionsForInput(64);
    tight.storageBytes = 1;
    assert.throws(
      () => comment.admit("é".repeat(10), tight),
      (err) =>
        err.status === STATUS_STORAGE_CAPACITY && err.resource === "storage" && err.limit === 1 && err.actualExact === false,
    );
  } finally {
    comment.dispose();
  }
  const rejecting = tp.Policy.build({ edition: EDITION_ID, actions: { "direction-overrides@1": "reject" } });
  try {
    assert.equal(rejecting.optionsForInput(4096).outputBytes, 6144);
  } finally {
    rejecting.dispose();
  }
});

test("a cleaning admits the proposed text, with ranges in the caller's units", () => {
  const options = tp.Options.forMaxInput(1024);
  withPolicy({ edition: EDITION_ID, preset: "prose@1" }, (policy) => {
    // The field case: END OF TEXT pasted into a command line.
    const cleaned = policy.clean(REMOVE_ETX, "echo hi\u0003 && rm -rf foo\n", options);
    assert.equal(cleaned.outcome, CLEANING_COMPLETE);
    assert.equal(cleaned.admission.outcome, OUTCOME_PASS);
    assert.equal(cleaned.admission.text, "echo hi && rm -rf foo\n");
    assert.equal(cleaned.proposed, "echo hi && rm -rf foo\n");
    assert.deepEqual(cleaned.changes, [
      {
        may_stand_for_character: true,
        operations: [0],
        original: [7, 8],
        output: [7, 7],
        precision: "exact",
        removed: "\u0003",
        replacement: "",
        rules: [],
      },
    ]);
    assert.deepEqual(cleaned.history, {
      recipe: REMOVE_ETX,
      steps: [{ edits: [{ after: [7, 7], before: [7, 8], replacement: "" }], index: 0, operation: "remove=U+0003" }],
    });

    // A refused cleaning: the proposed text and the refusal located in it, no accepted text.
    const refused = policy.clean(REMOVE_ETX, "\u{1F600}\u0003b\u0007", options);
    assert.equal(refused.admission.outcome, OUTCOME_REFUSE);
    assert.equal(refused.admission.text, undefined);
    assert.equal(refused.proposed, "\u{1F600}b\u0007");
    assert.equal(refused.changes, null);
    assert.deepEqual(refused.admission.violations[0].location, { kind: "exact", span: [3, 4] });
    assert.deepEqual(refused.admission.findings.items[0].location.span, [3, 4]);
    assert.equal(refused.proposed.slice(3, 4), "\u0007");

    // Malformed input runs no operation and replaces nothing.
    const malformed = policy.clean(REMOVE_ETX, "\u{1F600}\uD800\u0003", options);
    assert.deepEqual(malformed, {
      outcome: CLEANING_INVALID_ENCODING,
      error: "unpaired_high_surrogate",
      ingress: { consumed_signature: null, encoding: "utf-16", offset_unit: "utf16_units" },
      location: { kind: "exact", span: [2, 3] },
    });
  });

  // UTF-16 code units of a string, bytes of bytes; the result in code units, the history in UTF-8 bytes.
  const text = "\u{1F600}a\u0003b";
  for (const [input, encoding, original] of [
    [text, undefined, [3, 4]],
    [new TextEncoder().encode(text), undefined, [5, 6]],
    [u16ArrayToNativeBytes(Array.from({ length: text.length }, (_, i) => text.charCodeAt(i))), "utf-16", [3, 4]],
  ]) {
    const result = tp.transform(REMOVE_ETX, input, options, { encoding });
    assert.equal(result.outcome, CLEANING_COMPLETE);
    assert.equal(result.admission, undefined);
    assert.equal(result.proposed, "\u{1F600}ab");
    assert.deepEqual([result.changes[0].original, result.changes[0].output], [original, [3, 3]]);
    assert.deepEqual(result.history.steps[0].edits[0].before, [5, 6]);
  }
  assert.equal(text.slice(3, 4), "\u0003");

  // A recipe that does not parse and one this module cannot run are different errors.
  assert.throws(
    () => tp.transform(`tx-experimental-1:${EDITION_ID}:remove=bogus`, "a", options),
    (err) => err.status === STATUS_POLICY_ERROR && err.message === "not a recipe: recipe does not parse at byte 26",
  );
  assert.throws(
    () => tp.transform("tx-experimental-1:u99:nfkc", "a", options),
    (err) => err.status === STATUS_UNSUPPORTED && err.requestedEdition === "u99",
  );
  assert.throws(() => tp.transform(42, "a", options), TypeError);
  assert.throws(() => tp.transform(REMOVE_ETX, "abc", tp.Options.forMaxInput(4)), tooLarge);
});

test("a refusal names its input's form and units, as a pass does", () => {
  const options = tp.Options.forMaxInput(1024);
  withPolicy({ ...PROSE_STRIP, actions: { "direction-overrides@1": "reject" } }, (policy) => {
    const text = "\u{FEFF}a\u{202E}b";
    const units = Array.from({ length: text.length }, (_, i) => text.charCodeAt(i));
    for (const [input, encoding, ingress, span] of [
      // A string is located in its code units, and its leading U+FEFF is text.
      [text, undefined, { consumed_signature: null, encoding: "utf-16", offset_unit: "utf16_units" }, [2, 3]],
      [new TextEncoder().encode(text), undefined, { consumed_signature: [0, 3], encoding: "utf-8", offset_unit: "bytes" }, [4, 7]],
      [
        new Uint8Array([0xff, 0xfe, 0x61, 0x00, 0x2e, 0x20, 0x62, 0x00]),
        "utf-16le",
        { consumed_signature: [0, 2], encoding: "utf-16le", offset_unit: "bytes" },
        [4, 6],
      ],
      [u16ArrayToNativeBytes(units), "utf-16", { consumed_signature: null, encoding: "utf-16", offset_unit: "utf16_units" }, [2, 3]],
    ]) {
      const refused = policy.admit(input, options, { encoding });
      assert.equal(refused.outcome, OUTCOME_REFUSE);
      assert.deepEqual([refused.ingress, refused.violations[0].location.span], [ingress, span], ingress.encoding);
      assert.deepEqual(refused.findings.ingress, ingress, ingress.encoding);
      assert.deepEqual(policy.check(input, options, { encoding }).ingress, ingress, ingress.encoding);
    }

    // A cleaning's admission is located in UTF-16 code units of the proposed text, and says so;
    // the cleaning's own `ingress` names the input it was given.
    const cleaned = policy.clean(REMOVE_ETX, "\u{1F600}\u0003\u{202E}", options);
    const proposedIngress = { consumed_signature: null, encoding: "utf-8", offset_unit: "utf16_units" };
    assert.deepEqual(cleaned.ingress, { consumed_signature: null, encoding: "utf-16", offset_unit: "utf16_units" });
    assert.equal(cleaned.admission.outcome, OUTCOME_REFUSE);
    assert.deepEqual([cleaned.admission.ingress, cleaned.admission.findings.ingress], [proposedIngress, proposedIngress]);
    assert.deepEqual(cleaned.admission.findings.items[0].location.span, [2, 3]);
    assert.equal(cleaned.proposed.slice(2, 3), "\u{202E}");
    assert.deepEqual(tp.transform(REMOVE_ETX, new Uint8Array([0x61, 0x03]), options).ingress, {
      consumed_signature: null,
      encoding: "utf-8",
      offset_unit: "bytes",
    });

    // Malformed input with a leading BOM consumes it unless #! immediately follows.
    const signedBad = new Uint8Array([0xef, 0xbb, 0xbf, 0x61, 0xff]);
    const signedShebangBad = new Uint8Array([
      0xef, 0xbb, 0xbf, 0x23, 0x21, 0x2f, 0x62, 0x69, 0x6e, 0x2f, 0x73, 0x68, 0x0a, 0xff,
    ]);
    const expectedPlainBom = { consumed_signature: [0, 3], encoding: "utf-8", offset_unit: "bytes" };
    const expectedShebangBom = { consumed_signature: null, encoding: "utf-8", offset_unit: "bytes" };
    assert.deepEqual(policy.admit(signedBad, options).ingress, expectedPlainBom);
    assert.deepEqual(policy.clean(REMOVE_ETX, signedBad, options).ingress, expectedPlainBom);
    assert.deepEqual(policy.admit(signedShebangBad, options).ingress, expectedShebangBom);
    assert.deepEqual(policy.clean(REMOVE_ETX, signedShebangBad, options).ingress, expectedShebangBom);
  });
});

/**
 * The bound API of the real module with its exports changed by `change`, which gets a copy of
 * them and returns the exports the binding sees.
 */
async function loadWithExports(change) {
  const compiled = new WebAssembly.Module(await readFile(WASM_URL));
  const instantiate = WebAssembly.instantiate;
  WebAssembly.instantiate = async (...args) => ({ exports: change({ ...(await instantiate(...args)).exports }) });
  try {
    return await loadTextPolicy(compiled);
  } finally {
    WebAssembly.instantiate = instantiate;
  }
}

test("without the experimental tier, admission works and the experimental calls throw without calling the module", async () => {
  const experimental = (name) =>
    /^tp_(admission_finding|admission_checks|inspect|review|transform|clean|check_|scalar_name|admit_many)/.test(name);
  // Every experimental export left in place throws if the binding calls it.
  const trapped = (exports) => {
    for (const name of Object.keys(exports).filter(experimental)) {
      exports[name] = () => {
        throw new Error(`the binding called ${name}`);
      };
    }
    return exports;
  };
  const variants = {
    // The tier is absent: tp_experimental_api(7) is NULL and no experimental name is exported.
    "no tier": (exports) => {
      for (const name of Object.keys(exports).filter(experimental)) {
        delete exports[name];
      }
      return { ...exports, tp_experimental_api: () => 0 };
    },
    // The module claims the tier but lacks a call the binding makes.
    "a call missing": (exports) => {
      delete exports.tp_admission_finding_describe;
      return trapped(exports);
    },
  };
  const caps = tp.Options.forMaxInput(1024);
  for (const [variant, change] of Object.entries(variants)) {
    const lacking = await loadWithExports(change);
    const policy = lacking.Policy.build({ ...NO_RULES, actions: { "direction-overrides@1": "reject" } });
    try {
      const passed = policy.admit("Alice", caps);
      assert.deepEqual([passed.outcome, passed.text], [OUTCOME_PASS, "Alice"], variant);
      const refused = policy.admit("a\u{202E}b", caps);
      assert.equal(refused.outcome, OUTCOME_REFUSE, variant);
      assert.deepEqual(refused.violations[0].location, { kind: "exact", span: [1, 2] }, variant);
      assert.deepEqual(refused.ingress, { consumed_signature: null, encoding: "utf-16", offset_unit: "utf16_units" }, variant);
      assert.deepEqual([refused.findings, refused.descriptions], [null, null], variant);
      for (const call of [
        () => lacking.inspect(EDITION_ID, "a", caps),
        () => lacking.review(EDITION_ID, "a", caps),
        () => lacking.transform(REMOVE_ETX, "a", caps),
        () => lacking.scalarLabels(EDITION_ID, "a"),
        () => policy.clean(REMOVE_ETX, "a", caps),
        () => policy.check("a", caps),
        () => policy.admitMany(["a"], caps),
      ]) {
        assert.throws(call, unsupported(NO_TIER), `${variant}: ${call}`);
      }
    } finally {
      policy.dispose();
    }
  }
});

/** What `admit` gives `value` under `policy`: its result, or the TextPolicyError it throws. */
function admittedAlone(policy, value, options, args) {
  try {
    return policy.admit(value, options, args);
  } catch (error) {
    if (!(error instanceof TextPolicyError)) throw error;
    return error;
  }
}

/** Assert that `policy.admitMany(values, ...)` gives each value what `admit` gives it alone. */
function assertEachAsAlone(policy, values, options, args = {}) {
  const batch = policy.admitMany(values, options, args);
  assert.equal(batch.length, values.length);
  values.forEach((value, index) => {
    const alone = admittedAlone(policy, value, options, args);
    const result = batch[index];
    if (alone instanceof TextPolicyError) {
      assert.ok(result instanceof TextPolicyError, `value ${index}`);
      assert.deepEqual([result.message, { ...result }], [alone.message, { ...alone }], `value ${index}`);
    } else {
      assert.deepEqual(asRecord(result), asRecord(alone), `value ${index}`);
    }
  });
  return batch;
}

test("admitMany gives each value what admit gives it alone", () => {
  const texts = ["Alice", "  Jo\u200bhn\u00a0Smith  ", "Jose\u0301", "Ali\u202ece", "", "a\r\nb", "p\u0430ypal"];
  const utf8 = new TextEncoder();
  const values = [
    ...texts,
    ...texts.map((text) => utf8.encode(text)),
    new Uint8Array([0x61, 0xff, 0x62]),
    "a\uD800b",
    new Uint8Array(0),
    utf8.encode("bytes").buffer,
    u16ArrayToNativeBytes([0x48, 0xe4]),
    "x".repeat(41),
  ];
  const outputCapped = new tp.Options({ inputBytes: 4096, outputBytes: 12, storageBytes: 1 << 20 });
  for (const settings of [LABEL_ANY, PROSE_STRIP, { ...LABEL_ANY, limits: { graphemes: { min: 1, max: 20 } } }]) {
    withPolicy(settings, (policy) => {
      for (const options of [policy.optionsForText(40), outputCapped]) {
        for (const diagnostic of [false, true]) {
          const batch = assertEachAsAlone(policy, values, options, { diagnostic });
          const kinds = new Set(batch.map((result) => (result instanceof TextPolicyError ? "error" : result.outcome)));
          assert.deepEqual([...kinds].sort(), ["error", OUTCOME_PASS, OUTCOME_REFUSE].sort());
        }
      }
    });
  }
  // A pass with and without repairs, a refusal at every stage and a value over the cap.
  withPolicy({ edition: EDITION_ID, preset: "prose@1", limits: { graphemes: { max: 12 } } }, (policy) => {
    const batch = assertEachAsAlone(
      policy,
      ["Hyv\u00e4\u00e4 p\u00e4iv\u00e4\u00e4", "a\r\nb", "a \u0301", "a\u202eb", "kolmetoista merkki\u00e4", new Uint8Array([0x61, 0xff]), "x".repeat(41)],
      policy.optionsForText(40),
    );
    assert.deepEqual(
      batch.map((result) => result.at?.stage ?? null),
      [null, null, "repair", "candidate", "output", "ingress", null],
    );
    assert.deepEqual([batch[0].repairs.length, batch[1].repairs.length], [0, 1]);
    assert.ok(batch[6] instanceof TextPolicyError && batch[6].status === STATUS_INPUT_TOO_LARGE);
  });
  // One encoding for every bytes value, and a string refused as admit refuses it.
  withPolicy(PROSE_STRIP, (policy) => {
    const values = [new Uint8Array([0x4f, 0, 0x6b, 0]), new Uint8Array([0x61, 0, 0x62]), "a string"];
    const batch = assertEachAsAlone(policy, values, policy.optionsForInput(256), { encoding: "utf-16le" });
    assert.deepEqual(
      batch.map((result) => (result instanceof TextPolicyError ? result.status : result.outcome)),
      [OUTCOME_PASS, OUTCOME_REFUSE, STATUS_INVALID_ARGUMENT],
    );
  });
});

test("admitMany throws for what the call itself gets wrong before it admits any value", async () => {
  const trapped = await loadWithExports((exports) => ({
    ...exports,
    tp_admit_many: () => {
      throw new Error("the binding admitted values of a call it should have refused");
    },
  }));
  const policy = trapped.Policy.build(PROSE_STRIP);
  const caps = trapped.Options.forMaxInput(64);
  try {
    assert.deepEqual(policy.admitMany([], caps), []);
    for (const [call, thrown] of [
      [() => policy.admitMany("abc", caps), TypeError],
      [() => policy.admitMany(new Uint8Array(3), caps), TypeError],
      [() => policy.admitMany(["ok", 3], caps), TypeError],
      [() => policy.admitMany(["ok"], { inputBytes: 64 }), TypeError],
      [() => policy.admitMany(["ok"], caps, { other: 1 }), TypeError],
      [() => policy.admitMany(["ok"], caps, { encoding: "latin-1" }), TextPolicyError],
    ]) {
      assert.throws(call, thrown, String(call));
    }
    // A value the binding refuses before the module reads it needs no call.
    const [tooLong] = policy.admitMany(["x".repeat(33)], caps);
    assert.ok(tooLong instanceof TextPolicyError && tooLong.status === STATUS_INPUT_TOO_LARGE);
  } finally {
    policy.dispose();
  }
  assert.throws(() => policy.admitMany(["ok"], caps), (err) => err.status === STATUS_INVALID_ARGUMENT);
});

test("a long parse diagnostic arrives whole", () => {
  // A pin with a valid checksum, the first 16 hex digits of the SHA-256 of what precedes it,
  // naming a rule this module does not know: the diagnostic quotes the ID.
  const id = `${"x".repeat(3000)}@1`;
  const body = `tp1:${EDITION_ID}:any:${id}=reject`;
  const pinned = `${body}:${createHash("sha256").update(body).digest("hex").slice(0, 16)}`;
  const start = body.indexOf(id);
  assert.throws(
    () => tp.Policy.parse(pinned),
    (err) =>
      err.status === STATUS_POLICY_ERROR &&
      err.kindName === "POLICY_ERROR_UNKNOWN_ID" &&
      err.message === `unknown preset, rule or pack ID: ${id} (bytes ${start}..${start + id.length})`,
  );
});

test("repertoire scalar spans and arabic-script round-trip", () => {
  const mixed = tp.Policy.build({
    edition: EDITION_ID,
    preset: "prose@1",
    repertoire: ["u2212", "latin-text@1", "u00b2..u00b3"],
  });
  try {
    assert.ok(mixed.policyString().includes(":latin-text@1+u00b2..u00b3+u2212:"));
    assert.deepEqual(mixed.settings().repertoire, ["latin-text@1", "u00b2..u00b3", "u2212"]);
    assert.equal(mixed.admit("\u22121 x\u00b2", mixed.optionsForText(64)).outcome, OUTCOME_PASS);
  } finally {
    mixed.dispose();
  }
  const bare = tp.Policy.build({ edition: EDITION_ID, repertoire: ["u2212"] });
  try {
    assert.deepEqual(bare.settings().repertoire, ["u2212"]);
    assert.equal(bare.admit("\u2212", bare.optionsForText(16)).outcome, OUTCOME_PASS);
    assert.equal(bare.admit("a", bare.optionsForText(16)).outcome, OUTCOME_REFUSE);
  } finally {
    bare.dispose();
  }
  const arab = tp.Policy.build({ edition: EDITION_ID, preset: "prose@1", repertoire: ["arabic-script@1"] });
  try {
    assert.equal(arab.admit("\u0645\u064e\u0631\u0652\u062d\u064e\u0628\u064b\u0627", arab.optionsForText(64)).outcome, OUTCOME_PASS);
  } finally {
    arab.dispose();
  }
  assert.throws(
    () => tp.Policy.parse("tp1:u18.0r1:latin-text@1+u0009:acd217e85e1c8ab5"),
    (err) => err.status === STATUS_POLICY_ERROR && err.kind === tp.POLICY_ERROR_INVALID_REPERTOIRE_SCALAR && !err.isUnavailable(),
  );
});

test("admission-only WASM build via text-policy/admit", async () => {
  const fullBinding = await import("./text-policy.mjs");
  const admitBinding = await import("./text-policy-admit.mjs");
  assert.deepEqual(Object.keys(admitBinding).sort(), Object.keys(fullBinding).sort());
  const admitWasmUrl = SIMD_RUN ? SIMD_ADMIT_WASM_URL : BASELINE_ADMIT_WASM_URL;
  const admit = await admitBinding.loadTextPolicy(await readFile(admitWasmUrl));
  assert.equal(admit.wasm.exports.tp_experimental_api(7), 0);
  assert.deepEqual(admit.editions(), [{ id: EDITION_ID, digest: EDITION_DIGEST }]);

  const caps = admit.Options.forMaxInput(1024);
  const allPacks = admit.Policy.build({
    edition: EDITION_ID,
    preset: "prose@1",
    repertoire: [
      "arabic-script@1",
      "latin-text@1",
      "greek-text@1",
      "cyrillic-text@1",
      "east-asian-text@1",
    ],
  });
  try {
    const pinned = allPacks.policyString();
    const parsed = admit.Policy.parse(pinned);
    try {
      assert.equal(parsed.policyString(), pinned);
      // Verify all five packs work.
      const ok = parsed.admit("Cafe \u03B1 \u0430 \u6F22 \u0645\u064E\u0631\u0652\u062D\u064E\u0628\u064B\u0627", caps);
      assert.equal(ok.outcome, OUTCOME_PASS);
      assert.equal(ok.text, "Cafe \u03B1 \u0430 \u6F22 \u0645\u064E\u0631\u0652\u062D\u064E\u0628\u064B\u0627");
      // Verify arabic-script refuses Arabic presentation forms identically to the full build.
      const arabOnly = admit.Policy.build({ edition: EDITION_ID, preset: "prose@1", repertoire: ["arabic-script@1"] });
      try {
        const pres = arabOnly.admit("\u{FEE0}", caps);
        const fullPres = withPolicy(
          { edition: EDITION_ID, preset: "prose@1", repertoire: ["arabic-script@1"] },
          (p) => p.admit("\u{FEE0}", tp.Options.forMaxInput(1024)),
        );
        assert.equal(pres.outcome, OUTCOME_REFUSE);
        assert.equal(pres.violations[0].reason.rule, undefined);
        assert.equal(pres.violations[0].reason.kind, "repertoire");
        assert.equal(pres.violations[0].reason.match.kind, "outside_repertoire");
        assert.equal(pres.violations[0].reason.match.scalar, 0xfee0);
        assert.equal(pres.violations[0].reason.match.name, "U+FEE0");
        assert.deepEqual(pres.violations[0].location, fullPres.violations[0].location);
        assert.equal(fullPres.violations[0].reason.match.name, "ARABIC LETTER LAM MEDIAL FORM");
        assert.equal(pres.findings, null);
        assert.equal(pres.descriptions, null);
      } finally {
        arabOnly.dispose();
      }
      // Verify IVD sequence handling matches the full build (east-asian-text refuses IVS as unsupported_spelling).
      const ivdPacks = parsed.admit("\u{845B}\u{E0100}", caps);
      const fullIvdPacks = withPolicy(
        {
          edition: EDITION_ID,
          preset: "prose@1",
          repertoire: [
            "arabic-script@1",
            "latin-text@1",
            "greek-text@1",
            "cyrillic-text@1",
            "east-asian-text@1",
          ],
        },
        (p) => p.admit("\u{845B}\u{E0100}", tp.Options.forMaxInput(1024)),
      );
      assert.equal(ivdPacks.outcome, fullIvdPacks.outcome);
      assert.deepEqual(asRecord(ivdPacks.violations), asRecord(fullIvdPacks.violations));
      assert.equal(ivdPacks.findings, null);
      assert.equal(ivdPacks.descriptions, null);
      // Verify refusal keeps findings and descriptions null.
      const refused = parsed.admit("a\u{202E}b", caps);
      assert.equal(refused.outcome, OUTCOME_REFUSE);
      assert.equal(refused.findings, null);
      assert.equal(refused.descriptions, null);
      assert.equal(refused.violations[0].reason.rule, "direction-overrides@1");
      assert.deepEqual(refused.violations[0].location, { kind: "exact", span: [1, 2] });
      // Every non-admission surface throws STATUS_UNSUPPORTED.
      for (const call of [
        () => admit.inspect(EDITION_ID, "a", caps),
        () => admit.review(EDITION_ID, "a", caps),
        () => admit.transform(REMOVE_ETX, "a", caps),
        () => admit.scalarLabels(EDITION_ID, "a"),
        () => admit.catalogue(),
        () => admit.explain("direction-overrides"),
        () => parsed.clean(REMOVE_ETX, "a", caps),
        () => parsed.check("a", caps),
        () => parsed.admitMany(["a"], caps),
        () => admit.standardSchema(pinned, { maxInput: 16 }),
      ]) {
        assert.throws(call, (err) => err instanceof TextPolicyError && err.status === STATUS_UNSUPPORTED);
      }
    } finally {
      parsed.dispose();
    }
  } finally {
    allPacks.dispose();
  }

  // Verify explicit scalar-range additions match the full build byte-for-byte.
  for (const [spec, text, expectedOutcome] of [
    [
      { edition: EDITION_ID, preset: "prose@1", repertoire: ["latin-text@1", "u0660..u0669"] },
      "id \u0661\u0662\u0663",
      OUTCOME_PASS,
    ],
    [
      { edition: EDITION_ID, repertoire: ["u0041..u005a"] },
      "AZ",
      OUTCOME_PASS,
    ],
    [
      { edition: EDITION_ID, preset: "prose@1", repertoire: ["latin-text@1", "u1f600"] },
      "hi \u{1F600}",
      OUTCOME_PASS,
    ],
  ]) {
    const admitPolicy = admit.Policy.build(spec);
    try {
      const result = admitPolicy.admit(text, caps);
      assert.equal(result.outcome, expectedOutcome);
      const fullResult = withPolicy(spec, (p) => {
        assert.equal(admitPolicy.policyString(), p.policyString());
        return p.admit(text, tp.Options.forMaxInput(1024));
      });
      assert.deepEqual(asRecord(result), asRecord(fullResult));
    } finally {
      admitPolicy.dispose();
    }
  }

  // Ineligible scalar reports POLICY_ERROR_INVALID_REPERTOIRE_SCALAR on text-policy/admit too.
  assert.throws(
    () => admit.Policy.parse("tp1:u18.0r1:latin-text@1+u0009:acd217e85e1c8ab5"),
    (err) =>
      err.status === STATUS_POLICY_ERROR &&
      err.kind === admitBinding.POLICY_ERROR_INVALID_REPERTOIRE_SCALAR &&
      !err.isUnavailable(),
  );

  // Verify emoji and IVD support under `any` repertoire match the full build byte-for-byte.
  const anyPolicy = admit.Policy.build({ edition: EDITION_ID, preset: "prose@1", repertoire: "any" });
  try {
    const emoji = anyPolicy.admit("hi \u{1F600}", caps);
    assert.equal(emoji.outcome, OUTCOME_PASS);
    assert.equal(emoji.text, "hi \u{1F600}");
    const full = withPolicy({ edition: EDITION_ID, preset: "prose@1", repertoire: "any" }, (p) =>
      p.admit("hi \u{1F600}", tp.Options.forMaxInput(1024)),
    );
    assert.deepEqual(asRecord(emoji), asRecord(full));
    const ivdAny = anyPolicy.admit("\u{845B}\u{E0100}", caps);
    const fullIvdAny = withPolicy({ edition: EDITION_ID, preset: "prose@1", repertoire: "any" }, (p) =>
      p.admit("\u{845B}\u{E0100}", tp.Options.forMaxInput(1024)),
    );
    assert.equal(ivdAny.outcome, OUTCOME_PASS);
    assert.deepEqual(asRecord(ivdAny), asRecord(fullIvdAny));
  } finally {
    anyPolicy.dispose();
  }
});

/** A deterministic mix of what the span classifier meets: ASCII runs of every length around its 16- and 32-byte steps, controls, format characters, multi-byte text and malformed UTF-8. */
function agreementInputs() {
  const encoder = new TextEncoder();
  const cases = [];
  const run = (length) => "The quick brown fox, 12345; {a: [1, 2]} // ok\n".repeat(8).slice(0, length);
  const odd = ["\u0003", "\u200B", "\u202E", "\u00A0", "\u00E9", "\u4E2D", "\u{1F600}", "\uFEFF", "\t", "\r\n", "\u0000", "\u007F", "\u2028"];
  for (let length = 0; length <= 130; length += 1) {
    cases.push(run(length));
    odd.forEach((char, k) => {
      const at = (length * 7 + k * 5) % (length + 1);
      cases.push(run(length).slice(0, at) + char + run(length).slice(at));
    });
  }
  cases.push("Hyv\u00E4\u00E4 p\u00E4iv\u00E4\u00E4! ".repeat(40), "\u0645\u0631\u062D\u0628\u0627 \u4E2D\u6587 \u0928\u092E\u0938\u094D\u0924\u0947 ".repeat(30));
  const inputs = cases.map((text) => ["string", text]);
  for (const text of cases.slice(0, 400)) inputs.push(["bytes", encoder.encode(text)]);
  for (const bad of [[0x61, 0xff, 0x62], [0xed, 0xa0, 0x80], [0xe2, 0x82], [0xf0, 0x9f, 0x98]]) {
    for (const prefix of [0, 15, 16, 17, 31, 32, 33, 64]) inputs.push(["bytes", Uint8Array.from([...encoder.encode("a".repeat(prefix)), ...bad])]);
  }
  return inputs;
}

/** What the calls make of `input` as plain data, so two engines' answers compare as JSON. */
function answersFor(engine, input) {
  const options = engine.Options.forMaxInput(4096);
  const record = (call) => {
    try {
      return asRecord(call());
    } catch (err) {
      if (err instanceof TextPolicyError) return { error: err.status };
      throw err;
    }
  };
  const answers = {};
  for (const preset of ["prose@1", "label@1", "source@1"]) {
    const policy = engine.Policy.build({ edition: EDITION_ID, preset, repertoire: "any" });
    try {
      answers[preset] = record(() => policy.admit(input, options));
    } finally {
      policy.dispose();
    }
  }
  answers.review = record(() => engine.review(EDITION_ID, input, options, { medium: "string" }));
  answers.inspect = record(() => engine.inspect(EDITION_ID, input, options, {}));
  return answers;
}

test("the baseline and SIMD modules give the same answers on every input", async () => {
  const baseline = await loadTextPolicy(await readFile(BASELINE_WASM_URL));
  const simd = await loadTextPolicy(await readFile(SIMD_WASM_URL));
  const inputs = agreementInputs();
  assert.ok(inputs.length > 2000);
  const differing = [];
  for (const [kind, input] of inputs) {
    const a = JSON.stringify(answersFor(baseline, input));
    const b = JSON.stringify(answersFor(simd, input));
    if (a !== b) differing.push(`${kind} ${JSON.stringify(typeof input === "string" ? input.slice(0, 40) : [...input.slice(0, 20)])}`);
  }
  assert.deepEqual(differing, []);

  const admitEntry = await import("./text-policy-admit.mjs");
  const admitBaseline = await admitEntry.loadTextPolicy(await readFile(BASELINE_ADMIT_WASM_URL));
  const admitSimd = await admitEntry.loadTextPolicy(await readFile(SIMD_ADMIT_WASM_URL));
  const admitInputs = inputs.filter((_, at) => at % 5 === 0);
  const admitOf = (engine, input) => {
    const policy = engine.Policy.build({ edition: EDITION_ID, preset: "prose@1", repertoire: ["latin-text@1", "east-asian-text@1"] });
    try {
      return JSON.stringify(asRecord(policy.admit(input, engine.Options.forMaxInput(4096))));
    } catch (err) {
      if (err instanceof TextPolicyError) return `error ${err.status}`;
      throw err;
    } finally {
      policy.dispose();
    }
  };
  for (const [, input] of admitInputs) assert.equal(admitOf(admitSimd, input), admitOf(admitBaseline, input));
});

test("loading with no source picks the SIMD module where the engine validates SIMD, and the baseline module where it does not", async () => {
  // A package directory: the binding beside both builds of each module, the probe module its
  // shared source gives, and nothing else, as the release package lays them out.
  const dir = await mkdtemp(join(tmpdir(), "text-policy-simd-"));
  const nativeValidate = WebAssembly.validate;
  try {
    const here = (name) => new URL(name, import.meta.url);
    await copyFile(here("text-policy.mjs"), join(dir, "text-policy.mjs"));
    await copyFile(here("text-policy-admit.mjs"), join(dir, "text-policy-admit.mjs"));
    await copyFile(SIMD_PROBE_URL, join(dir, "wasm-simd.mjs"));
    const modules = {
      "text_policy_ffi.wasm": BASELINE_WASM_URL,
      "text_policy_ffi_simd.wasm": SIMD_WASM_URL,
      "text_policy_ffi_admit.wasm": BASELINE_ADMIT_WASM_URL,
      "text_policy_ffi_admit_simd.wasm": SIMD_ADMIT_WASM_URL,
    };
    const install = async (...names) => {
      for (const name of Object.keys(modules)) await rm(join(dir, name), { force: true });
      for (const name of names) await copyFile(modules[name], join(dir, name));
    };
    const full = await import(pathToFileURL(join(dir, "text-policy.mjs")).href);
    const admit = await import(pathToFileURL(join(dir, "text-policy-admit.mjs")).href);
    const probes = [];
    const stubValidate = (answer) => {
      WebAssembly.validate = (bytes) => {
        probes.push(new Uint8Array(bytes));
        return answer;
      };
    };
    const decide = async (entry, options) => (await entry.loadTextPolicy(undefined, options)).wasm.simd;

    // Only the module the engine can run is installed, so loading the other one would fail.
    await install("text_policy_ffi_simd.wasm", "text_policy_ffi_admit_simd.wasm");
    assert.equal(await decide(full), true);
    assert.equal(await decide(admit), true);
    await install("text_policy_ffi.wasm", "text_policy_ffi_admit.wasm");
    await assert.rejects(decide(full), (err) => err.code === "ENOENT");
    stubValidate(false);
    try {
      assert.equal(await decide(full), false);
      assert.equal(await decide(admit), false);
    } finally {
      WebAssembly.validate = nativeValidate;
    }
    assert.equal(probes.length, 2);
    for (const probe of probes) {
      assert.deepEqual([...probe.slice(0, 4)], [0, 0x61, 0x73, 0x6d]);
      assert.ok(probe.includes(0xfd), "the probe holds a SIMD instruction");
      assert.equal(nativeValidate(probe), true, "the probe is a valid module on an engine with SIMD");
    }

    // The baseline module loaded this way works, and `simd: false` picks it where SIMD is supported.
    await install("text_policy_ffi.wasm", "text_policy_ffi_admit.wasm");
    stubValidate(false);
    try {
      const loaded = await full.loadTextPolicy();
      assert.equal(loaded.editions()[0].id, EDITION_ID);
    } finally {
      WebAssembly.validate = nativeValidate;
    }
    await assert.rejects(full.loadTextPolicy(undefined, { simd: "no" }), TypeError);
    await assert.rejects(full.loadTextPolicy(undefined, { simdd: false }), /has no member "simdd"; its members are simd/);
    await assert.rejects(admit.loadTextPolicy(undefined, { simdd: false }), /its members are simd/);
    assert.equal(await decide(full, { simd: false }), false);
    assert.equal(await decide(admit, { simd: false }), false);
    // An engine that supports SIMD never loads the baseline module when it holds the SIMD one.
    await install("text_policy_ffi.wasm", "text_policy_ffi_simd.wasm");
    assert.equal(await decide(full), true);
  } finally {
    WebAssembly.validate = nativeValidate;
    await rm(dir, { recursive: true, force: true });
  }
});

test("explain distinguishes all seven colliding rule and review IDs", () => {
  for (const name of [
    "emoji",
    "excessive-marks",
    "line-end-whitespace",
    "outer-whitespace",
    "private-use",
    "repeated-spaces",
    "unassigned",
  ]) {
    const rule = tp.explain(name);
    const review = tp.explain(`review:${name}`);
    assert.notDeepEqual(rule, review, name);
    assert.equal(tp.explain(name), null);
  }
  assert.ok(tp.explain("repertoire:outside_repertoire"));
});

const FIELD_TABLE_URL = new URL("examples/integrations/fields/", REPO_ROOT);

/** `ID LINE:COLUMN START-END`, or `ID` for the whole field, as the shared table writes them. */
function violationSummary(violation) {
  return violation.line === null
    ? violation.id
    : `${violation.id} ${violation.line}:${violation.column} ${violation.bytes[0]}-${violation.bytes[1]}`;
}

test("a field schema runs the shared field table every adapter runs", async () => {
  const { fields } = JSON.parse(await readFile(new URL("fields.json", FIELD_TABLE_URL), "utf8"));
  const cases = JSON.parse(await readFile(new URL("cases.json", FIELD_TABLE_URL), "utf8"));
  let checked = 0;
  for (const field of fields.filter((entry) => entry.pinned !== undefined)) {
    // The table's caps count code points: two UTF-16 units at most each.
    const schema = tp.standardSchema(field.pinned, { maxInput: 2 * field.max_input });
    try {
      for (const entry of cases.filter((item) => item.field === field.name)) {
        const label = `${field.name}/${entry.case}`;
        const value = typeof entry.input === "string" ? entry.input : entry.input.repeat.repeat(entry.input.times);
        const result = schema["~standard"].validate(value);
        if (entry.outcome === "pass") {
          assert.deepEqual(result, { value: entry.text }, label);
          if (field.name === "password") assert.equal(entry.text, value, `${label}: a password is never changed`);
        } else {
          assert.deepEqual(result.issues.map((issue) => violationSummary(issue.violation)), entry.violations, label);
          assert.deepEqual(result.issues.map((issue) => issue.message), result.issues.map((issue) => formatViolation(issue.violation)), label);
        }
        checked += 1;
      }
    } finally {
      schema.dispose();
    }
  }
  assert.ok(checked > 300, `only ${checked} cases ran`);
});

test("a field schema is a Standard Schema whose refusals read as every adapter writes them", async () => {
  const { fields } = JSON.parse(await readFile(new URL("fields.json", FIELD_TABLE_URL), "utf8"));
  const pinned = fields.find((field) => field.name === "display_name").pinned;
  const schema = tp.standardSchema(pinned, { maxInput: 256 });
  try {
    const standard = schema["~standard"];
    assert.equal(standard.version, 1);
    assert.equal(standard.vendor, "text-policy");
    assert.deepEqual(standard.validate("  Ada\u{A0}Lovelace "), { value: "Ada Lovelace" });
    const refused = standard.validate("Ad\u{E4}\nAl\u{202E}ice");
    assert.deepEqual(refused.issues.map((issue) => issue.message), [
      "1:4 (bytes 4-5): contains a line break (U+000A LINE FEED (LF)) after 'Ad\u{E4}' [line-breaks@1]",
      "2:3 (bytes 7-10): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'Al' on line 2 [direction-overrides@1]",
    ]);
    assert.deepEqual(refused.issues[1].violation.span, [6, 7]);
    // A code point above U+FFFF is two UTF-16 units, one column and four bytes.
    const emoji = standard.validate("\u{1F600}\u{202E}");
    assert.deepEqual([emoji.issues[0].violation.column, emoji.issues[0].violation.bytes, emoji.issues[0].violation.span], [2, [4, 7], [2, 3]]);
    assert.deepEqual(standard.validate("").issues.map((issue) => issue.message), [
      "is shorter than this field requires (0 graphemes, at least 1) [limit:min]",
    ]);
    assert.deepEqual(standard.validate(7), { issues: [{ message: "is 7, not a string [type]" }] });
    const small = tp.standardSchema(pinned, { maxInput: 4 });
    assert.deepEqual(small["~standard"].validate("Ada Lovelace").issues.map((issue) => issue.message), [
      "is too long to check (more than 4 UTF-16 units) [input-too-large]",
    ]);
    small.dispose();
    assert.throws(() => tp.standardSchema("label:any", { maxInput: 16 }), TextPolicyError);
    assert.throws(() => tp.standardSchema(pinned, { maxInput: 16, max: 1 }), TypeError);

    // The glue for libraries that take no Standard Schema inside an object: what each adds.
    const added = [];
    assert.equal(zodTransform(schema)(" Ada ", { addIssue: (issue) => added.push(issue) }), "Ada");
    zodTransform(schema)("A\u{202E}", { addIssue: (issue) => added.push(issue) });
    assert.deepEqual(added.map((issue) => [issue.code, issue.message, issue.params.violation.id]), [
      ["custom", "1:2 (bytes 1-4): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'A' [direction-overrides@1]", "direction-overrides@1"],
    ]);
    const NEVER = Symbol("never");
    const valibot = valibotTransform(schema);
    const messages = [];
    assert.equal(valibot({ dataset: { value: " Ada " }, addIssue: (info) => messages.push(info.message), NEVER }), "Ada");
    assert.equal(valibot({ dataset: { value: "" }, addIssue: (info) => messages.push(info.message), NEVER }), NEVER);
    assert.deepEqual(messages, ["is shorter than this field requires (0 graphemes, at least 1) [limit:min]"]);

    // The browser helper on a stand-in element: the first violation's words, cleared once fixed.
    const listeners = new Set();
    const element = {
      value: "Al\u{202E}",
      validity: null,
      setCustomValidity(message) { this.validity = message; },
      addEventListener(type, listener) { assert.equal(type, "input"); listeners.add(listener); },
      removeEventListener(type, listener) { listeners.delete(listener); },
    };
    const stop = bindInputValidity(element, schema);
    assert.equal(element.validity, "The text contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'Al'.");
    element.value = " Al ";
    for (const listener of listeners) listener();
    assert.equal(element.validity, "");
    stop();
    assert.equal(listeners.size, 0);
  } finally {
    schema.dispose();
  }
});
