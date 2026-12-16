import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import {
  AFFINITY_LEFT,
  AFFINITY_NONE,
  Budget,
  EXHAUSTION_INPUT_BYTES,
  OUTCOME_INCOMPLETE,
  OUTCOME_PASS,
  OUTCOME_REFUSE,
  PROJECTION_AMBIGUOUS,
  PROJECTION_DELETED_LEFT,
  PROJECTION_DELETED_RIGHT,
  PROJECTION_EXACT,
  PROJECTION_INVALID,
  PROJECTION_UNAVAILABLE,
  REFUSAL_INVALID_ENCODING,
  REFUSAL_RULE,
  ReportOptions,
  STATUS_POLICY_ERROR,
  STATUS_UNSUPPORTED,
  TextPolicyError,
  loadTextPolicy,
} from "./text-policy.mjs";

const REPO_ROOT = new URL("../../../", import.meta.url);
const WASM_URL = new URL("target/wasm32-unknown-unknown/release/text_policy_ffi.wasm", REPO_ROOT);
const VECTORS_URL = new URL("text-policy/spec/vectors/semantic-core-1.json", REPO_ROOT);
const DIGEST_VECTORS_URL = new URL("text-policy/spec/vectors/vectors.json", REPO_ROOT);

const EDITION_ID = "u18.0.0-e18.0-cldr49-r1";
const EDITION_DIGEST = "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded";

const PROSE_UNRESTRICTED = {
  schema: 1,
  edition: EDITION_ID,
  field: "prose@1",
  ingress: { mode: "strict", bom: "strip-encoded-signature" },
  repertoire: { mode: "unrestricted" },
};

const LABEL_UNRESTRICTED = {
  schema: 1,
  edition: EDITION_ID,
  field: "label@1",
  repertoire: { mode: "unrestricted" },
};

const EMPTY_UNRESTRICTED = {
  schema: 1,
  semantics: "core@1",
  edition: EDITION_ID,
  edition_digest: EDITION_DIGEST,
  field: null,
  ingress: { mode: "strict", bom: "text" },
  repertoire: { mode: "unrestricted" },
  rules: [],
};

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

test("ABI metadata, editions, budgets, report options, and wasm alloc(0)", async () => {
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

  const budget = tp.Budget.forMaxInput(1024);
  assert.equal(budget.inputBytes, 1024);
  assert.equal(budget.outputBytes, 4096);
  assert.equal(budget.workingStorageBytes, 64 * 1024 + 65_536);
  assert.equal(budget.work, 256 * 1024 + 65_536);
  assert.equal(budget.hasOptionalWork, true);
  assert.equal(budget.hasOptionalStorageBytes, true);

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
  const stages = ["candidate-rejection", "output-rejection"];
  const policy = tp.Policy.compile({
    ...EMPTY_UNRESTRICTED,
    rules: [
      { id: "bidi-controls@1", action: "reject", stages },
      { id: "space-variants@1", action: "reject", stages },
    ],
  });
  const budget = tp.Budget.forMaxInput(1024);
  const text = "a\u00A0b\u00A0c\u202Ed";
  const reports = {};
  let refusal = null;
  try {
    for (const findings of [0, 1, 8]) {
      const ev = policy.evaluate(text, budget, new ReportOptions({ findings }));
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

test("scripts counts each Script_Extensions value within the budget", () => {
  const budget = tp.Budget.forMaxInput(4096);
  // "ภาษาไทย" (Thai) beside an Arabic word with a comma.
  const text = "\u0E20\u0E32\u0E29\u0E32\u0E44\u0E17\u0E22 \u0645\u0631\u062D\u0628\u0627\u060C";
  const result = tp.scripts(text, budget);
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
  assert.ok(result.usage.work >= 15);
  assert.deepEqual(tp.scripts(new TextEncoder().encode(text), budget).counts, result.counts);

  const short = new tp.Budget({ ...budget, work: 3 });
  const cut = tp.scripts(text, short);
  assert.deepEqual([cut.outcome, cut.exhaustion, cut.counts, cut.usage], ["incomplete", "work", [], null]);
  const invalid = tp.scripts("a\uDC00", budget);
  assert.equal(invalid.outcome, "invalid-encoding");
  assert.equal(invalid.encoding.kind, "unpaired_low_surrogate");
  assert.throws(() => tp.scripts(text, {}), TextPolicyError);
});

test("policy compile errors, canonicalJson, digestHex, and dispose lifecycle", () => {
  assert.throws(
    () => tp.Policy.compile('{"schema":99}'),
    (err) => err instanceof TextPolicyError && err.status === STATUS_POLICY_ERROR && err.message.length > 0,
  );
  assert.throws(
    () => tp.Policy.compile(""),
    (err) => err instanceof TextPolicyError && err.status === STATUS_POLICY_ERROR && err.message.length > 0,
  );

  const policy = tp.Policy.compile(LABEL_UNRESTRICTED);
  try {
    const canon = JSON.parse(policy.canonicalJson());
    assert.equal(canon.schema, 1);
    assert.equal(canon.field, "label@1");
    assert.deepEqual(canon.repertoire, { mode: "unrestricted" });

    const digest = policy.digestHex();
    assert.match(digest, /^[0-9a-f]{64}$/);

    const reparsed = tp.Policy.compile(policy.canonicalJson());
    try {
      assert.equal(reparsed.digestHex(), digest);
    } finally {
      reparsed.dispose();
    }
  } finally {
    policy.dispose();
    policy.dispose();
  }

  assert.throws(() => policy.digestHex(), TextPolicyError);
});

test("policy strings compile, format and refuse like the vectors", async () => {
  const vectors = JSON.parse(await readFile(DIGEST_VECTORS_URL, "utf8")).policy_strings;
  for (const [name, entry] of Object.entries(vectors.valid)) {
    for (const text of [entry.string, entry.short]) {
      const policy = tp.Policy.compileString(text);
      try {
        assert.equal(policy.policyString(), entry.string, name);
        assert.equal(policy.canonicalJson(), entry.canonical, name);
        assert.equal(policy.digestHex(), entry.sha256, name);
      } finally {
        policy.dispose();
      }
    }
    const fromDocument = tp.Policy.compile(entry.canonical);
    try {
      assert.equal(fromDocument.policyString(), entry.string, name);
    } finally {
      fromDocument.dispose();
    }
  }
  for (const [name, entry] of Object.entries(vectors.invalid)) {
    assert.throws(
      () => tp.Policy.compileString(entry.string),
      (error) =>
        error instanceof TextPolicyError &&
        error.status === STATUS_POLICY_ERROR &&
        error.message.includes("(bytes "),
      name,
    );
  }
  assert.throws(
    () => tp.Policy.compileString(`${vectors.valid.prose.string.slice(0, -1)}e`),
    (error) => error.message.startsWith("checksum does not match the policy"),
  );
  assert.throws(() => tp.Policy.compileString(new Uint8Array(4)), TextPolicyError);
});

test("large input forcing WebAssembly.Memory growth avoids stale ArrayBuffer detachment", () => {
  const policy = tp.Policy.compile(PROSE_UNRESTRICTED);
  try {
    const initialBytes = tp.wasm.memory.buffer.byteLength;
    // Exceed initial WASM memory (~1.8 MB) to force WebAssembly.Memory.grow during evaluation.
    const size = 2_500_000;
    const largeText = "a".repeat(size);
    const budget = tp.Budget.forMaxInput(size * 2);
    const opts = tp.ReportOptions.default();
    opts.editMap = true;

    const ev = policy.evaluate(largeText, budget, opts);
    try {
      assert.ok(
        tp.wasm.memory.buffer.byteLength > initialBytes,
        `expected memory.grow (${tp.wasm.memory.buffer.byteLength} > ${initialBytes})`,
      );
      assert.equal(ev.outcome, OUTCOME_PASS);
      assert.equal(ev.accepted.length, size);
      const proj = ev.projectSpan(10, 20, 1024);
      assert.equal(proj.kind, PROJECTION_EXACT);
      assert.deepEqual(proj.span, [10, 20]);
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
  const policy = tp.Policy.compile(PROSE_UNRESTRICTED);
  const budget = tp.Budget.forMaxInput(1024);
  try {
    for (const [sample, expectedKind, expectedSpan] of [
      ["\uD800", "unpaired_high_surrogate", [0, 1]],
      ["a\uDC00b", "unpaired_low_surrogate", [1, 2]],
    ]) {
      const ev = policy.evaluate(sample, budget);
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

test("UTF-8, UTF-16LE, UTF-16BE + BOM + NFC span projection and embedded NUL", () => {
  const prose = tp.Policy.compile(PROSE_UNRESTRICTED);
  const allowNul = tp.Policy.compile(EMPTY_UNRESTRICTED);
  const budget = tp.Budget.forMaxInput(1024);
  const opts = tp.ReportOptions.default();
  opts.editMap = true;

  try {
    // UTF-8 BOM + "e\u0301 @name" -> "@name" [7,12) projects to Exact([3, 8))
    const utf8Bom = new Uint8Array([
      0xef, 0xbb, 0xbf, 0x65, 0xcc, 0x81, 0x20, 0x40, 0x6e, 0x61, 0x6d, 0x65,
    ]);
    const ev8 = prose.evaluate(utf8Bom, { budget, options: opts, encoding: "utf-8" });
    try {
      assert.equal(ev8.outcome, OUTCOME_PASS);
      assert.equal(ev8.accepted, "\u00e9 @name");
      assert.deepEqual(ev8.report.consumed_signature, [0, 3]);

      const projExact = ev8.projectSpan(7, 12, 1024);
      assert.equal(projExact.kind, PROJECTION_EXACT);
      assert.deepEqual(projExact.span, [3, 8]);
      assert.equal(projExact.affinity, AFFINITY_NONE);

      const projBom = ev8.projectSpan(0, 3, 1024);
      assert.equal(projBom.kind, PROJECTION_DELETED_LEFT);
      assert.equal(projBom.offset, 0);
      assert.equal(projBom.affinity, AFFINITY_LEFT);

      const projAmbig = ev8.projectSpan(3, 4, 1024);
      assert.equal(projAmbig.kind, PROJECTION_AMBIGUOUS);
      assert.deepEqual(projAmbig.span, [0, 2]);

      const projZeroWork = ev8.projectSpan(7, 12, 0);
      assert.equal(projZeroWork.kind, PROJECTION_UNAVAILABLE);

      assert.throws(() => ev8.projectSpan(8, 3, 1024), TextPolicyError);
    } finally {
      ev8.dispose();
    }

    // UTF-16LE BOM + "e\u0301 @name"
    const utf16Le = new Uint8Array([
      0xff, 0xfe, 0x65, 0x00, 0x01, 0x03, 0x20, 0x00, 0x40, 0x00, 0x6e, 0x00, 0x61, 0x00, 0x6d, 0x00, 0x65, 0x00,
    ]);
    const evLe = prose.evaluate(utf16Le, { budget, options: opts, encoding: "utf-16-le" });
    try {
      assert.equal(evLe.outcome, OUTCOME_PASS);
      assert.equal(evLe.accepted, "\u00e9 @name");
      assert.deepEqual(evLe.report.consumed_signature, [0, 2]);
      const proj = evLe.projectSpan(8, 18, 1024);
      assert.equal(proj.kind, PROJECTION_EXACT);
      assert.deepEqual(proj.span, [3, 8]);
    } finally {
      evLe.dispose();
    }

    // UTF-16BE BOM + "e\u0301 @name"
    const utf16Be = new Uint8Array([
      0xfe, 0xff, 0x00, 0x65, 0x03, 0x01, 0x00, 0x20, 0x00, 0x40, 0x00, 0x6e, 0x00, 0x61, 0x00, 0x6d, 0x00, 0x65,
    ]);
    const evBe = prose.evaluate(utf16Be, { budget, options: opts, encoding: "utf-16-be" });
    try {
      assert.equal(evBe.outcome, OUTCOME_PASS);
      assert.equal(evBe.accepted, "\u00e9 @name");
      assert.deepEqual(evBe.report.consumed_signature, [0, 2]);
      const proj = evBe.projectSpan(8, 18, 1024);
      assert.equal(proj.kind, PROJECTION_EXACT);
      assert.deepEqual(proj.span, [3, 8]);
    } finally {
      evBe.dispose();
    }

    // Embedded NUL bytes preserved when allowed, refused on prose@1.
    const nulBytes = new Uint8Array([0x61, 0x00, 0x62]);
    const evNulOk = allowNul.evaluate(nulBytes, { budget, encoding: "utf-8" });
    try {
      assert.equal(evNulOk.outcome, OUTCOME_PASS);
      assert.equal(evNulOk.accepted, "a\x00b");
    } finally {
      evNulOk.dispose();
    }

    const evNulRef = prose.evaluate(nulBytes, { budget, encoding: "utf-8" });
    try {
      assert.equal(evNulRef.outcome, OUTCOME_REFUSE);
      assert.equal(evNulRef.refusalClass, REFUSAL_RULE);
      assert.deepEqual(evNulRef.refusal.spans, [[1, 2]]);
    } finally {
      evNulRef.dispose();
    }

    // Zero-initialized Budget passes empty input when the policy permits empty, and fails closed
    // with Incomplete(InputBytes) for any non-empty input.
    const zeroProj = new Uint8Array(40);
    assert.equal(zeroProj[0], PROJECTION_INVALID);
    const evEmpty = prose.evaluate("", new Budget());
    try {
      assert.equal(evEmpty.outcome, OUTCOME_PASS);
    } finally {
      evEmpty.dispose();
    }
    const evInc = prose.evaluate("hello", new Budget());
    try {
      assert.equal(evInc.outcome, OUTCOME_INCOMPLETE);
      assert.equal(evInc.exhaustion, EXHAUSTION_INPUT_BYTES);
      assert.equal(evInc.refusal, null);
      assert.throws(
        () => evInc.accepted,
        (err) => err instanceof TextPolicyError && err.status === STATUS_UNSUPPORTED,
      );
    } finally {
      evInc.dispose();
    }

    // Repeated invalid-budget calls must not leak WASM linear memory.
    const memBefore = tp.wasm.memory.buffer.byteLength;
    for (let i = 0; i < 10_000; i += 1) {
      const badBudget = new Budget();
      badBudget.work = -1;
      assert.throws(() => prose.evaluate("a", badBudget), (err) => err instanceof TextPolicyError);
    }
    assert.equal(tp.wasm.memory.buffer.byteLength, memBefore);
  } finally {
    prose.dispose();
    allowNul.dispose();
  }
});

test("label@1 unrestricted multilingual display names and prose@1", () => {
  const label = tp.Policy.compile(LABEL_UNRESTRICTED);
  const prose = tp.Policy.compile(PROSE_UNRESTRICTED);
  const budget = tp.Budget.forMaxInput(4096);

  try {
    for (const sample of ["𠮷田", "محمد", "Kalāʻau", "สวัสดี\u{200B}ครับ"]) {
      const ev = label.evaluate(sample, budget);
      try {
        assert.equal(ev.outcome, OUTCOME_PASS);
        assert.equal(ev.accepted, sample);
      } finally {
        ev.dispose();
      }
    }

    const evTrim = label.evaluate("  Café de Paris  ", budget);
    try {
      assert.equal(evTrim.outcome, OUTCOME_PASS);
      assert.equal(evTrim.accepted, "Café de Paris");
    } finally {
      evTrim.dispose();
    }

    const evProse = prose.evaluate("Hyvää päivää!\r\nKuinka voit?", budget);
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

  const budget = tp.Budget.forMaxInput(65_536);
  const opts = new ReportOptions({
    counts: true,
    findings: 64,
    observations: 64,
    refusedCandidate: true,
    editMap: true,
  });

  const projKindMap = {
    exact: PROJECTION_EXACT,
    ambiguous: PROJECTION_AMBIGUOUS,
    deleted_left: PROJECTION_DELETED_LEFT,
    deleted_right: PROJECTION_DELETED_RIGHT,
    unavailable: PROJECTION_UNAVAILABLE,
  };

  const encoder = new TextEncoder();

  for (const vec of doc.vectors) {
    const vid = vec.id;
    const inp = vec.input;
    const exp = vec.expected;
    const policy = tp.Policy.compile(vec.policy);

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

      const ev = policy.evaluate(inputBytes, { budget, options: opts, encoding });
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

          for (let i = 0; i < (exp.edit_map_projections ?? []).length; i += 1) {
            const p = exp.edit_map_projections[i];
            const proj = ev.projectSpan(p.original[0], p.original[1], 1024);
            assert.equal(proj.kind, projKindMap[p.expected.kind], `${vid}.proj[${i}].kind`);
            if (p.expected.kind === "exact") {
              assert.deepEqual(proj.span, p.expected.span, `${vid}.proj[${i}].span`);
            } else if (p.expected.kind === "ambiguous") {
              assert.deepEqual(proj.span, p.expected.covering, `${vid}.proj[${i}].covering`);
            }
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
        const evStr = policy.evaluate(inp.text, budget, opts);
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
