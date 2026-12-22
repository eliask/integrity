import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import {
  INSPECTION_COMPLETE,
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
  loadTextPolicy,
} from "./text-policy.mjs";

const REPO_ROOT = new URL("../../../", import.meta.url);
const WASM_URL = new URL("target/wasm32-unknown-unknown/release/text_policy_ffi.wasm", REPO_ROOT);
const VECTORS_URL = new URL("text-policy/spec/vectors/semantic-core-1.json", REPO_ROOT);
const POLICY_STRING_VECTORS_URL = new URL("text-policy/spec/vectors/vectors.json", REPO_ROOT);

const EDITION_ID = "u18.0.0-e18.0-cldr49-r1";
const EDITION_DIGEST = "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded";

const PROSE_STRIP = { edition: EDITION_ID, preset: "prose@1", repertoire: "any", bom: "strip" };
const LABEL_ANY = { edition: EDITION_ID, preset: "label@1", repertoire: "any" };
const NO_RULES = { edition: EDITION_ID, repertoire: "any" };
/** Working storage the default options allow per input byte, above a fixed 64 KiB. */
const STORAGE_PER_INPUT_BYTE = 72;

const tp = await loadTextPolicy(await readFile(WASM_URL));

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

function acceptedRecord({ counts, ingress, repairs }) {
  return { counts, ingress, repairs };
}

function refusalRecord({ at, counts, diagnostic, violations }) {
  return diagnostic === null ? { at, counts, violations } : { at, counts, diagnostic, violations };
}

const tooLarge = (err) => err instanceof TextPolicyError && err.status === STATUS_INPUT_TOO_LARGE;

test("ABI metadata, editions, default options and wasm alloc(0)", async () => {
  assert.equal(tp.abiVersion, 3);

  // Also verify loadTextPolicy() default path and WebAssembly.Module instantiation.
  const tpDefault = await loadTextPolicy();
  assert.equal(tpDefault.abiVersion, 3);
  const compiled = new WebAssembly.Module(await readFile(WASM_URL));
  const tpFromModule = await loadTextPolicy(compiled);
  assert.equal(tpFromModule.abiVersion, 3);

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
  const actions = { "bidi-controls@1": "reject", "space-variants@1": "reject" };
  const options = tp.Options.forMaxInput(1024);
  const text = "a\u{A0}b\u{A0}c\u{202E}d";
  const [refused, plain] = withPolicy({ ...NO_RULES, actions }, (policy) => [
    policy.admit(text, options, { diagnostic: true }),
    policy.admit(text, options),
  ]);
  assert.equal(refused.outcome, OUTCOME_REFUSE);
  assert.deepEqual(refused.at, { stage: "candidate" });
  const nbsp = ["space-variants@1", 0xa0, "NO-BREAK SPACE", ["White_Space"]];
  const rlo = ["bidi-controls@1", 0x202e, "RIGHT-TO-LEFT OVERRIDE", ["Cf", "Bidi_Control", "Default_Ignorable_Code_Point"]];
  // A JS string passes as UTF-16: each of these characters takes one code unit.
  assert.deepEqual(refused.violations, {
    items: [
      ruleViolation(nbsp[0], [1, 2], ...nbsp.slice(1)),
      ruleViolation(nbsp[0], [3, 4], ...nbsp.slice(1)),
      ruleViolation(rlo[0], [5, 6], ...rlo.slice(1)),
    ],
    total: 3,
    truncated: false,
  });
  assert.deepEqual(refused.counts, [
    { count: 1, subject: { kind: "rule", rule: "bidi-controls@1" } },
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
  assert.ok(!result.features.some((f) => f.feature.startsWith("rule/")));
  const fromBytes = tp.inspect(EDITION_ID, new TextEncoder().encode(text), options, { rules: [], packs: false });
  assert.deepEqual([fromBytes.scripts, fromBytes.counts], [result.scripts, result.counts]);
  // Each value can list its distinct characters, lowest first, up to a count over all values.
  assert.ok(result.scripts.every((entry) => !("characters" in entry)));
  const listed = tp.inspect(EDITION_ID, text, options, { rules: [], packs: false, scriptCharacters: 6 });
  assert.deepEqual(
    listed.scripts.map((entry) => entry.characters),
    [
      { items: [], total: 6, truncated: true },
      { items: [0x627, 0x628, 0x62d, 0x631, 0x645], total: 5, truncated: false },
      { items: [0x60c], total: 1, truncated: false },
    ],
  );

  assert.deepEqual(tp.inspect(EDITION_ID, "a\u{DC00}", options), {
    outcome: INSPECTION_INVALID_ENCODING,
    error: "unpaired_low_surrogate",
    location: { kind: "exact", span: [1, 2] },
  });
  assert.throws(() => tp.inspect(EDITION_ID, text, {}), TextPolicyError);
  assert.throws(
    () => tp.inspect("u99.0.0-e99.0-cldr99-r1", text, options),
    (err) => err instanceof TextPolicyError && err.status === STATUS_UNSUPPORTED,
  );
  assert.throws(
    () => tp.inspect(EDITION_ID, text, options, { occurrences: -1 }),
    (err) => err instanceof TextPolicyError && err.status === STATUS_INVALID_ARGUMENT,
  );
  // Calls refused after their buffers are in WASM memory free them.
  const memBefore = tp.wasm.memory.buffer.byteLength;
  for (let i = 0; i < 10_000; i += 1) {
    assert.throws(() => tp.inspect("u99.0.0-e99.0-cldr99-r1", text, options), TextPolicyError);
  }
  assert.equal(tp.wasm.memory.buffer.byteLength, memBefore);
});

test("inspect counts only the rules and packs it asks for", () => {
  const options = tp.Options.forMaxInput(4096);
  // A right-to-left override, a zero width space and a Cyrillic letter.
  const text = "a\u{202E}b\u{200B}c\u{430}";
  const matched = (result) =>
    result.features.map((f) => f.feature).filter((id) => id.startsWith("rule/") || id.startsWith("repertoire/"));
  const listed = tp.inspect(EDITION_ID, text, options, { rules: ["bidi-controls@1"], packs: false });
  assert.deepEqual(matched(listed), ["rule/bidi-controls@1"]);
  const withPacks = matched(tp.inspect(EDITION_ID, text, options, { rules: ["bidi-controls@1"] }));
  assert.ok(withPacks.includes("repertoire/latin@1") && !withPacks.includes("rule/invisibles@1"));
  assert.ok(matched(tp.inspect(EDITION_ID, text, options)).includes("rule/invisibles@1"));
  assert.throws(
    () => tp.inspect(EDITION_ID, text, options, { rules: ["no-such-rule@1"] }),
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
    assert.deepEqual(result.characters, {
      items: [{ classes: zwsp.classes, location, name: "ZERO WIDTH SPACE", scalar: 0x200b }],
      total: 1,
      truncated: false,
    });
    assert.ok(result.features.some((f) => f.feature === "rule/emoji@1" && f.count === 1));
  }
  // Keeping less changes no count.
  const counted = tp.inspect(EDITION_ID, text, options);
  assert.deepEqual(counted.features, tp.inspect(EDITION_ID, text, options, detail).features);
  assert.deepEqual(counted.characters, { items: [], total: 1, truncated: true });
});

test("Policy.build refuses what it cannot make", () => {
  const cases = [
    [{ preset: "prose@1" }, STATUS_POLICY_ERROR, "select a repertoire: unrestricted, or one or more packs"],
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
      { repertoire: "any", actions: { "emoij@1": "reject" } },
      STATUS_UNSUPPORTED,
      'this library does not know rule "emoij@1"',
    ],
    [{ repertoire: ["klingon@1"] }, STATUS_UNSUPPORTED, 'this library does not know pack "klingon@1"'],
    [{ preset: "prose@9", repertoire: "any" }, STATUS_UNSUPPORTED, 'this library does not know preset "prose@9"'],
    [
      { repertoire: "any", actions: { "emoji@1": "off" } },
      STATUS_INVALID_ARGUMENT,
      'action must be one of "permit", "reject", "repair", got "off"',
    ],
    [
      { repertoire: "latin@1" },
      STATUS_INVALID_ARGUMENT,
      'repertoire must be "any" or an array of pack IDs, got "latin@1"',
    ],
    [
      { repertoire: "any", limits: { lines: { max: 1 } } },
      STATUS_INVALID_ARGUMENT,
      'unit must be one of "bytes", "scalars", "utf16", "graphemes", got "lines"',
    ],
    [
      { repertoire: "any", limits: { bytes: { maximum: 1 } } },
      STATUS_INVALID_ARGUMENT,
      'bytes bounds take min and max, got ["maximum"]',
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
  assert.throws(
    () => tp.Policy.build({ edition: "u99.0.0-e99.0-cldr99-r1", repertoire: "any" }),
    (err) => err instanceof TextPolicyError && err.status === STATUS_UNSUPPORTED,
  );
});

test("a built policy round-trips through its pinned string, and dispose is idempotent", () => {
  const policy = tp.Policy.build({
    edition: EDITION_ID,
    preset: "prose@1",
    actions: { "emoji@1": "reject", "line-end-whitespace@1": "permit" },
    repertoire: ["latin@1", "greek-limited@1"],
    limits: { graphemes: { max: 80 }, bytes: { min: 0, max: null } },
    bom: "strip",
  });
  try {
    const pinned = policy.policyString();
    assert.equal(
      pinned.slice(0, pinned.lastIndexOf(":")),
      `tp1:${EDITION_ID}:greek-limited@1+latin@1:bidi-controls@1=reject,bom=strip,bytes=0..,` +
        "controls-except-lf@1=reject,cr@1=repair,detached-marks@1=reject,emoji@1=reject," +
        "excessive-marks@1=reject,graphemes=..80,invisibles@1=reject,non-nfc@1=repair," +
        "nonstandard-separators@1=reject,paste-debris@1=repair,private-use@1=reject," +
        "tag-payloads@1=reject,unassigned@1=reject",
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

test("policy strings parse, build and refuse like the vectors", async () => {
  const vectors = JSON.parse(await readFile(POLICY_STRING_VECTORS_URL, "utf8")).policy_strings;
  for (const [name, entry] of Object.entries(vectors.valid)) {
    const parsed = tp.Policy.parse(entry.string);
    try {
      assert.equal(parsed.policyString(), entry.string, name);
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
    assert.throws(
      () => tp.Policy.parse(entry.string),
      (error) =>
        error instanceof TextPolicyError &&
        error.status === STATUS_POLICY_ERROR &&
        error.kind === kind &&
        error.message.endsWith(`(bytes ${error.span[0]}..${error.span[1]})`),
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
        error.message.includes("(bytes "),
      name,
    );
    const pinned = tp.Policy.parse(entry.pinned);
    try {
      assert.equal(pinned.policyString(), entry.pinned, name);
    } finally {
      pinned.dispose();
    }
  }
  const prose = vectors.valid["prose-any"].string;
  const start = prose.length - 16;
  assert.throws(
    () => tp.Policy.parse(`${prose.slice(0, -1)}${prose.endsWith("0") ? "1" : "0"}`),
    (error) =>
      error.message === `checksum does not match the policy (bytes ${start}..${start + 16})` &&
      error.kind === POLICY_ERROR_CHECKSUM_MISMATCH &&
      error.span[0] === start &&
      error.span[1] === start + 16,
  );
  assert.throws(() => tp.Policy.parse(new Uint8Array(4)), TextPolicyError);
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
      assert.deepEqual(result.violations.items, [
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
      [utf16(true), "utf-16-le", [0, 2]],
      [utf16(false), "utf-16-be", [0, 2]],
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

    // Embedded NUL bytes are kept when allowed, and refused by prose@1.
    const nulBytes = new Uint8Array([0x61, 0x00, 0x62]);
    assert.equal(withPolicy(NO_RULES, (allowNul) => allowNul.admit(nulBytes, options).text), "a\x00b");
    assert.deepEqual(
      prose.admit(nulBytes, options).violations.items[0],
      ruleViolation("controls-except-lf@1", [1, 2], 0, "NULL", ["Cc"]),
    );

    // Zeroed Options admit the empty input and nothing longer.
    assert.equal(prose.admit("", new Options()).outcome, OUTCOME_PASS);
    assert.throws(() => prose.admit("hello", new Options()), tooLarge);
  });
});

test("label@1 unrestricted multilingual display names and prose@1", () => {
  const options = tp.Options.forMaxInput(4096);
  const firstRule = (result) => {
    assert.equal(result.outcome, OUTCOME_REFUSE);
    return result.violations.items[0].reason.rule;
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
    assert.equal(firstRule(label.admit("Caf\u{E9}   de Paris", options)), "repeated-spaces@1");
    const crlf = label.admit("a\r\nb", options);
    assert.equal(firstRule(crlf), "line-breaks@1");
    assert.equal(crlf.violations.items[0].reason.match.kind, "hard_break");
  });
  withPolicy(PROSE_STRIP, (prose) => {
    const result = prose.admit("Hyv\u{E4}\u{E4} p\u{E4}iv\u{E4}\u{E4}!\r\nKuinka voit?", options);
    assert.equal(result.text, "Hyv\u{E4}\u{E4} p\u{E4}iv\u{E4}\u{E4}!\nKuinka voit?");
    assert.equal(result.repairs[0].rule, "cr@1");
    assert.equal(firstRule(prose.admit("a \u{301} \n", options)), "detached-marks@1");
  });
});

/** `record` without what counts the input: its locations and its ingress. */
function locatedElsewhere(record) {
  return Object.fromEntries(Object.entries(record).filter(([key]) => !["location", "source", "ingress"].includes(key)));
}

test("full semantic parity across all vectors in semantic-core-1.json", async () => {
  const doc = JSON.parse(await readFile(VECTORS_URL, "utf8"));
  assert.equal(doc.schema, 2);
  assert.equal(doc.semantics, "core@1");
  assert.ok(doc.vectors.length >= 44);
  const options = tp.Options.forMaxInput(65_536);
  const encodings = { utf8_bytes: "utf-8", utf16le_bytes: "utf-16-le", utf16be_bytes: "utf-16-be" };

  const admit = (policy, inp) => {
    if (inp.kind === "str") {
      return policy.admit(new TextEncoder().encode(inp.text), options, { encoding: "utf-8", diagnostic: true });
    }
    if (inp.kind === "utf16_units") {
      return policy.admit(u16ArrayToNativeBytes(inp.units), options, { encoding: "utf-16-native", diagnostic: true });
    }
    assert.ok(inp.kind in encodings, inp.kind);
    return policy.admit(new Uint8Array(inp.bytes), options, { encoding: encodings[inp.kind], diagnostic: true });
  };
  const verify = (result, exp, ctx) => {
    if (exp.outcome === "pass") {
      assert.equal(result.outcome, OUTCOME_PASS, ctx);
      assert.equal(result.text, exp.output, ctx);
      assert.deepEqual(acceptedRecord(result), exp.accepted, ctx);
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
      // A JS string passes as native UTF-16: the same decision, text, repairs and reasons,
      // located in code units.
      const native = policy.admit(input.text, options, { diagnostic: true });
      if (expected.outcome === "pass") {
        assert.equal(native.text, expected.output, id);
        assert.equal(native.ingress.encoding, "utf-16", id);
        assert.deepEqual(native.counts, expected.accepted.counts, id);
        assert.deepEqual(native.repairs.map(locatedElsewhere), expected.accepted.repairs.map(locatedElsewhere), id);
      } else {
        const want = expected.refusal;
        assert.deepEqual(
          [native.at, native.counts, native.diagnostic],
          [want.at, want.counts, want.diagnostic ?? null],
          id,
        );
        assert.deepEqual(native.violations.items.map(locatedElsewhere), want.violations.items.map(locatedElsewhere), id);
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
      "utf-16-le": new Uint8Array(64).map((_, i) => (i % 2 === 0 ? 0x00 : 0xdc)),
      "utf-16-be": new Uint8Array(64).map((_, i) => (i % 2 === 0 ? 0xdc : 0x00)),
      "utf-16-native": new Uint8Array(new Uint16Array(32).fill(0xdc00).buffer),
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
