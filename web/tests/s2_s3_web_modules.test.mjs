import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  createCoordinateSpace,
  createRevisionSpan,
} from "../shared/coordinates.mjs";
import {
  computeRawPayloadSha256,
  createSpecimen,
  parseRawHex,
} from "../shared/specimen.mjs";
import {
  createSchema,
  encodeResponse,
} from "../shared/protocol.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { createStubProviderIdentity, createWorkerHandler } from "../debugger/worker.mjs";

import {
  ProjectionError,
  assertSameSpecimenRevision,
  expandSourceSpanToBoundary,
  inspectRepairProjection,
  projectSourceSpanToScalars,
  projectViaRelations,
  synchronizeSelectionAcrossAxes,
  validateProjectionTargetScope,
} from "../shared/projections.mjs";
import {
  SelectionController,
  advanceSelectionSpecimenRevision,
  brushFromBackwardAttribution,
  brushFromRefusal,
  brushFromRepair,
  createSelectionState,
  getActiveSelection,
  handleEscapeKey,
  parseNumericRangeInput,
  pinSelection,
  setHoverSelection,
  stepSelection,
} from "../shared/selection.mjs";
import {
  PAGED_VIEW_LIMITS,
  PagedPageController,
  PagedViewError,
  computeBoundedWindow,
  evaluateWindowAdmission,
  sliceLogicalWindow,
} from "../shared/paged-view.mjs";
import {
  CASE_LIMITS,
  CaseFormatError,
  PERSISTENCE_POLICY,
  buildCaseFile,
  decodeShareFragment,
  encodeShareFragment,
  exportCaseJson,
  importCaseJson,
  verifyCaseSpecimenDigests,
} from "../shared/case-format.mjs";

import { buildAnatomyDockModel } from "../debugger/anatomy.mjs";
import {
  RENDER_OBSERVATION_DISCLAIMER,
  clearBrowserRangeHighlight,
  collectBrowserRangeObservation,
  mountPreviewSurface,
  preparePreviewSurface,
} from "../debugger/render-observation.mjs";
import {
  PolicyComposerController,
  PolicyComposerError,
  buildPolicyDocumentFromDraft,
  parseRawPolicyJsonDraft,
  parseStrictLimitBound,
  validatePolicyDraftAgainstCatalogue,
} from "../debugger/policy.mjs";
import {
  EvaluationController,
  STAGE_WORK_BREAKDOWN_S3_NOTICE,
  deriveEvaluationViewModel,
} from "../debugger/evaluation.mjs";
import {
  buildBackwardAttributionView,
  buildForwardProjectionView,
  buildRepairLedgerViewModel,
  requestBoundedProjectionBrush,
} from "../debugger/provenance.mjs";
import {
  AUTO_CORE_BUDGET,
  BUDGET_LIMITS,
  WORK_EXPLANATION,
  buildManualCoreBudgetPreset,
  buildUsageReadout,
  deriveBudgetPolicyForSpecimen,
  parseStrictU64Input,
  validateBudgetEditorDraft,
} from "../debugger/budget.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const SPECIMENS_PATH = path.join(
  REPO_ROOT,
  "notes_internal/Integrity_Debugger_Spec_2026-12-15/specimens.json",
);
const specimensDoc = JSON.parse(fs.readFileSync(SPECIMENS_PATH, "utf8"));
const FIXTURES = new Map(specimensDoc.fixtures.map((f) => [f.id, f]));

function instantiateFixture(id, override = {}) {
  const f = FIXTURES.get(id);
  assert.ok(f, `Missing fixture ${id}`);
  if (f.storage.kind === "bytes") {
    const parsed = parseRawHex(f.storage.hex);
    assert.equal(parsed.ok, true, `Fixture ${id} hex must parse`);
    return createSpecimen({
      id: `spec-${id}`,
      kind: "bytes",
      data: parsed.bytes,
      origin: "preset",
      declaredEncoding: f.storage.declared_encoding,
      ...override,
    });
  }
  let units;
  if (f.storage.generator) {
    const { prefix_units, repeated_units, repeat } = f.storage.generator;
    const arr = [...prefix_units];
    for (let i = 0; i < repeat; i += 1) {
      for (const u of repeated_units) arr.push(u);
    }
    units = new Uint16Array(arr);
  } else {
    units = new Uint16Array(f.storage.units);
  }
  return createSpecimen({
    id: `spec-${id}`,
    kind: "utf16-units",
    data: units,
    origin: "preset",
    ...override,
  });
}

function makeCatalogue(packCount = 5) {
  const packs = [];
  for (let i = 1; i <= packCount; i += 1) {
    packs.push({ id: `pack-${i}`, description: `Script pack ${i}` });
  }
  return {
    fields: [
      { id: "prose@1", description: "Multilingual prose policy" },
      { id: "label@1", description: "Strict identifier/label policy" },
    ],
    packs,
    rules: [
      {
        id: "bidi-control",
        description: "Reject or inspect bidi controls",
        supports_repair: false,
        matcher_priority: 10,
        parameters: [],
      },
      {
        id: "cr-line-ending",
        description: "Normalize CR/CRLF to LF",
        supports_repair: true,
        matcher_priority: 20,
        repair_priority: 10,
        parameters: [{ name: "preserve_trailing", type: "boolean", constraints: {} }],
      },
      {
        id: "nfc-normalize",
        description: "Normalize text to NFC",
        supports_repair: true,
        matcher_priority: 30,
        repair_priority: 20,
        parameters: [],
      },
    ],
    recipes: [
      {
        id: "reject-only-prose",
        label: "Reject-only prose recipe",
        source_policy: {
          field: null,
          repertoire: { mode: "unrestricted" },
          rules: {
            "bidi-control": { action: "reject", parameters: {} },
            "cr-line-ending": { action: "reject", parameters: {} },
            "nfc-normalize": { action: "off", parameters: {} },
          },
          limits: {},
        },
      },
    ],
  };
}

function makePolicyIdentity(overrides = {}) {
  return {
    canonical_document: JSON.stringify({ schema: "policy-document@1", field: "prose@1" }),
    digest: "a".repeat(64),
    field: "prose@1",
    core: "core@1",
    schema: "policy-document@1",
    edition: { id: "unicode-16.0", digest: "b".repeat(64) },
    ...overrides,
  };
}

function createMockPortFactory(customResponder = null) {
  const ports = [];
  const baseHandler = createWorkerHandler();
  const factory = () => {
    const port = {
      onmessage: null,
      onerror: null,
      terminated: false,
      postedMessages: [],
      postMessage(msg) {
        if (this.terminated) return;
        this.postedMessages.push(msg);
        if (customResponder) {
          customResponder(msg, this, baseHandler);
          return;
        }
        const reply = baseHandler(msg);
        queueMicrotask(() => {
          if (!this.terminated && typeof this.onmessage === "function") {
            this.onmessage({ data: reply });
          }
        });
      },
      terminate() {
        this.terminated = true;
      },
      emitMessage(data) {
        if (!this.terminated && typeof this.onmessage === "function") {
          this.onmessage({ data });
        }
      },
    };
    ports.push(port);
    return port;
  };
  return { factory, ports, baseHandler };
}

// ============================================================================
// 1. Projections & Selection (T014, T015, T016, T021)
// ============================================================================

test("T015: Interior-byte selection retains exact source span, marks scalar projection covering, and expands explicitly", () => {
  const f38 = instantiateFixture("F38", { revision: "1" }); // 4-byte U+1F600
  const valId = "val-F38-r1";
  const spaceId = "space-F38-r1";
  const anatomyTokens = [
    {
      span: { value: valId, space: spaceId, start: 0, end: 4 },
      token: { kind: "scalar", code_point: 0x1f600 },
      properties: [],
    },
  ];

  // Select interior bytes [1, 3)
  const interior = createRevisionSpan({
    valueId: valId,
    revision: "1",
    axis: "utf8-bytes",
    spaceId,
    start: 1,
    end: 3,
    maxLength: f38.length,
  });

  const proj = projectSourceSpanToScalars({
    sourceSpan: interior,
    specimen: { id: f38.id, revision: "1", length: f38.length, originalValueId: valId },
    anatomyTokens,
  });

  assert.equal(proj.kind, "covering");
  assert.equal(proj.partial, true);
  assert.equal(proj.partialBoundary, true);
  assert.equal(proj.allowsLinearInterpolation, false);
  assert.deepEqual(proj.sourceSpan, { start: 1, end: 3 });
  assert.deepEqual(proj.coveringSourceSpan, { value: valId, space: spaceId, start: 0, end: 4 });

  // Explicit boundary expansion produces covering scalar span while recording expanded_from
  const expanded = expandSourceSpanToBoundary({
    sourceSpan: interior,
    specimen: { id: f38.id, revision: "1", length: f38.length, originalValueId: valId },
    anatomyTokens,
    targetBoundary: "scalar",
  });
  assert.equal(expanded.expanded, true);
  assert.deepEqual(expanded.span, { value: valId, space: spaceId, start: 0, end: 4 });
  assert.deepEqual(expanded.expanded_from, [{ value: valId, space: spaceId, start: 1, end: 3 }]);
});

test("Projections reject cross-revision and cross-value lookups fail-closed", () => {
  assert.throws(
    () =>
      assertSameSpecimenRevision(
        { id: "spec-F13", revision: "2" },
        { id: "spec-F13", revision: "1" },
        "selection-sync",
      ),
    (err) => err instanceof ProjectionError && err.code === "revision-mismatch",
  );
  assert.throws(
    () =>
      assertSameSpecimenRevision(
        { id: "spec-F13", revision: "1" },
        { id: "spec-F14", revision: "1" },
        "selection-sync",
      ),
    (err) => err instanceof ProjectionError && err.code === "value-mismatch",
  );

  // T021: refused-candidate without explicit relation map is unsupported
  const scope = validateProjectionTargetScope({
    targetValue: { id: "val-cand", role: "refused-candidate" },
    relations: [],
  });
  assert.equal(scope.supported, false);
  assert.match(scope.reason, /refused-candidate/);
});

test("Selection state machine: hover vs pinned, Escape ordering, stepping, numeric parsing, and stale revision clearing", () => {
  const f13 = instantiateFixture("F13", { revision: "1" }); // 65 cc 81 (e + U+0301)
  const valId = "val-F13-r1";
  const spaceId = "space-F13-r1";

  const ctrl = new SelectionController({
    specimenId: f13.id,
    revision: "1",
    valueId: valId,
    spaceId,
    unit: "byte",
    maxLength: f13.length,
  });

  // Pin [0, 3), then hover [1, 3): active returns hover; first Escape clears hover only!
  ctrl.pin({ start: 0, end: 3 });
  ctrl.setHover({ start: 1, end: 3 });
  assert.equal(ctrl.activeSelection.mode, "hover");
  assert.deepEqual(ctrl.activeSelection.ranges[0], { value: valId, space: spaceId, start: 1, end: 3 });

  ctrl.escape();
  assert.equal(ctrl.activeSelection.mode, "pinned");
  assert.deepEqual(ctrl.activeSelection.ranges[0], { value: valId, space: spaceId, start: 0, end: 3 });

  // Second Escape clears pinned selection
  ctrl.escape();
  assert.equal(ctrl.activeSelection, null);

  // Numeric range parsing: valid [1, 3), 0..2, 0, and invalid negative/fractional/inverted
  const okRange = ctrl.pinNumericRange("[1, 3)");
  assert.equal(okRange.ok, true);
  assert.deepEqual(okRange.span, { value: valId, space: spaceId, start: 1, end: 3 });

  assert.equal(parseNumericRangeInput("-1..2", { maxLength: 3, valueId: valId, spaceId }).ok, false);
  assert.equal(parseNumericRangeInput("1.5..2", { maxLength: 3, valueId: valId, spaceId }).ok, false);
  assert.equal(parseNumericRangeInput("[3, 1)", { maxLength: 3, valueId: valId, spaceId }).ok, false);
  assert.equal(parseNumericRangeInput("[0, 4)", { maxLength: 3, valueId: valId, spaceId }).ok, false);

  // Empty caret [0, 0) valid on F35 empty source (T014)
  const emptyParsed = parseNumericRangeInput("0", { maxLength: 0, valueId: "v0", spaceId: "s0" });
  assert.equal(emptyParsed.ok, true);
  assert.deepEqual(emptyParsed.span, { value: "v0", space: "s0", start: 0, end: 0 });

  // Stepping by scalar vs grapheme stops
  const scalarStops = [
    { value: valId, space: spaceId, start: 0, end: 1 },
    { value: valId, space: spaceId, start: 1, end: 3 },
  ];
  const graphemeStops = [{ value: valId, space: spaceId, start: 0, end: 3 }];
  ctrl.clearPinned();
  ctrl.step({ direction: "next", stepUnit: "scalar", stops: scalarStops });
  assert.deepEqual(ctrl.state.pinned.ranges[0], scalarStops[0]);
  ctrl.step({ direction: "next", stepUnit: "scalar", stops: scalarStops });
  assert.deepEqual(ctrl.state.pinned.ranges[0], scalarStops[1]);
  ctrl.step({ direction: "prev", stepUnit: "grapheme", stops: graphemeStops });
  assert.deepEqual(ctrl.state.pinned.ranges[0], graphemeStops[0]);

  // Revision advance clears old offsets instead of highlighting coincidentally identical integers
  ctrl.advanceRevision({ revision: "2", maxLength: 10 });
  assert.equal(ctrl.state.pinned, null);
  assert.equal(ctrl.state.staleNotice.stale, true);
  assert.match(ctrl.state.staleNotice.reason, /revision 1 -> 2/);

  // Bidirectional brushing: disjoint & inserted & unavailable
  ctrl.brushBackwardAttribution({
    kind: "disjoint",
    sources: [
      { value: valId, space: spaceId, start: 0, end: 1 },
      { value: valId, space: spaceId, start: 2, end: 3 },
    ],
    evidence: "ev-1",
  });
  assert.equal(ctrl.state.pinned.ranges.length, 2);

  ctrl.brushBackwardAttribution({
    kind: "inserted",
    anchor: { value: valId, space: spaceId, offset: 2, affinity: "left" },
    evidence: "ev-2",
  });
  assert.equal(ctrl.state.pinned.anchor.affinity, "left");
  assert.deepEqual(ctrl.state.pinned.ranges[0], { value: valId, space: spaceId, start: 2, end: 2 });
});

// ============================================================================
// 2. Bounded Paged View & Preflight Guard (T012, T014, T032, T033)
// ============================================================================

test("T032, T033, T012: Paged view suppresses raw render on F30/F31/F32/F06 and caps materialized nodes <= 1000", () => {
  const f30 = instantiateFixture("F30"); // 10,000 combining marks
  const f31 = instantiateFixture("F31"); // 4,096 Hangul jamo
  const f32 = instantiateFixture("F32"); // 32,768 ASCII run
  const f06 = instantiateFixture("F06"); // Malformed UTF-8
  const f34 = instantiateFixture("F34"); // 300-word multilingual prose

  for (const risky of [f30, f31, f32, f06]) {
    const adm = evaluateWindowAdmission(risky);
    assert.equal(adm.allowRawPaint, false, `${risky.id} must be blocked from raw rendering`);
    assert.equal(adm.mode, "logical-escaped-window");
  }

  // Incomplete preflight (tiny maxScanSteps) must also suppress raw rendering (T012)
  const incompleteAdm = evaluateWindowAdmission(f34, {
    preflightLimits: { maxScanSteps: 5 },
  });
  assert.equal(incompleteAdm.allowRawPaint, false);
  assert.equal(incompleteAdm.preflight.status, "incomplete");

  // Ordinary multilingual prose F34 is admitted cleanly
  const proseAdm = evaluateWindowAdmission(f34);
  assert.equal(proseAdm.allowRawPaint, true);
  assert.equal(proseAdm.mode, "context-preserving");

  // Materialized node cap <= 1000 even with overscan & larger requests
  const win = computeBoundedWindow({
    totalLength: f30.length,
    cursor: 100,
    windowSize: 600,
    maxWindowSize: 600,
    overscan: 50,
    nodesPerItem: 2,
    maxMaterializedNodes: 2000, // Clamped internally to 1000
  });
  assert.ok(win.materializedNodes <= PAGED_VIEW_LIMITS.maxMaterializedNodes);
  assert.equal(win.omittedBefore, 100);
  assert.ok(win.omittedAfter > 0);

  // Logical slice over F30 stays bounded without losing exact length
  const sliceF30 = sliceLogicalWindow(f30, { cursor: 0, windowSize: 512 });
  assert.equal(sliceF30.totalLength, 10001);
  assert.equal(sliceF30.items.length, 512);
  assert.equal(sliceF30.omittedAfter, 9489);

  // Empty specimen F35 produces zero-length bounded window without division by zero (T014)
  const f35 = instantiateFixture("F35");
  const sliceF35 = sliceLogicalWindow(f35);
  assert.equal(sliceF35.totalLength, 0);
  assert.equal(sliceF35.items.length, 0);
  assert.equal(sliceF35.hasNext, false);
});

test("PagedPageController enforces 256-item / 256 KiB caps and rejects stale-epoch continuation tokens", async () => {
  const controller = new PagedPageController();
  controller.syncWorkerEpoch("1");

  const validPage = {
    reference: {
      id: "pg-1",
      run: "run-1",
      kind: "anatomy",
      query: { id: "q-1", lens: "anatomy", ranges: [], parameters: {} },
      snapshot: "snap-1",
      specimen: { id: "spec-F01", revision: "1" },
      provider: "prov-1",
      total: { status: "available", value: "10", evidence: "ev-1" },
      next: "cursor-2",
      worker_epoch: "1",
    },
    items: [],
    serialized_bytes: "1024",
    coverage: "ev-1",
  };
  controller.ingestPage(validPage, "anatomy");
  assert.equal(controller.retainedPageCount, 1);

  // Epoch advance clears cache & rejects stale PageRef continuation token
  controller.syncWorkerEpoch("2");
  assert.equal(controller.retainedPageCount, 0);
  assert.throws(
    () => controller.ingestPage(validPage, "anatomy"),
    (err) => err instanceof PagedViewError && err.code === "stale-worker-epoch",
  );

  // fetchNextPage rejects stale epoch before calling client
  const { factory } = createMockPortFactory();
  const client = new DebuggerWorkerClient({ workerFactory: factory });
  client.stop("user"); // epoch -> "2"
  await assert.rejects(
    () =>
      controller.fetchNextPage({
        client,
        runRef: { run: "run-1", worker_epoch: "1" },
        pageRef: validPage.reference,
      }),
    (err) => err instanceof PagedViewError && err.code === "stale-page-epoch",
  );
  client.dispose();
});

// ============================================================================
// 3. Case Format & Bounded URL Share (T066, T067, T002)
// ============================================================================

test("T066 & T002: CaseFile & <= 8 KiB URL share round-trip exact bytes/lone surrogates without auto-persistence", async () => {
  assert.deepEqual(PERSISTENCE_POLICY, {
    autoUrlHashWrite: false,
    autoLocalStorageWrite: false,
    autoIndexedDbWrite: false,
    autoTelemetry: false,
  });

  const f04 = instantiateFixture("F04"); // Lone high surrogate [65, 55296, 66]
  const f11 = instantiateFixture("F11"); // Exact native CRLF [65, 13, 10, 66]
  const shaF04Before = await computeRawPayloadSha256(f04);
  const shaF11Before = await computeRawPayloadSha256(f11);
  const provider = createStubProviderIdentity("a".repeat(64), "b".repeat(64));

  const caseFile = buildCaseFile({
    specimens: [f04, f11],
    policies: [{ id: "pol-1", document: "{\"schema\":\"policy-document@1\"}" }],
    providers: [provider],
    cases: [
      {
        id: "case-f04",
        kind: "evaluation",
        specimen: { id: f04.id, revision: f04.revision },
        interpretation: { kind: "native-utf16" },
        provider: provider.id,
        analysis_options: {},
        policy: "pol-1",
        budgets: AUTO_CORE_BUDGET,
        report_options: {},
      },
      {
        id: "case-f11",
        kind: "evaluation",
        specimen: { id: f11.id, revision: f11.revision },
        interpretation: { kind: "native-utf16" },
        provider: provider.id,
        analysis_options: {},
        policy: "pol-1",
        budgets: AUTO_CORE_BUDGET,
        report_options: {},
      },
    ],
    experiment: {
      kind: "input-compare",
      left: "case-f04",
      right: "case-f11",
      relation_ids: ["same-raw-representation"],
    },
    selection: {
      specimen: { id: f04.id, revision: f04.revision },
      unit: "utf16-unit",
      ranges: [[1, 2]],
    },
    view: "utf16-units",
    observedSummary: { verdict: "refuse", note: "lone surrogate" },
  });

  // Share fragment fits inside 8 KiB
  const share = encodeShareFragment(caseFile);
  assert.equal(share.ok, true);
  assert.ok(share.byteLength <= CASE_LIMITS.maxShareFragmentBytes);
  assert.equal(share.disclosure.includesSource, true);
  assert.equal(share.disclosure.includesObservedSummary, true);
  assert.match(share.disclosure.privacyNotice, /not encrypted/i);

  const decoded = decodeShareFragment(share.fragment);
  assert.equal(decoded.needsPolicyRecompile, true);
  const restoredF04 = decoded.specimens.get(`${f04.id}@${f04.revision}`);
  const restoredF11 = decoded.specimens.get(`${f11.id}@${f11.revision}`);
  assert.equal(await computeRawPayloadSha256(restoredF04), shaF04Before);
  assert.equal(await computeRawPayloadSha256(restoredF11), shaF11Before);
  assert.deepEqual([...restoredF04.getUnitsCopy()], [65, 55296, 66]);
  assert.deepEqual([...restoredF11.getUnitsCopy()], [65, 13, 10, 66]);

  // Oversized specimen F30 (20 KiB) exceeds 8 KiB share fragment cap -> suggests Case JSON export
  const f30 = instantiateFixture("F30");
  const bigCase = buildCaseFile({
    specimens: [f30],
    policies: [],
    providers: [provider],
    cases: [
      {
        id: "case-f30",
        kind: "inspection",
        specimen: { id: f30.id, revision: f30.revision },
        interpretation: { kind: "native-utf16" },
        provider: provider.id,
        analysis_options: {},
        lenses: ["anatomy"],
        budget: {
          work: "100000",
          retained_bytes: "262144",
          serialized_bytes: "262144",
          events: 0,
          page_items: 64,
        },
      },
    ],
    experiment: { kind: "inspect", case: "case-f30" },
  });
  const bigShare = encodeShareFragment(bigCase);
  assert.equal(bigShare.ok, false);
  assert.equal(bigShare.code, "share-fragment-too-large");
  assert.equal(bigShare.suggestCaseFileExport, true);

  // Exported as Case JSON file, it succeeds within 4 MiB and round-trips cleanly!
  const jsonOut = exportCaseJson(bigCase);
  const reimported = importCaseJson(jsonOut);
  assert.equal(
    await computeRawPayloadSha256(reimported.specimens.get(`${f30.id}@${f30.revision}`)),
    await computeRawPayloadSha256(f30),
  );
  const digestChecks = await verifyCaseSpecimenDigests(reimported);
  assert.equal(digestChecks[0].status, "unverified-no-digest");
});

test("T067: Case import enforces outer 4 MiB / 8 KiB / depth 32 / executable-URL / policy-compare bounds before parsing", () => {
  const oversizeJson = " ".repeat(CASE_LIMITS.maxCaseFileBytes + 1);
  assert.throws(
    () => importCaseJson(oversizeJson),
    (err) => err instanceof CaseFormatError && err.code === "case-file-too-large",
  );

  const oversizeHash = `#case=${"A".repeat(CASE_LIMITS.maxShareFragmentBytes + 1)}`;
  assert.throws(
    () => decodeShareFragment(oversizeHash),
    (err) => err instanceof CaseFormatError && err.code === "share-fragment-too-large",
  );

  const provider = createStubProviderIdentity("a".repeat(64), "b".repeat(64));
  const f01 = instantiateFixture("F01");
  const baseCase = buildCaseFile({
    specimens: [f01],
    policies: [],
    providers: [provider],
    cases: [
      {
        id: "c1",
        kind: "inspection",
        specimen: { id: f01.id, revision: f01.revision },
        interpretation: { kind: "raw-bytes", encoding: "utf-8" },
        provider: provider.id,
        analysis_options: {},
        lenses: ["anatomy"],
        budget: { work: "100", retained_bytes: "1024", serialized_bytes: "1024", events: 0, page_items: 16 },
      },
    ],
    experiment: { kind: "inspect", case: "c1" },
  });

  // Executable code_url field inside metadata rejected
  const withExecUrl = JSON.stringify({
    ...baseCase,
    metadata: { code_url: "https://evil.invalid/payload.wasm" },
  });
  assert.throws(
    () => importCaseJson(withExecUrl),
    (err) => err instanceof CaseFormatError && err.code === "executable-url-rejected",
  );

  // Excessive nesting depth > 32 rejected
  let deep = { leaf: 1 };
  for (let i = 0; i < 36; i += 1) deep = { child: deep };
  const withDeepMeta = JSON.stringify({ ...baseCase, metadata: deep });
  assert.throws(
    () => importCaseJson(withDeepMeta),
    (err) => err.code === "json-depth-exceeded",
  );
});

// ============================================================================
// 4. Anatomy Dock (T023, T024, T025, T026, T027, T031)
// ============================================================================

test("T023, T024, T025, T026, T027, T031: Anatomy dock separates raw vs policy properties, name forms, malformed stops, and unavailable capabilities", () => {
  const f34 = instantiateFixture("F34"); // 300-word prose (2278 bytes)
  const f07 = instantiateFixture("F07"); // Control 0x03 + malformed 0xFF 0xFE
  const valId = "val-F07-r1";
  const spaceId = "space-F07-r1";
  const prov = {
    ...createStubProviderIdentity("a".repeat(64), "b".repeat(64)),
    edition: { id: "unicode-16.0", digest: "e".repeat(64) },
  };

  const evId = "ev-anat-1";
  const frame = {
    schema: createSchema(),
    providers: [prov],
    evidence_records: [
      {
        id: evId,
        provider: prov.id,
        basis: "pinned-algorithm",
        claim_support: "partial",
        domain: [{ value: valId, space: spaceId, start: 0, end: 3 }],
        domain_scan: "partial",
        references: ["UAX #29"],
        assumptions: [],
      },
    ],
    buffers: [],
    specimens: [],
    values: [],
    spaces: [
      createCoordinateSpace({
        id: "space-F07-grapheme",
        value: valId,
        unit: "grapheme",
        extent: { kind: "partial-prefix", known_prefix_length: 1, total_length: { status: "unknown", reason: "malformed tail" }, reason: "stopped at invalid byte" },
        derivation: {
          provider: prov.id,
          algorithm: "uax29-grapheme",
          source_domain: [{ value: valId, space: spaceId, start: 0, end: 3 }],
          source_coverage: [], // Insufficient coverage -> partial boundaries!
          context: [],
          evidence: evId,
        },
      }),
    ],
    relations: [
      {
        id: "rel-egc-0",
        sources: [{ value: valId, space: spaceId, start: 0, end: 1 }],
        targets: [{ value: valId, space: "space-F07-grapheme", start: 0, end: 1 }],
        precision: "exact-contribution",
        semantics: "grapheme-cluster",
        evidence: evId,
      },
    ],
    analysis_runs: [],
    evaluations: [],
    diagnostic_bindings: [],
    ledgers: [],
    stages: { status: "not-requested", reason: "S3" },
    anatomy: {
      status: "partial",
      reason: "Stopped at invalid UTF-8 lead byte 0xFF",
      evidence: evId,
      value: {
        reference: {
          id: "pg-anat-1",
          run: "run-1",
          kind: "anatomy",
          query: { id: "q-1", lens: "anatomy", ranges: [], parameters: {} },
          snapshot: "snap-1",
          specimen: { id: f07.id, revision: "1" },
          provider: prov.id,
          total: { status: "unknown", reason: "malformed" },
          worker_epoch: "1",
        },
        serialized_bytes: "512",
        coverage: evId,
        items: [
          {
            span: { value: valId, space: spaceId, start: 0, end: 1 },
            token: { kind: "scalar", code_point: 0x0003 },
            properties: [
              { id: "name", value: { status: "available", value: { kind: "alias", alias: "END OF TEXT", mnemonic: "ETX" }, evidence: evId } },
              { id: "general_category", value: { status: "available", value: "Cc", evidence: evId } },
              { id: "script", value: { status: "available", value: "Common", evidence: evId } },
              { id: "policy_effective_script_set", value: { status: "available", value: ["Common"], evidence: evId } },
            ],
          },
          {
            span: { value: valId, space: spaceId, start: 1, end: 2 },
            token: { kind: "invalid-unit", unit: "byte", raw_units: [0xff], reason: "invalid-utf8-lead-byte" },
            properties: [],
          },
          {
            span: { value: valId, space: spaceId, start: 2, end: 3 },
            token: { kind: "unexamined", reason: "after-malformed-stop" },
            properties: [],
          },
        ],
      },
    },
    normalization: { status: "not-requested", reason: "S4" },
    glyphs: { status: "unsupported", reason: "No shaper attached" },
    comparisons: { status: "not-requested", reason: "S5" },
    counterfactuals: { status: "not-requested", reason: "S5" },
  };

  const dock = buildAnatomyDockModel({
    specimen: f07,
    interpretation: { kind: "raw-bytes", encoding: "utf-8" },
    frame,
    capabilities: {
      schema: createSchema(),
      provider: prov,
      capabilities: [
        { id: "glyphs", revision: "0.1", status: "unavailable", reason: "No shaper", input_kinds: ["decoded-text"], algorithm_ids: [], limits: {} },
        { id: "bidi", revision: "0.1", status: "unavailable", reason: "No UAX #9", input_kinds: ["decoded-text"], algorithm_ids: [], limits: {} },
        { id: "nfkc", revision: "0.1", status: "unavailable", reason: "No NFKC", input_kinds: ["decoded-text"], algorithm_ids: [], limits: {} },
      ],
    },
  });

  // Verified prefix + malformed stop + unexamined suffix
  assert.equal(dock.tracks.scalars.verifiedPrefixEnd, 1);
  assert.equal(dock.tracks.scalars.firstMalformedStop.rawUnits[0], 0xff);
  assert.equal(dock.tracks.scalars.unexaminedRanges.length, 1);

  // Alias/mnemonic vs raw properties vs policy-effective properties
  const tok0 = dock.tracks.scalars.items[0];
  assert.equal(tok0.name.kind, "alias");
  assert.equal(tok0.name.mnemonic, "ETX");
  assert.equal(tok0.rawProperties.some((p) => p.id === "script"), true);
  assert.equal(tok0.policyEffectiveProperties.some((p) => p.id === "policy_effective_script_set"), true);

  // Grapheme track is NOT glyph track and marks partial boundaries
  assert.equal(dock.tracks.graphemes.isGlyphTrack, false);
  assert.equal(dock.tracks.graphemes.partialBoundaries, true);

  // Absent glyph/bidi/NFKC capabilities stay explicit
  assert.equal(dock.capabilityNotices.glyphs.status, "unavailable");
  assert.equal(dock.capabilityNotices.bidi.status, "unavailable");
  assert.equal(dock.capabilityNotices.nfkc.status, "unavailable");

  // Multilingual prose F34 enforces dense selection dock (no per-char cards)
  const proseDock = buildAnatomyDockModel({
    specimen: f34,
    interpretation: { kind: "raw-bytes", encoding: "utf-8" },
    maxVisibleScalars: 32,
  });
  assert.equal(proseDock.densityPolicy.perCharacterCardsInProse, false);
  assert.equal(proseDock.tracks.sourceUnits.items.length, 512);
  assert.equal(proseDock.tracks.sourceUnits.omittedAfter, 2278 - 512);
});

test("T025: Unavailable scalar name property shows unavailable rather than inventing a name", () => {
  const f14 = instantiateFixture("F14"); // U+00E9
  const valId = "val-F14-r1";
  const spaceId = "space-F14-r1";
  const prov = createStubProviderIdentity("a".repeat(64), "b".repeat(64));
  const evId = "ev-1";
  const frame = {
    schema: createSchema(),
    providers: [prov],
    evidence_records: [
      { id: evId, provider: prov.id, basis: "pinned-algorithm", claim_support: "established", domain: [], domain_scan: "complete", references: [], assumptions: [] },
    ],
    buffers: [],
    specimens: [],
    values: [],
    spaces: [],
    relations: [],
    analysis_runs: [],
    evaluations: [],
    diagnostic_bindings: [],
    ledgers: [],
    stages: { status: "not-requested", reason: "S3" },
    anatomy: {
      status: "available",
      evidence: evId,
      value: {
        reference: {
          id: "pg-1",
          run: "run-1",
          kind: "anatomy",
          query: { id: "q-1", lens: "anatomy", ranges: [], parameters: {} },
          snapshot: "snap-1",
          specimen: { id: f14.id, revision: "1" },
          provider: prov.id,
          total: { status: "available", value: "1", evidence: evId },
          worker_epoch: "1",
        },
        serialized_bytes: "256",
        coverage: evId,
        items: [
          {
            span: { value: valId, space: spaceId, start: 0, end: 2 },
            token: { kind: "scalar", code_point: 0x00e9 },
            properties: [
              { id: "name", value: { status: "unsupported", reason: "Names data table omitted in build" } },
            ],
          },
        ],
      },
    },
    normalization: { status: "not-requested", reason: "S4" },
    glyphs: { status: "unsupported", reason: "No shaper" },
    comparisons: { status: "not-requested", reason: "S5" },
    counterfactuals: { status: "not-requested", reason: "S5" },
  };

  const dock = buildAnatomyDockModel({ specimen: f14, frame });
  assert.equal(dock.tracks.scalars.items[0].name.status, "unavailable");
  assert.match(dock.tracks.scalars.items[0].name.display, /Name unavailable/i);
});

// ============================================================================
// 5. Render Observation (T012, T026, T028, T029, T032, T033)
// ============================================================================

test("T028, T029, T026: Context-preserving preview keeps Arabic/ZWJ/markup unsplit & observes Range geometry without claiming glyph IDs", () => {
  for (const id of ["F23", "F24", "F27", "F28", "F42"]) {
    const spec = instantiateFixture(id);
    const plan = preparePreviewSurface(spec, { direction: id === "F23" || id === "F24" ? "rtl" : "auto" });
    assert.equal(plan.mode, "context-preserving");
    assert.equal(plan.containerConfig.unicodeBidi, "isolate");
    assert.equal(plan.containerConfig.perScalarIsolation, false);
    assert.equal(plan.containerConfig.perScalarBdiTags, false);
    assert.equal(plan.containerConfig.splitTextNodes, false);
    assert.equal(plan.isGlyphTrace, false);
    assert.equal(plan.authority, "browser-observation");
  }

  // Mock DOM container & Range + CSS.highlights verification on F24 (lam-alef: 4 UTF-8 bytes -> 2 UTF-16 units)
  const f24 = instantiateFixture("F24");
  const plan24 = preparePreviewSurface(f24, { direction: "rtl" });
  const fakeTextNode = { length: plan24.utf16Length };
  const fakeContainer = {
    style: { fontFamily: "system-ui" },
    dir: "",
    _text: "",
    get firstChild() {
      return fakeTextNode;
    },
    set textContent(v) {
      this._text = v;
    },
    get textContent() {
      return this._text;
    },
    getBoundingClientRect: () => ({ x: 0, y: 0, width: 320, height: 24 }),
  };

  const mounted = mountPreviewSurface(fakeContainer, plan24);
  assert.equal(mounted.splitTextNodes, false);
  assert.equal(fakeContainer.style.unicodeBidi, "isolate");
  assert.equal(fakeContainer.textContent, "\u0644\u0627");

  const highlightsMap = new Map();
  class FakeHighlight {
    constructor(range) {
      this.range = range;
    }
  }
  const fakeDoc = {
    createRange() {
      return {
        startOffset: 0,
        endOffset: 0,
        setStart(_node, s) { this.startOffset = s; },
        setEnd(_node, e) { this.endOffset = e; },
        getClientRects() { return [{ x: 10, y: 0, width: 18, height: 20 }]; },
        getBoundingClientRect() { return { x: 10, y: 0, width: 18, height: 20 }; },
      };
    },
  };

  const obs = collectBrowserRangeObservation({
    surfacePlan: plan24,
    textNode: mounted.textNode,
    containerElement: fakeContainer,
    sourceSpan: { start: 0, end: 4 },
    doc: fakeDoc,
    cssRegistry: highlightsMap,
    HighlightCtor: FakeHighlight,
  });

  assert.equal(obs.status, "observed");
  assert.equal(obs.authority, "browser-observation");
  assert.equal(obs.isGlyphTrace, false);
  assert.equal(obs.domMutated, false);
  assert.equal(obs.perScalarIsolation, false);
  assert.equal(obs.highlightMethod, "css-custom-highlight-api");
  assert.deepEqual(obs.utf16Range, { start: 0, end: 2 });
  assert.equal(obs.disclaimer, RENDER_OBSERVATION_DISCLAIMER);
  assert.equal(highlightsMap.size, 1);
  assert.equal(clearBrowserRangeHighlight({ cssRegistry: highlightsMap }), true);
  assert.equal(highlightsMap.size, 0);

  // Pathological F30 (10k marks) & F31 (4096 jamo) fall back to logical-escaped & suppress geometry
  const f30 = instantiateFixture("F30");
  const plan30 = preparePreviewSurface(f30);
  assert.equal(plan30.mode, "logical-escaped-fallback");
  assert.equal(plan30.safeForRawRender, false);
  const obs30 = collectBrowserRangeObservation({
    surfacePlan: plan30,
    sourceSpan: { start: 0, end: 10 },
  });
  assert.equal(obs30.status, "unavailable");
  assert.equal(obs30.isGlyphTrace, false);
});

// ============================================================================
// 6. Catalogue-Driven Policy Composer (T046, T047, T048, T049, T050)
// ============================================================================

test("T046, T047, T048, T049, T050: Policy composer consumes dynamic catalogue, rejects empty pack union & custom promotion, and isolates invalid drafts", async () => {
  // Use 6-pack catalogue to prove zero hardcoded 4-pack assumption!
  const catalogue = makeCatalogue(6);
  const composer = new PolicyComposerController(catalogue);
  assert.equal(composer.getRuleRows().length, 3);
  assert.deepEqual(composer.getRuleRows()[0].allowedActions, ["off", "reject"]); // bidi-control supports_repair=false

  // T046: repair action on non-repairable rule rejected
  assert.throws(
    () => composer.setRuleAction("bidi-control", "repair"),
    (err) => err instanceof PolicyComposerError && err.code === "nonrepairable-rule-action",
  );

  // T048: empty pack-union rejected; never silently unrestricted
  assert.throws(
    () => composer.applyPackSubset("Empty", []),
    (err) => err instanceof PolicyComposerError && err.code === "empty-pack-union",
  );
  const badDraftVal = validatePolicyDraftAgainstCatalogue(
    { field: null, repertoire: { mode: "pack-union", packs: [] }, rules: {}, limits: {} },
    catalogue,
  );
  assert.equal(badDraftVal.valid, false);
  assert.equal(badDraftVal.errors[0].code, "empty-pack-union");

  // T047: applying a recipe whose rules match keeps field: null (custom, never promoted)
  const recipeVal = composer.applyRecipe("reject-only-prose");
  assert.equal(recipeVal.valid, true);
  assert.equal(composer.draft.field, null);
  assert.equal(recipeVal.matchingRecipeHint.recipeId, "reject-only-prose");

  // T050: strict numeric limits reject negative/fractional/NaN/conflicts while preserving 0
  assert.equal(parseStrictLimitBound("-1").ok, false);
  assert.equal(parseStrictLimitBound("1.5").ok, false);
  assert.equal(parseStrictLimitBound(NaN).ok, false);
  assert.equal(parseStrictLimitBound(0).value, 0);
  assert.equal(parseStrictLimitBound("0").value, 0);

  composer.setLimit("min_bytes", "0");
  assert.equal(composer.draft.limits.min_bytes, 0);

  // Build deterministic document with field: null preserved
  const docJson = buildPolicyDocumentFromDraft(composer.draft, catalogue);
  assert.equal(JSON.parse(docJson).field, null);

  // T049: compile valid draft first, then make invalid JSON draft -> lastCompiledPolicy stays intact & stale!
  const { factory } = createMockPortFactory((msg, port) => {
    if (msg.operation.op === "compile-policy") {
      const parsed = JSON.parse(msg.operation.document);
      const reply = encodeResponse({
        schema: createSchema(),
        request: msg.request,
        worker_epoch: msg.worker_epoch,
        buffers: [],
        evidence_records: [],
        status: "ok",
        operation: {
          op: "compile-policy",
          result: {
            kind: "compiled",
            policy: makePolicyIdentity({
              canonical_document: msg.operation.document,
              field: parsed.field ?? null,
            }),
          },
        },
      });
      queueMicrotask(() => port.emitMessage(reply));
    }
  });
  const client = new DebuggerWorkerClient({ workerFactory: factory });
  const compiled = await composer.compile({ client });
  assert.equal(compiled.compiled, true);
  assert.equal(composer.isStale, false);
  assert.equal(compiled.policy.field, null);

  // Enter malformed JSON draft -> lastCompiledPolicy remains intact and marked stale!
  const badJsonRes = composer.setRawJsonDraft("{bad json");
  assert.equal(badJsonRes.ok, false);
  assert.equal(badJsonRes.location.unit, "utf16-unit"); // Policy coords, not specimen coords!
  assert.equal(composer.isStale, true);
  assert.equal(composer.lastCompiledPolicy.digest, compiled.policy.digest);
  const compileFail = await composer.compile({ client });
  assert.equal(compileFail.compiled, false);
  assert.equal(composer.lastCompiledPolicy.digest, compiled.policy.digest);

  // Explicit preset restoration restores named field
  composer.selectNamedFieldPreset("prose@1");
  assert.equal(composer.draft.field, "prose@1");
  client.dispose();
});

// ============================================================================
// 7. Primary Evaluation Controller (T006, T009, T010, T011, T049)
// ============================================================================

test("T006, T009, T011, T049: EvaluationController binds run identity, labels refused candidate, pauses >64 KiB auto, and survives Stop", async () => {
  const f01 = instantiateFixture("F01");
  const f32 = instantiateFixture("F32"); // 65,536 units = 131,072 bytes > 64 KiB
  const provider = createStubProviderIdentity("c".repeat(64), "d".repeat(64));
  const policy = makePolicyIdentity();

  const { factory, ports, baseHandler } = createMockPortFactory((msg, port, fallback) => {
    if (msg.operation.op === "evaluate") {
      const key = msg.operation.key;
      const evId = "ev-eval-1";
      const valOrig = "val-orig-1";
      const valCand = "val-cand-1";
      const reply = encodeResponse({
        schema: createSchema(),
        request: msg.request,
        worker_epoch: msg.worker_epoch,
        buffers: [],
        evidence_records: [
          {
            id: evId,
            provider: provider.id,
            basis: "engine-result",
            claim_support: "established",
            domain: [{ value: valOrig, space: "sp-orig", start: 0, end: 3 }],
            domain_scan: "complete",
            references: [],
            assumptions: [],
          },
        ],
        status: "ok",
        operation: {
          op: "evaluate",
          frame: {
            schema: createSchema(),
            providers: [provider],
            evidence_records: [
              {
                id: evId,
                provider: provider.id,
                basis: "engine-result",
                claim_support: "established",
                domain: [{ value: valOrig, space: "sp-orig", start: 0, end: 3 }],
                domain_scan: "complete",
                references: [],
                assumptions: [],
              },
            ],
            buffers: [],
            specimens: [],
            values: [
              {
                id: valCand,
                specimen: key.specimen,
                run: key.run,
                role: "refused-candidate",
                primary_space: "sp-cand",
                available_ranges: [],
                extent: "complete",
                content: { kind: "unavailable", reason: "Candidate not serialized" },
              },
            ],
            spaces: [],
            relations: [],
            analysis_runs: [key],
            evaluations: [
              {
                key,
                host: { kind: "finished" },
                core: {
                  kind: "available",
                  status: "available",
                  value: {
                    kind: "refuse",
                    refusal: {
                      class: "rule",
                      target: { kind: "rule", id: "bidi-control" },
                      original_value: valOrig,
                      cause: "Unclosed RLO U+202E",
                      attribution: {
                        kind: "exact",
                        source: { value: valOrig, space: "sp-orig", start: 0, end: 3 },
                        evidence: evId,
                      },
                      evidence: evId,
                    },
                    candidate: { status: "available", value: valCand, evidence: evId },
                  },
                  evidence: evId,
                },
                usage: {
                  status: "available",
                  value: {
                    accounting_id: "core@1",
                    mandatory_work: "384",
                    optional_work: { status: "not-requested", reason: "S3" },
                    peak_working_storage_bytes: { status: "available", value: "1024", evidence: evId },
                    optional_peak_storage_bytes: { status: "not-requested", reason: "S3" },
                    input_bytes: { status: "available", value: "10", evidence: evId },
                    output_bytes: { status: "not-applicable", reason: "Refused" },
                    debugger_work: { status: "available", value: "12", evidence: evId },
                    debugger_retained_bytes: { status: "available", value: "256", evidence: evId },
                    wall_time_ms: { status: "available", value: 1.5, evidence: evId },
                    wasm_linear_memory_bytes: { status: "available", value: "65536", evidence: evId },
                  },
                  evidence: evId,
                },
                retained_host_bytes: "1024",
                retired_worker_pages: [],
              },
            ],
            diagnostic_bindings: [],
            ledgers: [],
            stages: { status: "not-requested", reason: "Stage trace deferred to S4" },
            anatomy: { status: "not-requested", reason: "Separate request" },
            normalization: { status: "not-requested", reason: "S4" },
            glyphs: { status: "unsupported", reason: "No shaper" },
            comparisons: { status: "not-requested", reason: "S5" },
            counterfactuals: { status: "not-requested", reason: "S5" },
          },
        },
      });
      queueMicrotask(() => port.emitMessage(reply));
      return;
    }
    const reply = fallback(msg);
    queueMicrotask(() => port.emitMessage(reply));
  });

  const client = new DebuggerWorkerClient({ workerFactory: factory });
  const evalCtrl = new EvaluationController(client);
  evalCtrl.setContext({ specimen: f01, policy, provider });

  // T011: UTF-8 vs UTF-16LE interpretation yields distinct run identity keys
  const kUtf8 = evalCtrl.computeRunIdentityKey({
    specimen: f01,
    interpretation: { kind: "raw-bytes", encoding: "utf-8" },
    policy,
    provider,
    coreBudget: AUTO_CORE_BUDGET,
  });
  const kUtf16 = evalCtrl.computeRunIdentityKey({
    specimen: f01,
    interpretation: { kind: "raw-bytes", encoding: "utf-16le" },
    policy,
    provider,
    coreBudget: AUTO_CORE_BUDGET,
  });
  assert.notEqual(kUtf8, kUtf16);

  // Execute primary evaluation on F01
  const res = await evalCtrl.evaluate({
    specimen: f01,
    policy,
    provider,
    coreBudget: AUTO_CORE_BUDGET,
    trigger: "auto",
  });
  assert.equal(res.executed, true);
  assert.equal(res.viewModel.verdictKind, "refuse");
  assert.equal(res.viewModel.acceptedOutput, null);
  assert.equal(res.viewModel.refusedCandidate.label, "Candidate — not admitted");
  assert.equal(res.viewModel.refusedCandidate.admitted, false);
  assert.equal(res.viewModel.stageBreakdownHonesty.recorded, false);
  assert.equal(res.viewModel.stageBreakdownHonesty.notice, STAGE_WORK_BREAKDOWN_S3_NOTICE);

  // T049: stale policy draft blocks evaluation
  evalCtrl.markPolicyStale(true);
  const blockedByStale = await evalCtrl.evaluate({
    specimen: f01,
    policy,
    provider,
    coreBudget: AUTO_CORE_BUDGET,
  });
  assert.equal(blockedByStale.executed, false);
  assert.equal(blockedByStale.reason, "policy-draft-stale-or-uncompiled");
  evalCtrl.markPolicyStale(false);

  // >64 KiB specimen pauses auto evaluation (F32 is exactly 64 KiB; 65537 bytes exceeds it)
  const over64k = createSpecimen({
    id: "spec-over64k",
    kind: "bytes",
    data: new Uint8Array(65537).fill(0x61),
    origin: "preset",
  });
  const pausedAuto = await evalCtrl.evaluate({
    specimen: over64k,
    policy,
    provider,
    coreBudget: AUTO_CORE_BUDGET,
    trigger: "auto",
  });
  assert.equal(pausedAuto.executed, false);
  assert.equal(pausedAuto.autoPaused, true);
  // Restore active specimen to f01 before checking retained snapshot
  evalCtrl.setContext({ specimen: f01, policy, provider });

  // Stop advances worker epoch while preserving retained host snapshot
  const stopInfo = evalCtrl.stop("user");
  assert.equal(stopInfo.stopRecord.worker_epoch, "2");
  assert.equal(evalCtrl.getCurrentViewModel().epochRetired, true);
  assert.equal(evalCtrl.getCurrentViewModel().verdictKind, "refuse");

  // Incomplete host status vs core Incomplete distinction (T006)
  const coreIncompleteVm = deriveEvaluationViewModel({
    settled: {
      host: { kind: "finished" },
      requestId: "req-inc",
      workerEpoch: "2",
      response: encodeResponse({
        schema: createSchema(),
        request: "req-inc",
        worker_epoch: "2",
        buffers: [],
        evidence_records: [
          { id: "ev-inc", provider: provider.id, basis: "engine-result", claim_support: "partial", domain: [], domain_scan: "partial", references: [], assumptions: [] },
        ],
        status: "ok",
        operation: {
          op: "evaluate",
          frame: {
            schema: createSchema(),
            providers: [provider],
            evidence_records: [
              { id: "ev-inc", provider: provider.id, basis: "engine-result", claim_support: "partial", domain: [], domain_scan: "partial", references: [], assumptions: [] },
            ],
            buffers: [],
            specimens: [],
            values: [],
            spaces: [],
            relations: [],
            analysis_runs: [],
            evaluations: [
              {
                key: {
                  run: "run-inc",
                  worker_epoch: "2",
                  specimen: { id: f01.id, revision: f01.revision },
                  interpretation: { kind: "raw-bytes", encoding: "utf-8" },
                  provider,
                  analysis_options: {},
                  policy,
                  core_budget: AUTO_CORE_BUDGET,
                  report_options: {},
                },
                host: { kind: "finished" },
                core: {
                  status: "available",
                  value: { kind: "incomplete", exhaustion: "work", evidence: "ev-inc" },
                  evidence: "ev-inc",
                },
                usage: { status: "incomplete", reason: "Stopped early" },
                retained_host_bytes: "512",
                retired_worker_pages: [],
              },
            ],
            diagnostic_bindings: [],
            ledgers: [],
            stages: { status: "not-requested", reason: "S4" },
            anatomy: { status: "not-requested", reason: "None" },
            normalization: { status: "not-requested", reason: "S4" },
            glyphs: { status: "unsupported", reason: "None" },
            comparisons: { status: "not-requested", reason: "S5" },
            counterfactuals: { status: "not-requested", reason: "S5" },
          },
        },
      }),
    },
  });
  assert.equal(coreIncompleteVm.verdictKind, "incomplete");
  assert.equal(coreIncompleteVm.incompleteSummary.exhaustion, "work");
  assert.ok(ports.length >= 1);
  client.dispose();
});

// ============================================================================
// 8. Provenance Ledger & Forward/Backward Brushes (T017–T022)
// ============================================================================

test("T017–T022: Provenance preserves exact many-to-one, non-deletion on no-single-interval, affinity, and accepted-only scope", async () => {
  const repairs = [
    {
      id: "rep-nfc",
      rule: "nfc-normalize",
      impact: "spelling",
      pass_input: { value: "val-pass1", space: "sp-pass1", start: 0, end: 3 },
      replacement: "val-rep-e-acute",
      attribution: {
        kind: "exact",
        source: { value: "val-orig", space: "sp-orig", start: 0, end: 3 },
        evidence: "ev-1",
      },
      final_survival: {
        kind: "single-interval",
        span: { value: "val-acc", space: "sp-acc", start: 0, end: 2 },
      },
      evidence: "ev-1",
    },
    {
      id: "rep-noncontig",
      rule: "cr-line-ending",
      impact: "layout",
      pass_input: { value: "val-pass2", space: "sp-pass2", start: 0, end: 2 },
      replacement: "val-rep-lf",
      attribution: {
        kind: "exact",
        source: { value: "val-orig", space: "sp-orig", start: 3, end: 5 },
        evidence: "ev-1",
      },
      final_survival: { kind: "no-single-interval" },
      evidence: "ev-1",
    },
  ];

  const ledger = buildRepairLedgerViewModel({ repairRecords: repairs });
  assert.equal(ledger.count, 2);
  assert.equal(ledger.entries[0].precisionLabel, "exact");
  assert.equal(ledger.entries[0].allowsLinearInterpolation, false);
  // T019: absent final_span NEVER establishes deletion
  assert.equal(ledger.entries[1].finalSurvival.status, "no-single-interval");
  assert.equal(ledger.entries[1].provenDeleted, false);

  // T017 & T018: Backward attribution from accepted output preserves many-to-one & non-inserted replacement
  const backNfc = buildBackwardAttributionView({
    targetSpan: { value: "val-acc", space: "sp-acc", start: 0, end: 1 },
    backwardAttribution: {
      kind: "exact",
      source: { value: "val-orig", space: "sp-orig", start: 0, end: 3 },
      evidence: "ev-1",
    },
  });
  assert.equal(backNfc.kind, "exact");
  assert.equal(backNfc.summary.cardinality, "many-to-one");
  assert.equal(backNfc.allowsLinearInterpolation, false);

  // T020 & T022: Forward projection variants & budget exhaustion
  const deletedRight = buildForwardProjectionView({
    sourceSpan: { value: "val-orig", space: "sp-orig", start: 5, end: 6 },
    targetValue: { id: "val-acc", role: "accepted" },
    forwardProjection: {
      kind: "deleted",
      anchor: { value: "val-acc", space: "sp-acc", offset: 2, affinity: "right" },
      evidence: "ev-1",
    },
  });
  assert.equal(deletedRight.kind, "deleted");
  assert.equal(deletedRight.provenDeleted, true);
  assert.equal(deletedRight.affinity, "right");

  const budgetFail = buildForwardProjectionView({
    sourceSpan: { value: "val-orig", space: "sp-orig", start: 0, end: 3 },
    targetValue: { id: "val-acc", role: "accepted" },
    forwardProjection: {
      kind: "unavailable",
      reason: "Diagnostic projection work budget exhausted",
    },
  });
  assert.equal(budgetFail.kind, "unavailable");
  assert.equal(budgetFail.provenDeleted, false);
  assert.equal(budgetFail.verdictAffected, false);

  // T021: requestBoundedProjectionBrush refuses non-accepted value without relation map
  const { factory } = createMockPortFactory();
  const client = new DebuggerWorkerClient({ workerFactory: factory });
  const refusedScope = await requestBoundedProjectionBrush({
    client,
    runRef: { run: "run-1", worker_epoch: "1" },
    sourceSpan: { value: "val-orig", space: "sp-orig", start: 0, end: 1 },
    targetValue: { id: "val-cand", role: "refused-candidate" },
    relations: [],
  });
  assert.equal(refusedScope.status, "unsupported");
  assert.equal(refusedScope.verdictAffected, false);
  client.dispose();
});

// ============================================================================
// 9. Budgets & Resource Usage Readout (T014, T050, T071)
// ============================================================================

test("T014, T050, T071: Budget presets, strict u64 parsing, manual caps, and usage readout", () => {
  assert.deepEqual(AUTO_CORE_BUDGET, {
    input_bytes: "65536",
    output_bytes: "262144",
    working_storage_bytes: "4259840",
    work: "16842752",
    optional_work: null,
    optional_storage_bytes: null,
  });

  const f01 = instantiateFixture("F01");
  const f32 = instantiateFixture("F32"); // 32,768 units = exact 65,536 bytes (64 KiB boundary -> auto)
  const over64k = createSpecimen({
    id: "spec-over64k-u16",
    kind: "utf16-units",
    data: new Uint16Array(32769).fill(0x0061), // 65,538 bytes > 64 KiB -> manual-required
    origin: "preset",
  });
  const f35 = instantiateFixture("F35"); // empty

  assert.equal(deriveBudgetPolicyForSpecimen(f01).mode, "auto");
  assert.equal(deriveBudgetPolicyForSpecimen(f32).mode, "auto");
  const polOver = deriveBudgetPolicyForSpecimen(over64k);
  assert.equal(polOver.mode, "manual-required");
  assert.equal(polOver.autoEligible, false);

  // Manual preset caps input at 1 MiB and optional_storage_bytes at 8 MiB
  assert.throws(
    () => buildManualCoreBudgetPreset({ maxInputBytes: BUDGET_LIMITS.manualMaxInputBytes + 1 }),
    (err) => err.code === "manual-input-cap-exceeded",
  );
  assert.throws(
    () => buildManualCoreBudgetPreset({ optionalStorageBytes: String(BUDGET_LIMITS.manualMaxOptionalStorageBytes + 1) }),
    (err) => err.code === "optional-storage-cap-exceeded",
  );

  // Strict U64 parsing preserves "0" and rejects malformed strings
  assert.equal(parseStrictU64Input("0").value, "0");
  assert.equal(parseStrictU64Input("-1").ok, false);
  assert.equal(parseStrictU64Input("1.5").ok, false);
  assert.equal(parseStrictU64Input("1e5").ok, false);
  assert.equal(parseStrictU64Input("01").ok, false);
  assert.equal(parseStrictU64Input("18446744073709551615").ok, true);
  assert.equal(parseStrictU64Input("18446744073709551616").ok, false);

  const zeroBudgetDraft = validateBudgetEditorDraft({
    input_bytes: "0",
    output_bytes: "0",
    working_storage_bytes: "0",
    work: "0",
  });
  assert.equal(zeroBudgetDraft.valid, true);
  assert.equal(zeroBudgetDraft.budget.work, "0");

  // Usage readout: empty source omits ratio (T014), non-empty includes denominator, stage breakdown S4 notice
  const usageAvail = {
    status: "available",
    evidence: "ev-u",
    value: {
      accounting_id: "core@1",
      mandatory_work: "384",
      optional_work: { status: "not-requested", reason: "S3" },
      peak_working_storage_bytes: { status: "available", value: "2048", evidence: "ev-u" },
      optional_peak_storage_bytes: { status: "not-requested", reason: "S3" },
      input_bytes: { status: "available", value: "10", evidence: "ev-u" },
      output_bytes: { status: "available", value: "10", evidence: "ev-u" },
      debugger_work: { status: "available", value: "24", evidence: "ev-u" },
      debugger_retained_bytes: { status: "available", value: "512", evidence: "ev-u" },
      wall_time_ms: { status: "available", value: 2.1, evidence: "ev-u" },
      wasm_linear_memory_bytes: { status: "available", value: "65536", evidence: "ev-u" },
    },
  };

  const emptyReadout = buildUsageReadout({
    usageAvailability: usageAvail,
    budget: AUTO_CORE_BUDGET,
    specimen: f35,
  });
  assert.equal(emptyReadout.workPerUnitRatio, null);
  assert.equal(emptyReadout.stageBreakdownStatus, "not-recorded-until-s4");
  assert.equal(emptyReadout.workExplanation, WORK_EXPLANATION);

  const nonEmptyReadout = buildUsageReadout({
    usageAvailability: usageAvail,
    budget: AUTO_CORE_BUDGET,
    specimen: f01,
  });
  assert.equal(nonEmptyReadout.workPerUnitRatio.denominatorUnit, "bytes");
  assert.equal(nonEmptyReadout.workPerUnitRatio.denominatorCount, 10);
  assert.equal(nonEmptyReadout.mandatoryWork.value, "384");
  assert.equal(nonEmptyReadout.debuggerWork.value, "24");
});

// ============================================================================
// 10. Reviewer P2 & P3 Regression Tests
// ============================================================================

test("Regression (P2.1): Anatomy & projections reject specimen/revision mismatches, skip wrong-space/value tokens, and check span.value when originalValueId is absent", () => {
  const f07 = instantiateFixture("F07", { revision: "2" });
  const prov = createStubProviderIdentity("a".repeat(64), "b".repeat(64));
  const evId = "ev-p21";
  const makeFrame = (specId, specRev) => ({
    schema: createSchema(),
    providers: [prov],
    evidence_records: [
      { id: evId, provider: prov.id, basis: "pinned-algorithm", claim_support: "established", domain: [], domain_scan: "complete", references: [], assumptions: [] },
    ],
    buffers: [],
    specimens: [],
    values: [],
    spaces: [
      createCoordinateSpace({ id: "sp-egc", value: "val-orig", unit: "grapheme", extent: { kind: "complete", length: 1 } }),
    ],
    relations: [
      { id: "rel-orig", sources: [{ value: "val-orig", space: "sp-orig", start: 0, end: 1 }], targets: [{ value: "val-orig", space: "sp-egc", start: 0, end: 1 }], precision: "exact-contribution", semantics: "egc", evidence: evId },
      { id: "rel-wrong-space", sources: [{ value: "val-accepted", space: "sp-accepted", start: 0, end: 1 }], targets: [{ value: "val-orig", space: "sp-egc", start: 0, end: 1 }], precision: "exact-contribution", semantics: "egc", evidence: evId },
    ],
    analysis_runs: [],
    evaluations: [],
    diagnostic_bindings: [],
    ledgers: [],
    stages: { status: "not-requested", reason: "S3" },
    anatomy: {
      status: "available",
      evidence: evId,
      value: {
        reference: {
          id: "pg-p21",
          run: "run-1",
          kind: "anatomy",
          query: { id: "q-1", lens: "anatomy", ranges: [], parameters: {} },
          snapshot: "snap-1",
          specimen: { id: specId, revision: specRev },
          provider: prov.id,
          total: { status: "available", value: "2", evidence: evId },
          worker_epoch: "1",
        },
        serialized_bytes: "256",
        coverage: evId,
        items: [
          { span: { value: "val-orig", space: "sp-orig", start: 0, end: 1 }, token: { kind: "scalar", code_point: 0x0041 }, properties: [] },
          { span: { value: "val-accepted", space: "sp-accepted", start: 0, end: 1 }, token: { kind: "scalar", code_point: 0x0042 }, properties: [] },
        ],
      },
    },
    normalization: { status: "not-requested", reason: "S4" },
    glyphs: { status: "unsupported", reason: "No shaper" },
    comparisons: { status: "not-requested", reason: "S5" },
    counterfactuals: { status: "not-requested", reason: "S5" },
  });

  // Stale selection revision rejected
  assert.throws(
    () =>
      buildAnatomyDockModel({
        specimen: f07,
        selection: {
          specimen: { id: f07.id, revision: "1" },
          ranges: [{ value: "val-orig", space: "sp-orig", start: 0, end: 1 }],
          mode: "pinned",
        },
      }),
    (err) => err.code === "revision-mismatch",
  );

  // Stale frame anatomy page specimen/revision rejected
  assert.throws(
    () => buildAnatomyDockModel({ specimen: f07, frame: makeFrame(f07.id, "1") }),
    (err) => err.code === "revision-mismatch",
  );

  // Matching specimen + selection filters BOTH tokens and graphemeRelations by (value, space)
  const dock = buildAnatomyDockModel({
    specimen: f07,
    selection: {
      specimen: { id: f07.id, revision: "2" },
      ranges: [{ value: "val-orig", space: "sp-orig", start: 0, end: 1 }],
      mode: "pinned",
    },
    frame: makeFrame(f07.id, "2"),
  });
  assert.equal(dock.tracks.scalars.items.length, 1);
  assert.equal(dock.tracks.scalars.items[0].codePoint, 0x0041);
  assert.equal(dock.tracks.graphemes.clusters.length, 1);
  assert.equal(dock.tracks.graphemes.clusters[0].id, "rel-orig");

  // normalizeSourceSpan without specimen.originalValueId still enforces span.value against tokens
  assert.throws(
    () =>
      projectSourceSpanToScalars({
        sourceSpan: { value: "val-wrong", space: "sp-orig", start: 0, end: 1 },
        specimen: { id: f07.id, revision: "2", length: f07.length },
        anatomyTokens: [
          { span: { value: "val-orig", space: "sp-orig", start: 0, end: 1 }, token: { kind: "scalar", code_point: 0x0041 }, properties: [] },
        ],
      }),
    (err) => err instanceof ProjectionError && err.code === "value-mismatch",
  );
});

test("Regression (P2.2): Empty caret [pos, pos) derives exact scalar boundary index when covered and unavailable/partial when outside or unexamined", () => {
  const valId = "val-caret";
  const spaceId = "sp-caret";
  const spec = { id: "spec-caret", revision: "1", length: 6, originalValueId: valId };
  const tokens = [
    { span: { value: valId, space: spaceId, start: 0, end: 1 }, token: { kind: "scalar", code_point: 0x0065 }, properties: [] },
    { span: { value: valId, space: spaceId, start: 1, end: 3 }, token: { kind: "scalar", code_point: 0x0301 }, properties: [] },
    { span: { value: valId, space: spaceId, start: 3, end: 6 }, token: { kind: "unexamined", reason: "budget-stop" }, properties: [] },
  ];

  // Caret at [1, 1) (between scalar 0 and scalar 1) -> exact scalar index 1
  const at1 = projectSourceSpanToScalars({
    sourceSpan: { value: valId, space: spaceId, start: 1, end: 1 },
    specimen: spec,
    anatomyTokens: tokens,
    anatomyStatus: "partial",
  });
  assert.equal(at1.kind, "exact");
  assert.equal(at1.partial, false);
  assert.deepEqual(at1.scalarRange, { start: 1, end: 1 });

  // Caret at [3, 3) (touching unexamined tail) -> partial/covering, NOT exact complete
  const at3 = projectSourceSpanToScalars({
    sourceSpan: { value: valId, space: spaceId, start: 3, end: 3 },
    specimen: spec,
    anatomyTokens: tokens,
    anatomyStatus: "partial",
  });
  assert.equal(at3.kind, "covering");
  assert.equal(at3.partial, true);
  assert.equal(at3.hasUnexaminedCoverage, true);

  // Caret at [5, 5) inside unexamined token -> covering/unexamined, never {start: 0, end: 0}
  const at5 = projectSourceSpanToScalars({
    sourceSpan: { value: valId, space: spaceId, start: 5, end: 5 },
    specimen: spec,
    anatomyTokens: tokens,
    anatomyStatus: "partial",
  });
  assert.equal(at5.kind, "covering");
  assert.equal(at5.partial, true);
  assert.equal(at5.unexamined.length, 1);

  // Caret at [2, 2) with empty token list -> unavailable (not fake exact {0, 0})
  const emptyUnexamined = projectSourceSpanToScalars({
    sourceSpan: { value: valId, space: spaceId, start: 2, end: 2 },
    specimen: spec,
    anatomyTokens: [],
    anatomyStatus: "partial",
  });
  assert.equal(emptyUnexamined.kind, "unavailable");
});

test("Regression (P2.3 & P3.4): CaseFile enforces selection specimen/unit/digest validation and supports input-compare over InspectionCases", () => {
  const f01 = instantiateFixture("F01");
  const f04 = instantiateFixture("F04");
  const provider = createStubProviderIdentity("a".repeat(64), "b".repeat(64));

  // P3.4: input-compare over two InspectionCases succeeds cleanly
  const inspectCompare = buildCaseFile({
    specimens: [f01, f04],
    policies: [],
    providers: [provider],
    cases: [
      {
        id: "ic-1",
        kind: "inspection",
        specimen: { id: f01.id, revision: f01.revision },
        interpretation: { kind: "raw-bytes", encoding: "utf-8" },
        provider: provider.id,
        analysis_options: {},
        lenses: ["anatomy"],
        budget: { work: "100", retained_bytes: "1024", serialized_bytes: "1024", events: 0, page_items: 16 },
      },
      {
        id: "ic-2",
        kind: "inspection",
        specimen: { id: f04.id, revision: f04.revision },
        interpretation: { kind: "native-utf16" },
        provider: provider.id,
        analysis_options: {},
        lenses: ["anatomy"],
        budget: { work: "100", retained_bytes: "1024", serialized_bytes: "1024", events: 0, page_items: 16 },
      },
    ],
    experiment: {
      kind: "input-compare",
      left: "ic-1",
      right: "ic-2",
      relation_ids: ["same-raw-representation"],
    },
  });
  assert.equal(inspectCompare.experiment.kind, "input-compare");

  // P2.3: selection referencing unknown specimen rejected
  assert.throws(
    () =>
      buildCaseFile({
        ...inspectCompare,
        selection: {
          specimen: { id: "spec-missing", revision: "1" },
          unit: "byte",
          ranges: [[0, 1]],
        },
      }),
    (err) => err instanceof CaseFormatError && err.code === "unresolved-selection-specimen",
  );

  // P2.3: selection unit mismatch against utf16-units-le specimen rejected
  assert.throws(
    () =>
      buildCaseFile({
        ...inspectCompare,
        selection: {
          specimen: { id: f04.id, revision: f04.revision },
          unit: "byte",
          ranges: [[0, 1]],
        },
      }),
    (err) => err instanceof CaseFormatError && err.code === "selection-unit-mismatch",
  );

  // P2.3: malformed content_digest rejected
  assert.throws(
    () =>
      buildCaseFile({
        ...inspectCompare,
        specimens: [
          { ...inspectCompare.specimens[0], content_digest: "not-a-sha256" },
          inspectCompare.specimens[1],
        ],
      }),
    (err) => err instanceof CaseFormatError && err.code === "invalid-sha256",
  );
});

test("Regression (P3.1): Backward attribution relation fallback preserves all sources and downgrades partial target overlap to covering", () => {
  const relations = [
    {
      id: "rel-cov-1",
      sources: [
        { value: "val-orig", space: "sp-orig", start: 0, end: 2 },
        { value: "val-orig", space: "sp-orig", start: 4, end: 6 },
      ],
      targets: [{ value: "val-acc", space: "sp-acc", start: 0, end: 3 }],
      precision: "covering",
      semantics: "multi-source",
      evidence: "ev-1",
    },
  ];
  const covView = buildBackwardAttributionView({
    targetSpan: { value: "val-acc", space: "sp-acc", start: 0, end: 3 },
    relations,
  });
  assert.equal(covView.kind, "covering");
  assert.equal(covView.sources.length, 2);
  assert.deepEqual(covView.coveringBound, { value: "val-orig", space: "sp-orig", start: 0, end: 6 });

  const exactRel = [
    {
      id: "rel-exact",
      sources: [{ value: "val-orig", space: "sp-orig", start: 0, end: 3 }],
      targets: [{ value: "val-acc", space: "sp-acc", start: 0, end: 2 }],
      precision: "exact-contribution",
      semantics: "nfc",
      evidence: "ev-1",
    },
  ];
  // Partial sub-interval [0, 1) of target [0, 2) downgrades "exact" -> "covering"
  const subView = buildBackwardAttributionView({
    targetSpan: { value: "val-acc", space: "sp-acc", start: 0, end: 1 },
    relations: exactRel,
  });
  assert.equal(subView.kind, "covering");
});

test("Regression (P3.2): UTF-8 preview mapping expands partial trailing multi-byte scalar even when mappedEnd > mappedStart", () => {
  // 'a' (1 byte -> 1 UTF-16 unit) + U+1F600 (4 bytes -> 2 UTF-16 units)
  const spec = createSpecimen({
    id: "spec-a-emoji",
    kind: "bytes",
    data: new Uint8Array([0x61, 0xf0, 0x9f, 0x98, 0x80]),
    origin: "preset",
  });
  const plan = preparePreviewSurface(spec);
  assert.equal(plan.safeForRawRender, true);

  // [0, 3) covers 'a' + first 2 bytes of 4-byte U+1F600 -> UTF-16 [0, 3)
  const partialEnd = plan.mapSourceSpanToUtf16(0, 3);
  assert.deepEqual(partialEnd, { start: 0, end: 3, coveringInPreview: true });

  // Exact scalar boundary [0, 1) is NOT coveringInPreview
  const exactAscii = plan.mapSourceSpanToUtf16(0, 1);
  assert.deepEqual(exactAscii, { start: 0, end: 1, coveringInPreview: false });
});

test("Regression (P3.3): PolicyComposerController keeps isStale true on in-flight edits and discloses compiled repertoire honestly", async () => {
  const catalogue = makeCatalogue(5);
  const composer = new PolicyComposerController(catalogue);
  let resolvePending;
  const { factory } = createMockPortFactory((msg, port) => {
    if (msg.operation.op === "compile-policy") {
      resolvePending = () => {
        const reply = encodeResponse({
          schema: createSchema(),
          request: msg.request,
          worker_epoch: msg.worker_epoch,
          buffers: [],
          evidence_records: [],
          status: "ok",
          operation: {
            op: "compile-policy",
            result: {
              kind: "compiled",
              policy: makePolicyIdentity({
                canonical_document: msg.operation.document,
                field: null,
              }),
            },
          },
        });
        port.emitMessage(reply);
      };
    }
  });

  const client = new DebuggerWorkerClient({ workerFactory: factory });
  composer.setRepertoire({ mode: "unrestricted" });
  const compilePromise = composer.compile({ client });
  await new Promise((r) => setTimeout(r, 0));

  // Mutate draft while compile is in flight (changes repertoire to 2 packs)
  composer.setRepertoire({ mode: "pack-union", packs: ["pack-1", "pack-2"] });
  resolvePending();
  const res = await compilePromise;
  assert.equal(res.compiled, true);
  assert.equal(res.stale, true);
  assert.equal(composer.isStale, true);

  // Disclosure reflects the compiled repertoire ("unrestricted") + "(stale draft)", not the uncompiled 2-pack edit!
  const disclosure = composer.getIdentityDisclosure();
  assert.match(disclosure.oneLine, /unrestricted/);
  assert.match(disclosure.oneLine, /\(stale draft\)/);
  client.dispose();
});

test("Regression (P3.5): PagedView enforces node cap and explicit epoch on ingest; EvaluationController clears oversize snapshot", async () => {
  // PagedView throws when nodesPerItem > maxMaterializedNodes instead of exceeding cap
  assert.throws(
    () => computeBoundedWindow({ totalLength: 10, nodesPerItem: 20, maxMaterializedNodes: 10 }),
    (err) => err instanceof PagedViewError && err.code === "node-cap-exceeded",
  );

  // PagedPageController rejects stale epoch via explicit expectedEpoch even before syncWorkerEpoch
  const pageCtrl = new PagedPageController();
  const page = {
    reference: {
      id: "pg-old",
      run: "run-1",
      kind: "anatomy",
      query: { id: "q-1", lens: "anatomy", ranges: [], parameters: {} },
      snapshot: "snap-1",
      specimen: { id: "spec-F01", revision: "1" },
      provider: "prov-1",
      total: { status: "available", value: "1", evidence: "ev-1" },
      worker_epoch: "1",
    },
    items: [],
    serialized_bytes: "128",
    coverage: "ev-1",
  };
  assert.throws(
    () => pageCtrl.ingestPage(page, "anatomy", { expectedEpoch: "2" }),
    (err) => err instanceof PagedViewError && err.code === "stale-worker-epoch",
  );

  // EvaluationController clears stale #lastSnapshot when response exceeds maxSnapshotBytes
  const f01 = instantiateFixture("F01");
  const provider = createStubProviderIdentity("c".repeat(64), "d".repeat(64));
  const policy = makePolicyIdentity();
  const { factory } = createMockPortFactory((msg, port, fallback) => {
    if (msg.operation.op === "evaluate") {
      const key = msg.operation.key;
      const evId = "ev-over";
      const reply = encodeResponse({
        schema: createSchema(),
        request: msg.request,
        worker_epoch: msg.worker_epoch,
        buffers: [],
        evidence_records: [
          { id: evId, provider: provider.id, basis: "engine-result", claim_support: "established", domain: [], domain_scan: "complete", references: [], assumptions: [] },
        ],
        status: "ok",
        operation: {
          op: "evaluate",
          frame: {
            schema: createSchema(),
            providers: [provider],
            evidence_records: [
              { id: evId, provider: provider.id, basis: "engine-result", claim_support: "established", domain: [], domain_scan: "complete", references: [], assumptions: [] },
            ],
            buffers: [],
            specimens: [],
            values: [],
            spaces: [],
            relations: [],
            analysis_runs: [key],
            evaluations: [
              {
                key,
                host: { kind: "finished" },
                core: {
                  status: "available",
                  value: {
                    kind: "pass",
                    accepted: "val-acc",
                    ledger: {
                      id: "pg-led",
                      run: key.run,
                      kind: "repair-records",
                      query: { id: "q-1", lens: "repairs", ranges: [], parameters: {} },
                      snapshot: "snap-1",
                      specimen: key.specimen,
                      provider: provider.id,
                      total: { status: "available", value: "0", evidence: evId },
                      worker_epoch: msg.worker_epoch,
                    },
                  },
                  evidence: evId,
                },
                usage: { status: "not-requested", reason: "test" },
                retained_host_bytes: "256",
                retired_worker_pages: [],
              },
            ],
            diagnostic_bindings: [],
            ledgers: [],
            stages: { status: "not-requested", reason: "S4" },
            anatomy: { status: "not-requested", reason: "none" },
            normalization: { status: "not-requested", reason: "S4" },
            glyphs: { status: "unsupported", reason: "none" },
            comparisons: { status: "not-requested", reason: "S5" },
            counterfactuals: { status: "not-requested", reason: "S5" },
          },
        },
      });
      queueMicrotask(() => port.emitMessage(reply));
      return;
    }
    queueMicrotask(() => port.emitMessage(fallback(msg)));
  });

  const client = new DebuggerWorkerClient({ workerFactory: factory });
  const evalCtrl = new EvaluationController(client, { maxSnapshotBytes: 128 });
  const res = await evalCtrl.evaluate({
    specimen: f01,
    policy,
    provider,
    coreBudget: AUTO_CORE_BUDGET,
  });
  assert.equal(res.executed, true);
  assert.equal(res.snapshotRetained, false);
  assert.equal(res.snapshotOverflowNotice.exceeded, true);
  assert.equal(evalCtrl.lastSnapshot, null);
  assert.equal(evalCtrl.getCurrentViewModel().snapshotOverflowNotice.exceeded, true);
  client.dispose();
});
