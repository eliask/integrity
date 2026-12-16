import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import {
  OUTCOME_PASS,
  OUTCOME_REFUSE,
  REFUSAL_INVALID_ENCODING,
  REFUSAL_RULE,
  ReportOptions,
  Options,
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
const STORAGE_PER_INPUT_BYTE = 160;

const tp = await loadTextPolicy(await readFile(WASM_URL));

function u16ArrayToLeBytes(units) {
  const bytes = new Uint8Array(units.length * 2);
  const dv = new DataView(bytes.buffer);
  for (let i = 0; i < units.length; i += 1) {
    dv.setUint16(i * 2, units[i], true);
  }
  return bytes;
}

function checkAttribution(actual, expected, ctx) {
  assert.equal(actual.kind, expected.kind, `${ctx}.kind`);
  if (expected.kind === "exact" || expected.kind === "covering") {
    assert.deepEqual(actual.span, expected.span, `${ctx}.span`);
  } else if (expected.kind === "disjoint") {
    assert.deepEqual(actual.spans, expected.spans, `${ctx}.spans`);
  }
}

test("ABI metadata, editions, default options, report options, and wasm alloc(0)", async () => {
  assert.equal(tp.abiVersion, 1);

  // Also verify loadTextPolicy() default path and WebAssembly.Module instantiation.
  const tpDefault = await loadTextPolicy();
  assert.equal(tpDefault.abiVersion, 1);
  const compiled = new WebAssembly.Module(await readFile(WASM_URL));
  const tpFromModule = await loadTextPolicy(compiled);
  assert.equal(tpFromModule.abiVersion, 1);

  const eds = tp.editions();
  assert.ok(Array.isArray(eds) && eds.length >= 1);
  assert.ok(eds.some((e) => e.id === EDITION_ID && e.digest === EDITION_DIGEST));

  const options = tp.Options.forMaxInput(1024);
  assert.equal(options.inputBytes, 1024);
  assert.equal(options.outputBytes, 4096);
  assert.equal(options.storageBytes, STORAGE_PER_INPUT_BYTE * 1024 + 65_536);

  const opts = tp.ReportOptions.default();
  assert.equal(opts.counts, true);
  assert.equal(opts.refusedCandidate, false);
  assert.equal(opts.editMap, false);
  assert.equal(opts.findings, 64);
  assert.equal(opts.observations, 0);

  const zeroPtr = tp.wasm.alloc(0);
  assert.notEqual(zeroPtr, 0);
  assert.equal(zeroPtr % 8, 0);
  tp.wasm.dealloc(zeroPtr, 0);
});

test("a capped findings list reads truncated and findings name their characters", () => {
  const policy = tp.Policy.build({
    ...NO_RULES,
    actions: { "bidi-controls@1": "reject", "space-variants@1": "reject" },
  });
  const options = tp.Options.forMaxInput(1024);
  const text = "a\u00A0b\u00A0c\u202Ed";
  const reports = {};
  let refusal = null;
  try {
    for (const findings of [0, 1, 8]) {
      const ev = policy.evaluate(text, options, new ReportOptions({ findings }));
      try {
        reports[findings] = ev.report;
        if (findings === 8) {
          refusal = ev.refusal;
        }
      } finally {
        ev.dispose();
      }
    }
  } finally {
    policy.dispose();
  }
  assert.deepEqual(reports[8].findings_state, { kind: "complete" });
  assert.deepEqual(
    reports[8].findings.map((f) => [f.name, f.scalar]),
    [
      ["RIGHT-TO-LEFT OVERRIDE", 0x202e],
      ["NO-BREAK SPACE", 0xa0],
      ["NO-BREAK SPACE", 0xa0],
    ],
  );
  assert.deepEqual([refusal.name, refusal.scalar], ["RIGHT-TO-LEFT OVERRIDE", 0x202e]);
  assert.deepEqual(reports[1].findings_state, { kind: "truncated" });
  assert.deepEqual([reports[1].findings.length, reports[1].omitted_findings], [1, 2]);
  assert.deepEqual(reports[0].findings_state, { kind: "omitted" });
});

test("scripts counts each Script_Extensions value within the caps", () => {
  const options = tp.Options.forMaxInput(4096);
  // "ภาษาไทย" (Thai) beside an Arabic word with a comma.
  const text = "\u0E20\u0E32\u0E29\u0E32\u0E44\u0E17\u0E22 \u0645\u0631\u062D\u0628\u0627\u060C";
  const result = tp.scripts(EDITION_ID, text, options);
  assert.equal(result.outcome, "complete");
  assert.equal(result.edition, EDITION_ID);
  assert.deepEqual(
    result.counts.map((c) => [c.scripts.map((s) => s.code), c.scalars]),
    [
      [["Thai"], 7],
      [["Arab"], 5],
      [["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"], 1],
    ],
  );
  assert.deepEqual(result.counts[1].scripts, [{ code: "Arab", name: "Arabic" }]);
  assert.deepEqual(Object.keys(result), ["counts", "edition", "encoding", "outcome"]);
  assert.deepEqual(tp.scripts(EDITION_ID, new TextEncoder().encode(text), options), result);

  // Caps too small for the input or the counts throw their status.
  for (const [caps, status] of [
    [{ inputBytes: text.length * 2 - 1 }, STATUS_INPUT_TOO_LARGE],
    [{ storageBytes: 0 }, STATUS_STORAGE_CAPACITY],
  ]) {
    assert.throws(
      () => tp.scripts(EDITION_ID, text, new Options({ ...options, ...caps })),
      (err) => err instanceof TextPolicyError && err.status === status,
    );
  }
  const invalid = tp.scripts(EDITION_ID, "a\uDC00", options);
  assert.equal(invalid.outcome, "invalid-encoding");
  assert.equal(invalid.encoding.kind, "unpaired_low_surrogate");
  assert.throws(() => tp.scripts(EDITION_ID, text, {}), TextPolicyError);
  assert.throws(
    () => tp.scripts("u99.0.0-e99.0-cldr99-r1", text, options),
    (err) => err instanceof TextPolicyError && err.status === STATUS_UNSUPPORTED,
  );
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
        "excessive-marks@1=reject,graphemes=..80,hyphen-variants@1=repair,invisibles@1=reject," +
        "non-nfc@1=repair,nonstandard-separators@1=reject,paste-debris@1=repair," +
        "private-use@1=reject,space-variants@1=repair,tag-payloads@1=reject,unassigned@1=reject",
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
  for (const [name, entry] of Object.entries(vectors.invalid)) {
    assert.throws(
      () => tp.Policy.parse(entry.string),
      (error) =>
        error instanceof TextPolicyError &&
        error.status === STATUS_POLICY_ERROR &&
        error.message.includes("(bytes "),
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
    (error) => error.message === `checksum does not match the policy (bytes ${start}..${start + 16})`,
  );
  assert.throws(() => tp.Policy.parse(new Uint8Array(4)), TextPolicyError);
});

test("large input forcing WebAssembly.Memory growth avoids stale ArrayBuffer detachment", () => {
  const policy = tp.Policy.build(PROSE_STRIP);
  try {
    const initialBytes = tp.wasm.memory.buffer.byteLength;
    // Exceed initial WASM memory (~1.8 MB) to force WebAssembly.Memory.grow during evaluation.
    const size = 2_500_000;
    const largeText = "a".repeat(size);
    const options = tp.Options.forMaxInput(size * 2);
    const opts = tp.ReportOptions.default();
    opts.editMap = true;

    const ev = policy.evaluate(largeText, options, opts);
    try {
      assert.ok(
        tp.wasm.memory.buffer.byteLength > initialBytes,
        `expected memory.grow (${tp.wasm.memory.buffer.byteLength} > ${initialBytes})`,
      );
      assert.equal(ev.outcome, OUTCOME_PASS);
      assert.equal(ev.accepted.length, size);
      assert.equal(ev.report.counts.input.scalars, size);
    } finally {
      ev.dispose();
      ev.dispose();
    }
    assert.throws(() => ev.outcome, TextPolicyError);
  } finally {
    policy.dispose();
  }
});

test("JS string lone surrogates are preserved verbatim with exact utf16-units spans", () => {
  const policy = tp.Policy.build(PROSE_STRIP);
  const options = tp.Options.forMaxInput(1024);
  try {
    for (const [sample, expectedKind, expectedSpan] of [
      ["\uD800", "unpaired_high_surrogate", [0, 1]],
      ["a\uDC00b", "unpaired_low_surrogate", [1, 2]],
    ]) {
      const ev = policy.evaluate(sample, options);
      try {
        assert.equal(ev.outcome, OUTCOME_REFUSE);
        assert.equal(ev.refusalClass, REFUSAL_INVALID_ENCODING);
        const refusal = ev.refusal;
        assert.ok(refusal !== null);
        assert.equal(refusal.class, "invalid_encoding");
        assert.equal(refusal.encoding.kind, expectedKind);
        assert.deepEqual(refusal.encoding.span, expectedSpan);
        assert.deepEqual(refusal.spans, [expectedSpan]);
        assert.equal(ev.report.sources[0].encoding, "utf-16-native");
        assert.equal(ev.report.sources[0].offset_unit, "utf16-units");
        assert.throws(
          () => ev.accepted,
          (err) => err instanceof TextPolicyError && err.status === STATUS_UNSUPPORTED,
        );
      } finally {
        ev.dispose();
      }
    }
  } finally {
    policy.dispose();
  }
});

test("UTF-8, UTF-16LE, UTF-16BE + BOM + NFC and embedded NUL", () => {
  const prose = tp.Policy.build(PROSE_STRIP);
  const allowNul = tp.Policy.build(NO_RULES);
  const options = tp.Options.forMaxInput(1024);
  const opts = tp.ReportOptions.default();
  opts.editMap = true;

  try {
    // UTF-8 BOM + "e\u0301 @name" -> "\u00e9 @name"
    const utf8Bom = new Uint8Array([
      0xef, 0xbb, 0xbf, 0x65, 0xcc, 0x81, 0x20, 0x40, 0x6e, 0x61, 0x6d, 0x65,
    ]);
    const ev8 = prose.evaluate(utf8Bom, { options, report: opts, encoding: "utf-8" });
    try {
      assert.equal(ev8.outcome, OUTCOME_PASS);
      assert.equal(ev8.accepted, "\u00e9 @name");
      assert.deepEqual(ev8.report.consumed_signature, [0, 3]);
    } finally {
      ev8.dispose();
    }

    // UTF-16LE BOM + "e\u0301 @name"
    const utf16Le = new Uint8Array([
      0xff, 0xfe, 0x65, 0x00, 0x01, 0x03, 0x20, 0x00, 0x40, 0x00, 0x6e, 0x00, 0x61, 0x00, 0x6d, 0x00, 0x65, 0x00,
    ]);
    const evLe = prose.evaluate(utf16Le, { options, report: opts, encoding: "utf-16-le" });
    try {
      assert.equal(evLe.outcome, OUTCOME_PASS);
      assert.equal(evLe.accepted, "\u00e9 @name");
      assert.deepEqual(evLe.report.consumed_signature, [0, 2]);
    } finally {
      evLe.dispose();
    }

    // UTF-16BE BOM + "e\u0301 @name"
    const utf16Be = new Uint8Array([
      0xfe, 0xff, 0x00, 0x65, 0x03, 0x01, 0x00, 0x20, 0x00, 0x40, 0x00, 0x6e, 0x00, 0x61, 0x00, 0x6d, 0x00, 0x65,
    ]);
    const evBe = prose.evaluate(utf16Be, { options, report: opts, encoding: "utf-16-be" });
    try {
      assert.equal(evBe.outcome, OUTCOME_PASS);
      assert.equal(evBe.accepted, "\u00e9 @name");
      assert.deepEqual(evBe.report.consumed_signature, [0, 2]);
    } finally {
      evBe.dispose();
    }

    // Embedded NUL bytes preserved when allowed, refused on prose@1.
    const nulBytes = new Uint8Array([0x61, 0x00, 0x62]);
    const evNulOk = allowNul.evaluate(nulBytes, { options, encoding: "utf-8" });
    try {
      assert.equal(evNulOk.outcome, OUTCOME_PASS);
      assert.equal(evNulOk.accepted, "a\x00b");
    } finally {
      evNulOk.dispose();
    }

    const evNulRef = prose.evaluate(nulBytes, { options, encoding: "utf-8" });
    try {
      assert.equal(evNulRef.outcome, OUTCOME_REFUSE);
      assert.equal(evNulRef.refusalClass, REFUSAL_RULE);
      assert.deepEqual(evNulRef.refusal.spans, [[1, 2]]);
    } finally {
      evNulRef.dispose();
    }

    // Zero-initialized Options pass empty input when the policy permits empty, and refuse any
    // non-empty input unevaluated.
    const evEmpty = prose.evaluate("", new Options());
    try {
      assert.equal(evEmpty.outcome, OUTCOME_PASS);
    } finally {
      evEmpty.dispose();
    }
    assert.throws(
      () => prose.evaluate("hello", new Options()),
      (err) => err instanceof TextPolicyError && err.status === STATUS_INPUT_TOO_LARGE,
    );

    // Repeated calls refused after their options are written must not leak WASM linear memory.
    const memBefore = tp.wasm.memory.buffer.byteLength;
    for (let i = 0; i < 10_000; i += 1) {
      const badReport = new ReportOptions();
      badReport.findings = -1;
      assert.throws(() => prose.evaluate("a", options, badReport), (err) => err instanceof TextPolicyError);
    }
    assert.equal(tp.wasm.memory.buffer.byteLength, memBefore);
  } finally {
    prose.dispose();
    allowNul.dispose();
  }
});

test("label@1 unrestricted multilingual display names and prose@1", () => {
  const label = tp.Policy.build(LABEL_ANY);
  const prose = tp.Policy.build(PROSE_STRIP);
  const options = tp.Options.forMaxInput(4096);

  try {
    for (const sample of ["𠮷田", "محمد", "Kalāʻau", "สวัสดี\u{200B}ครับ"]) {
      const ev = label.evaluate(sample, options);
      try {
        assert.equal(ev.outcome, OUTCOME_PASS);
        assert.equal(ev.accepted, sample);
      } finally {
        ev.dispose();
      }
    }

    const evTrim = label.evaluate("  Café de Paris  ", options);
    try {
      assert.equal(evTrim.outcome, OUTCOME_PASS);
      assert.equal(evTrim.accepted, "Café de Paris");
    } finally {
      evTrim.dispose();
    }

    const evProse = prose.evaluate("Hyvää päivää!\r\nKuinka voit?", options);
    try {
      assert.equal(evProse.outcome, OUTCOME_PASS);
      assert.equal(evProse.accepted, "Hyvää päivää!\nKuinka voit?");
      assert.equal(evProse.ledger[0].rule, "cr@1");
    } finally {
      evProse.dispose();
    }
  } finally {
    label.dispose();
    prose.dispose();
  }
});

test("full semantic parity across all vectors in semantic-core-1.json", async () => {
  const doc = JSON.parse(await readFile(VECTORS_URL, "utf8"));
  assert.equal(doc.schema, 1);
  assert.equal(doc.semantics, "core@1");
  assert.ok(doc.vectors.length >= 44);

  const options = tp.Options.forMaxInput(65_536);
  const opts = new ReportOptions({
    counts: true,
    findings: 64,
    observations: 64,
    refusedCandidate: true,
    editMap: true,
  });

  const encoder = new TextEncoder();

  for (const vec of doc.vectors) {
    const vid = vec.id;
    const inp = vec.input;
    const exp = vec.expected;
    const policy = tp.Policy.parse(vec.policy);

    try {
      let inputBytes;
      let encoding;
      if (inp.kind === "str") {
        inputBytes = encoder.encode(inp.text);
        encoding = "utf-8";
      } else if (inp.kind === "utf8_bytes") {
        inputBytes = new Uint8Array(inp.bytes);
        encoding = "utf-8";
      } else if (inp.kind === "utf16le_bytes") {
        inputBytes = new Uint8Array(inp.bytes);
        encoding = "utf-16-le";
      } else if (inp.kind === "utf16be_bytes") {
        inputBytes = new Uint8Array(inp.bytes);
        encoding = "utf-16-be";
      } else if (inp.kind === "utf16_units") {
        inputBytes = u16ArrayToLeBytes(inp.units);
        encoding = "utf-16-native";
      } else {
        assert.fail(`${vid}: unsupported input kind ${inp.kind}`);
      }

      const ev = policy.evaluate(inputBytes, { options, report: opts, encoding });
      try {
        const report = ev.report;
        if (exp.source !== undefined) {
          assert.equal(report.sources[0].encoding, exp.source.encoding, `${vid}.encoding`);
          assert.equal(report.sources[0].offset_unit, exp.source.offset_unit, `${vid}.offset_unit`);
        }
        if ("consumed_signature" in exp) {
          assert.deepEqual(
            report.consumed_signature,
            exp.consumed_signature,
            `${vid}.consumed_signature`,
          );
        }

        if (exp.outcome === "pass") {
          assert.equal(ev.outcome, OUTCOME_PASS, `${vid}.outcome`);
          assert.equal(ev.accepted, exp.output, `${vid}.output`);
          assert.equal(ev.refusal, null, `${vid}.refusal`);

          const actualLedger = ev.ledger;
          assert.equal(actualLedger.length, exp.ledger.length, `${vid}.ledger.length`);
          for (let i = 0; i < exp.ledger.length; i += 1) {
            const act = actualLedger[i];
            const e = exp.ledger[i];
            const rctx = `${vid}.ledger[${i}]`;
            assert.equal(act.rule, e.rule, `${rctx}.rule`);
            assert.equal(act.impact, e.impact, `${rctx}.impact`);
            assert.deepEqual(act.pass_range, e.pass_input_range, `${rctx}.pass_range`);
            assert.equal(act.replacement, e.replacement, `${rctx}.replacement`);
            assert.deepEqual(act.output_span, e.final_span, `${rctx}.output_span`);
            checkAttribution(act.original_attribution, e.attribution, `${rctx}.attribution`);
          }
        } else if (exp.outcome === "refuse") {
          assert.equal(ev.outcome, OUTCOME_REFUSE, `${vid}.outcome`);
          assert.throws(
            () => ev.accepted,
            (err) => err instanceof TextPolicyError && err.status === STATUS_UNSUPPORTED,
          );
          const ref = ev.refusal;
          assert.ok(ref !== null, `${vid}.refusal`);
          const dr = exp.deciding_refusal;
          assert.equal(ref.class, dr.class, `${vid}.class`);
          assert.equal(ref.source, 1, `${vid}.source`);
          checkAttribution(ref.attribution, exp.attribution, `${vid}.attribution`);

          if ("consumed_signature" in exp) {
            assert.deepEqual(
              ref.consumed_signature,
              exp.consumed_signature,
              `${vid}.refusal.consumed_signature`,
            );
          }
          if ("diagnostic_candidate" in exp) {
            assert.equal(
              ref.diagnostic_candidate,
              exp.diagnostic_candidate,
              `${vid}.diagnostic_candidate`,
            );
          }

          if (dr.class === "rule") {
            assert.equal(ref.matcher, dr.matcher, `${vid}.matcher`);
            if ("match_kind" in exp) {
              assert.equal(ref.match_kind, exp.match_kind, `${vid}.match_kind`);
            }
          } else if (dr.class === "repair_conflict") {
            assert.equal(ref.conflict.cause, dr.cause, `${vid}.conflict.cause`);
            assert.equal(ref.conflict.rule, dr.rule, `${vid}.conflict.rule`);
          } else if (dr.class === "max_limit_exceeded") {
            assert.equal(ref.limit.unit, dr.limit.unit, `${vid}.limit.unit`);
            assert.equal(ref.limit.bound, dr.limit.bound, `${vid}.limit.bound`);
            if ("over_by" in exp) {
              assert.equal(ref.limit.over_by, exp.over_by, `${vid}.over_by`);
            }
            if ("fit_boundary" in exp) {
              assert.deepEqual(ref.limit.fit_boundary, exp.fit_boundary, `${vid}.fit_boundary`);
            }
          } else if (dr.class === "min_limit_not_met") {
            assert.equal(ref.limit.unit, dr.limit.unit, `${vid}.limit.unit`);
            assert.equal(ref.limit.bound, dr.limit.bound, `${vid}.limit.bound`);
            if ("actual" in exp) {
              assert.equal(ref.limit.actual, exp.actual, `${vid}.actual`);
            }
          } else if (dr.class === "invalid_encoding") {
            if ("encoding_error_kind" in exp) {
              assert.equal(ref.encoding.kind, exp.encoding_error_kind, `${vid}.encoding_error_kind`);
            }
          } else {
            assert.fail(`${vid}: unexpected refusal class ${dr.class}`);
          }
        } else {
          assert.fail(`${vid}: unexpected outcome ${exp.outcome}`);
        }
      } finally {
        ev.dispose();
      }

      // Also evaluate native JS `string` directly via tp_evaluate_utf16 for `str` vectors.
      if (inp.kind === "str") {
        const evStr = policy.evaluate(inp.text, options, opts);
        try {
          assert.deepEqual(evStr.report.sources[0], {
            encoding: "utf-16-native",
            id: 1,
            offset_unit: "utf16-units",
            stage: "original",
          });
          if (exp.outcome === "pass") {
            assert.equal(evStr.outcome, OUTCOME_PASS, `${vid}(str).outcome`);
            assert.equal(evStr.accepted, exp.output, `${vid}(str).output`);
            assert.equal(evStr.ledger.length, exp.ledger.length, `${vid}(str).ledger.length`);
            for (let i = 0; i < exp.ledger.length; i += 1) {
              assert.equal(evStr.ledger[i].rule, exp.ledger[i].rule);
              assert.equal(evStr.ledger[i].impact, exp.ledger[i].impact);
              assert.equal(evStr.ledger[i].replacement, exp.ledger[i].replacement);
              assert.deepEqual(evStr.ledger[i].output_span, exp.ledger[i].final_span);
            }
          } else {
            assert.equal(evStr.outcome, OUTCOME_REFUSE, `${vid}(str).outcome`);
            const refStr = evStr.refusal;
            assert.ok(refStr !== null);
            const dr = exp.deciding_refusal;
            assert.equal(refStr.class, dr.class);
            if (dr.class === "rule") {
              assert.equal(refStr.matcher, dr.matcher);
            } else if (dr.class === "repair_conflict") {
              assert.equal(refStr.conflict.cause, dr.cause);
              assert.equal(refStr.conflict.rule, dr.rule);
            } else if (dr.class === "max_limit_exceeded" || dr.class === "min_limit_not_met") {
              assert.equal(refStr.limit.unit, dr.limit.unit);
              assert.equal(refStr.limit.bound, dr.limit.bound);
            }
            if ("diagnostic_candidate" in exp) {
              assert.equal(refStr.diagnostic_candidate, exp.diagnostic_candidate);
            }
          }
        } finally {
          evStr.dispose();
        }
      }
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
  const policy = tp.Policy.build(PROSE_STRIP);
  const tooLarge = (err) => err instanceof TextPolicyError && err.status === STATUS_INPUT_TOO_LARGE;
  try {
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
        assert.throws(() => policy.evaluate(unreadable(input), { options: over, encoding }), tooLarge, encoding);
        assert.throws(() => tp.scripts(EDITION_ID, unreadable(input), over, encoding), tooLarge, encoding);
        const ev = policy.evaluate(input, { options: at, encoding });
        ev.dispose();
        assert.ok(["complete", "invalid-encoding"].includes(tp.scripts(EDITION_ID, input, at, encoding).outcome));
      }
    }

    // A string twice the size of WASM memory, starting with a lone surrogate, one unit over its
    // cap: copying it would have to grow the memory.
    const memory = tp.wasm.memory.buffer.byteLength;
    const units = memory + 1;
    const text = `\uDC00${"a".repeat(units - 1)}`;
    const cap = new Options({ ...tp.Options.forMaxInput(64), inputBytes: units * 2 - 1 });
    assert.throws(() => policy.evaluate(text, cap), tooLarge);
    assert.throws(() => tp.scripts(EDITION_ID, text, cap), tooLarge);
    assert.equal(tp.wasm.memory.buffer.byteLength, memory);
    const short = `\uDC00${"a".repeat(31)}`;
    assert.throws(() => policy.evaluate(short, new Options({ ...at, inputBytes: 63 })), tooLarge);
    const evShort = policy.evaluate(short, at);
    try {
      assert.equal(evShort.refusalClass, REFUSAL_INVALID_ENCODING);
    } finally {
      evShort.dispose();
    }
  } finally {
    policy.dispose();
  }
});

test("output and storage caps stop a call with their status and no evaluation", () => {
  const policy = tp.Policy.build({ ...NO_RULES, actions: { "space-variants@1": "repair" } });
  try {
    const caps = tp.Options.forMaxInput(64);
    const bytes = new TextEncoder().encode("a\u00A0b");
    const ev = policy.evaluate(bytes, { options: new Options({ ...caps, outputBytes: 3 }), encoding: "utf-8" });
    try {
      assert.equal(ev.accepted, "a b");
    } finally {
      ev.dispose();
    }
    for (const [limits, status] of [
      [{ outputBytes: 2 }, STATUS_OUTPUT_CAPACITY],
      [{ storageBytes: 0 }, STATUS_STORAGE_CAPACITY],
    ]) {
      assert.throws(
        () => policy.evaluate(bytes, { options: new Options({ ...caps, ...limits }), encoding: "utf-8" }),
        (err) => err instanceof TextPolicyError && err.status === status,
      );
    }
  } finally {
    policy.dispose();
  }
});
