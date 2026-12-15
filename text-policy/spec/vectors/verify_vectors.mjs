import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const UCD_DIR = fileURLToPath(new URL("../../../bounded-unicode/tools/ucd-18.0.0/", import.meta.url));
const VECTORS_PATH = new URL("vectors.json", import.meta.url);

const MAX_POLICY_INT = 9_007_199_254_740_991;

// RFC 8785 Section 3.2.3: Compare property names as sequences of unsigned 16-bit UTF-16 code units.
function cmpUtf16(a, b) {
    const len = Math.min(a.length, b.length);
    for (let i = 0; i < len; i += 1) {
        const ca = a.charCodeAt(i);
        const cb = b.charCodeAt(i);
        if (ca !== cb) {
            return ca < cb ? -1 : 1;
        }
    }
    if (a.length === b.length) {
        return 0;
    }
    return a.length < b.length ? -1 : 1;
}

function cmpAscii(a, b) {
    const len = Math.min(a.length, b.length);
    for (let i = 0; i < len; i += 1) {
        const ca = a.charCodeAt(i);
        const cb = b.charCodeAt(i);
        assert.ok(ca <= 0x7f && cb <= 0x7f, `non-ASCII ID in ASCII sort: ${JSON.stringify(a)} vs ${JSON.stringify(b)}`);
        if (ca !== cb) {
            return ca < cb ? -1 : 1;
        }
    }
    return a.length - b.length;
}

function escapeJcsString(s) {
    let out = '"';
    for (let i = 0; i < s.length; i += 1) {
        const cu = s.charCodeAt(i);
        if (cu >= 0xd800 && cu <= 0xdbff) {
            assert.ok(
                i + 1 < s.length,
                `InvalidString: unpaired high surrogate at index ${i}`,
            );
            const lo = s.charCodeAt(i + 1);
            assert.ok(
                lo >= 0xdc00 && lo <= 0xdfff,
                `InvalidString: unpaired high surrogate before 0x${lo.toString(16)}`,
            );
            out += s[i] + s[i + 1];
            i += 1;
            continue;
        }
        if (cu >= 0xdc00 && cu <= 0xdfff) {
            throw new Error(`InvalidString: unpaired low surrogate at index ${i}`);
        }
        switch (cu) {
            case 0x22:
                out += '\\"';
                break;
            case 0x5c:
                out += "\\\\";
                break;
            case 0x08:
                out += "\\b";
                break;
            case 0x09:
                out += "\\t";
                break;
            case 0x0a:
                out += "\\n";
                break;
            case 0x0c:
                out += "\\f";
                break;
            case 0x0d:
                out += "\\r";
                break;
            default:
                if (cu < 0x20) {
                    out += `\\u00${cu.toString(16).padStart(2, "0")}`;
                } else {
                    out += s[i];
                }
                break;
        }
    }
    out += '"';
    return out;
}

function serializeJcs(value) {
    if (value === null) {
        return "null";
    }
    if (typeof value === "boolean") {
        return value ? "true" : "false";
    }
    if (typeof value === "string") {
        return escapeJcsString(value);
    }
    if (typeof value === "number") {
        if (
            !Number.isSafeInteger(value) ||
            value < 0 ||
            value > MAX_POLICY_INT ||
            Object.is(value, -0)
        ) {
            throw new Error(`InvalidInteger/IntegerOutOfRange: ${value}`);
        }
        return String(value);
    }
    if (Array.isArray(value)) {
        return `[${value.map((el) => serializeJcs(el)).join(",")}]`;
    }
    if (typeof value === "object") {
        const proto = Object.getPrototypeOf(value);
        assert.ok(proto === Object.prototype || proto === null, "expected plain JSON object");
        const keys = Object.keys(value).sort(cmpUtf16);
        const parts = [];
        for (const k of keys) {
            parts.push(`${escapeJcsString(k)}:${serializeJcs(value[k])}`);
        }
        return `{${parts.join(",")}}`;
    }
    throw new Error(`Unsupported value type: ${typeof value}`);
}

function domainSha256(domainAscii, canonicalStr) {
    const h = crypto.createHash("sha256");
    h.update(Buffer.from(domainAscii, "ascii"));
    h.update(Buffer.from([0x00]));
    h.update(Buffer.from(canonicalStr, "utf8"));
    return h.digest("hex");
}

function firstDiff(expectedStr, actualStr) {
    const eb = Buffer.from(expectedStr, "utf8");
    const ab = Buffer.from(actualStr, "utf8");
    const minLen = Math.min(eb.length, ab.length);
    for (let i = 0; i < minLen; i += 1) {
        if (eb[i] !== ab[i]) {
            return {
                byteIndex: i,
                expectedByte: `0x${eb[i].toString(16).padStart(2, "0")}`,
                actualByte: `0x${ab[i].toString(16).padStart(2, "0")}`,
                expectedContext: eb.subarray(Math.max(0, i - 16), i + 24).toString("utf8"),
                actualContext: ab.subarray(Math.max(0, i - 16), i + 24).toString("utf8"),
            };
        }
    }
    if (eb.length !== ab.length) {
        return {
            byteIndex: minLen,
            expectedLen: eb.length,
            actualLen: ab.length,
        };
    }
    return null;
}

function stagesForAction(action) {
    if (action === "reject") {
        return ["candidate-rejection", "output-rejection"];
    }
    if (action === "repair") {
        return ["repair-input", "output-postcondition"];
    }
    throw new Error(`Invalid action: ${action}`);
}

const FROZEN_FIELD_RULES = {
    "prose@1": [
        { id: "bidi-controls@1", action: "reject" },
        { id: "invisibles@1", action: "reject" },
        { id: "controls-except-lf@1", action: "reject" },
        { id: "tag-payloads@1", action: "reject" },
        { id: "private-use@1", action: "reject" },
        { id: "unassigned@1", action: "reject" },
        { id: "styled-alphanumerics@1", action: "reject" },
        { id: "nonstandard-separators@1", action: "reject" },
        { id: "excessive-marks@1", action: "reject" },
        { id: "detached-marks@1", action: "reject" },
        { id: "mixed-script-words@1", action: "reject" },
        { id: "cr@1", action: "repair" },
        { id: "paste-debris@1", action: "repair" },
        { id: "space-variants@1", action: "repair" },
        { id: "hyphen-variants@1", action: "repair" },
        { id: "non-nfc@1", action: "repair" },
        { id: "line-end-whitespace@1", action: "repair" },
    ],
    "label@1": [
        { id: "bidi-controls@1", action: "reject" },
        { id: "invisibles@1", action: "reject" },
        { id: "controls-except-lf@1", action: "reject" },
        { id: "tag-payloads@1", action: "reject" },
        { id: "private-use@1", action: "reject" },
        { id: "unassigned@1", action: "reject" },
        { id: "styled-alphanumerics@1", action: "reject" },
        { id: "nonstandard-separators@1", action: "reject" },
        { id: "excessive-marks@1", action: "reject" },
        { id: "detached-marks@1", action: "reject" },
        { id: "mixed-script-words@1", action: "reject" },
        { id: "cr@1", action: "repair" },
        { id: "paste-debris@1", action: "repair" },
        { id: "space-variants@1", action: "repair" },
        { id: "hyphen-variants@1", action: "repair" },
        { id: "non-nfc@1", action: "repair" },
        { id: "outer-whitespace@1", action: "repair" },
        { id: "line-breaks@1", action: "reject" },
        { id: "repeated-spaces@1", action: "reject" },
        { id: "blank@1", action: "reject" },
    ],
};

function normalizeRepertoire(rep) {
    if (rep.mode === "unrestricted") {
        assert.equal(rep.packs, undefined, "ConflictingRepertoire: packs in unrestricted");
        return { mode: "unrestricted" };
    }
    if (rep.mode === "packs") {
        const packs = [...new Set(rep.packs)].sort(cmpAscii);
        assert.ok(packs.length > 0, "EmptyPacks");
        return { mode: "packs", packs };
    }
    throw new Error(`Invalid repertoire mode: ${rep.mode}`);
}

function normalizeLimits(limits) {
    if (!limits) {
        return undefined;
    }
    const out = {};
    for (const unit of ["bytes", "scalars", "utf16", "graphemes"]) {
        const b = limits[unit];
        if (!b) continue;
        const unitObj = {};
        if (b.min !== undefined) unitObj.min = b.min;
        if (b.max !== undefined) unitObj.max = b.max;
        if (b.min !== undefined && b.max !== undefined) {
            assert.ok(b.min <= b.max, `ConflictingLimits on ${unit}`);
        }
        if (Object.keys(unitObj).length > 0) {
            out[unit] = unitObj;
        }
    }
    return Object.keys(out).length > 0 ? out : undefined;
}

const FIELD_REQUIRES_PACKS = new Set();

function expandCompactPolicy(compact, installedEditionDigest) {
    assert.equal(compact.schema, 1);
    const repertoire = normalizeRepertoire(compact.repertoire);
    if (FIELD_REQUIRES_PACKS.has(compact.field) && repertoire.mode !== "packs") {
        throw new Error(`IncompatiblePolicy: ${compact.field} requires packs`);
    }
    const rules = FROZEN_FIELD_RULES[compact.field]
        .map((r) => ({ id: r.id, action: r.action, stages: stagesForAction(r.action) }))
        .sort((a, b) => cmpAscii(a.id, b.id));
    const doc = {
        schema: 1,
        semantics: compact.semantics ?? "core@1",
        edition: compact.edition,
        edition_digest: compact.edition_digest ?? installedEditionDigest,
        field: compact.field,
        ingress: {
            mode: compact.ingress?.mode ?? "strict",
            bom: compact.ingress?.bom ?? "text",
        },
        repertoire,
        rules,
    };
    const normLimits = normalizeLimits(compact.limits);
    if (normLimits !== undefined) {
        doc.limits = normLimits;
    }
    return doc;
}

function rulesEqualField(rules, fieldId) {
    const baseList = FROZEN_FIELD_RULES[fieldId];
    if (!baseList || rules.length !== baseList.length) {
        return false;
    }
    const expected = baseList
        .map((r) => ({ id: r.id, action: r.action, stages: stagesForAction(r.action) }))
        .sort((a, b) => cmpAscii(a.id, b.id));
    return JSON.stringify(rules) === JSON.stringify(expected);
}

function resolveDerivedBuilder(baseCompact, setSteps, installedEditionDigest) {
    const base = expandCompactPolicy(baseCompact, installedEditionDigest);
    let repertoire = structuredClone(base.repertoire);
    let ingress = { ...base.ingress };
    const limits = structuredClone(base.limits ?? {});

    let setRepertoire = false;
    let setIngress = false;
    const setLimits = new Set();

    for (const step of setSteps) {
        if (step.repertoire !== undefined) {
            if (setRepertoire) {
                throw new Error("DuplicateRepertoire");
            }
            setRepertoire = true;
            repertoire = normalizeRepertoire(step.repertoire);
        }
        if (step.ingress !== undefined) {
            if (setIngress) {
                throw new Error("DuplicateIngress");
            }
            setIngress = true;
            ingress = { mode: step.ingress.mode, bom: step.ingress.bom };
        }
        if (step.limits !== undefined) {
            for (const [unit, bounds] of Object.entries(step.limits)) {
                for (const [side, val] of Object.entries(bounds)) {
                    assert.ok(side === "min" || side === "max", `Unknown limit side: ${side}`);
                    const key = `${unit}.${side}`;
                    if (setLimits.has(key)) {
                        throw new Error(`DuplicateLimit: ${key}`);
                    }
                    setLimits.add(key);
                    limits[unit] ??= {};
                    limits[unit][side] = val;
                }
            }
        }
    }

    const normLimits = normalizeLimits(limits);
    const retainsField =
        base.field !== null &&
        rulesEqualField(base.rules, base.field) &&
        (!FIELD_REQUIRES_PACKS.has(base.field) || repertoire.mode === "packs");

    const doc = {
        schema: 1,
        semantics: base.semantics,
        edition: base.edition,
        edition_digest: base.edition_digest,
        field: retainsField ? base.field : null,
        ingress,
        repertoire,
        rules: structuredClone(base.rules),
    };
    if (normLimits !== undefined) {
        doc.limits = normLimits;
    }
    return doc;
}

function expandBuilderPolicy(opts, installedEditionDigest) {
    const seen = new Set();
    const rules = opts.rules
        .map((r) => {
            assert.ok(!seen.has(r.id), `DuplicateRule: ${r.id}`);
            seen.add(r.id);
            return { id: r.id, action: r.action, stages: stagesForAction(r.action) };
        })
        .sort((a, b) => cmpAscii(a.id, b.id));
    const doc = {
        schema: 1,
        semantics: "core@1",
        edition: opts.edition,
        edition_digest: installedEditionDigest,
        field: opts.field ?? null,
        ingress: {
            mode: opts.ingress?.mode ?? "strict",
            bom: opts.ingress?.bom ?? "text",
        },
        repertoire: normalizeRepertoire(opts.repertoire),
        rules,
    };
    const normLimits = normalizeLimits(opts.limits);
    if (normLimits !== undefined) {
        doc.limits = normLimits;
    }
    return doc;
}

// ---------------------------------------------------------------------------
// 1. Recompute UCD 18 edition manifest & hash every UCD file on disk
// ---------------------------------------------------------------------------
const sha256SumsLines = fs
    .readFileSync(path.join(UCD_DIR, "SHA256SUMS"), "utf8")
    .trimEnd()
    .split("\n");
const filesMap = {};
assert.equal(sha256SumsLines.length, 24, "expected 24 files in SHA256SUMS");

for (const line of sha256SumsLines) {
    const m = /^([0-9a-f]{64})  ([^\s/]+)$/.exec(line);
    assert.ok(m, `unexpected SHA256SUMS row: ${line}`);
    const [, expectedDigest, filename] = m;
    assert.ok(filesMap[filename] === undefined, `duplicate file ${filename}`);
    const diskBytes = fs.readFileSync(path.join(UCD_DIR, filename));
    const actualDigest = crypto.createHash("sha256").update(diskBytes).digest("hex");
    assert.equal(actualDigest, expectedDigest, `disk SHA-256 mismatch for ${filename}`);
    filesMap[filename] = actualDigest;
}

const manifest = {
    manifest_schema: 1,
    id: "u18.0.0-e18.0-cldr49-r1",
    unicode: "18.0.0",
    emoji: "18.0",
    cldr: "49",
    algorithms: {
        grapheme: { standard: "uax-29", revision: 49, tailorings: [] },
        normalization: { standard: "uax-15", revision: 58, tailorings: [] },
        script_extensions: { standard: "uax-24", revision: 41, tailorings: [] },
        emoji_sequences: { standard: "uts-51", revision: 31, tailorings: ["cldr-annex-c@1"] },
    },
    files: filesMap,
};

const editionCanonical = serializeJcs(manifest);
const editionSha256 = domainSha256("text-policy-edition-manifest-v1", editionCanonical);

// ---------------------------------------------------------------------------
// 2. Recompute prose@1, label@1, custom from compact / builder inputs
// ---------------------------------------------------------------------------
const proseCompact = {
    edition: "u18.0.0-e18.0-cldr49-r1",
    field: "prose@1",
    repertoire: { mode: "packs", packs: ["latin@1"] },
    schema: 1,
};
const labelCompact = {
    edition: "u18.0.0-e18.0-cldr49-r1",
    edition_digest: editionSha256,
    field: "label@1",
    limits: { graphemes: { max: 80 } },
    repertoire: { mode: "packs", packs: ["latin@1", "greek-limited@1"] },
    schema: 1,
};
// Deliberately specify custom rules in reverse order to test order independence.
const customBuilderInput = {
    edition: "u18.0.0-e18.0-cldr49-r1",
    repertoire: { mode: "unrestricted" },
    limits: { graphemes: { min: 1 }, bytes: { max: 96 } },
    rules: [
        { id: "non-nfc@1", action: "repair" },
        { id: "bidi-controls@1", action: "reject" },
        { id: "controls@1", action: "reject" },
    ],
};

const proseExpanded = expandCompactPolicy(proseCompact, editionSha256);
const proseCanonical = serializeJcs(proseExpanded);
const proseSha256 = domainSha256("text-policy-canonical-v1", proseCanonical);

const labelExpanded = expandCompactPolicy(labelCompact, editionSha256);
const labelCanonical = serializeJcs(labelExpanded);
const labelSha256 = domainSha256("text-policy-canonical-v1", labelCanonical);

const customExpanded = expandBuilderPolicy(customBuilderInput, editionSha256);
const customCanonical = serializeJcs(customExpanded);
const customSha256 = domainSha256("text-policy-canonical-v1", customCanonical);

// ---------------------------------------------------------------------------
// 3. Compare the canonical bytes and digests against vectors.json
// ---------------------------------------------------------------------------
const refVectors = JSON.parse(fs.readFileSync(VECTORS_PATH, "utf8"));

const checks = [
    ["edition", editionCanonical, editionSha256, refVectors.edition.canonical, refVectors.edition.sha256],
    ["prose@1", proseCanonical, proseSha256, refVectors.policies["prose@1"].canonical, refVectors.policies["prose@1"].sha256],
    ["label@1", labelCanonical, labelSha256, refVectors.policies["label@1"].canonical, refVectors.policies["label@1"].sha256],
    ["custom", customCanonical, customSha256, refVectors.policies.custom.canonical, refVectors.policies.custom.sha256],
];

const PINNED_SHA256 = {
    edition: "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded",
    "prose@1": "4b4c804777481acd27c747aa00b4a7d4af2b0abf491c2d716c9b7d742c8ae726",
    "label@1": "aa37a523e2713c1c29586f93f06077c8a7775dae75de95c96d38f4ec1ef6cbc4",
    custom: "fb8cf5d99ebf8183684b4c47ff4b661481c0e51ac684f35baec33ac24bcd75fe",
};

let allMatched = true;
for (const [name, actCanon, actHash, expCanon, expHash] of checks) {
    assert.equal(
        expHash,
        PINNED_SHA256[name],
        `Pinned digest changed in vectors.json for ${name}`,
    );
    const cDiff = firstDiff(expCanon, actCanon);
    const hDiff = firstDiff(expHash, actHash);
    if (cDiff || hDiff) {
        allMatched = false;
        console.log(`MISMATCH ${name}:`, { canonicalDiff: cDiff, sha256Diff: hDiff });
    } else {
        console.log(`MATCH ${name}: canonical_bytes=${Buffer.byteLength(actCanon, "utf8")} sha256=${actHash}`);
    }
}
assert.ok(allMatched, "one or more digest/canonical vectors mismatched");

// Also verify lossless canonical round-trip & domain separation between the two domains
assert.equal(serializeJcs(JSON.parse(editionCanonical)), editionCanonical);
assert.equal(serializeJcs(JSON.parse(proseCanonical)), proseCanonical);
assert.equal(serializeJcs(JSON.parse(labelCanonical)), labelCanonical);
assert.equal(serializeJcs(JSON.parse(customCanonical)), customCanonical);
assert.notEqual(
    domainSha256("text-policy-edition-manifest-v1", customCanonical),
    domainSha256("text-policy-canonical-v1", customCanonical),
);

// ---------------------------------------------------------------------------
// 3b. Recompute derived-builder vectors from policy-document-1.md
// ---------------------------------------------------------------------------
const derivedBase = {
    edition: "u18.0.0-e18.0-cldr49-r1",
    field: "prose@1",
    limits: { graphemes: { max: 100 } },
    repertoire: { mode: "packs", packs: ["latin@1"] },
    schema: 1,
};

const derivedCases = [
    {
        name: "greek-packs",
        set: [{ repertoire: { mode: "packs", packs: ["greek-limited@1"] } }],
    },
    {
        name: "greek-packs-max-80",
        set: [
            { repertoire: { mode: "packs", packs: ["greek-limited@1"] } },
            { limits: { graphemes: { max: 80 } } },
        ],
    },
    {
        name: "unrestricted",
        set: [{ repertoire: { mode: "unrestricted" } }],
    },
    {
        name: "duplicate-graphemes-max",
        set: [
            { limits: { graphemes: { max: 80 } } },
            { limits: { graphemes: { max: 80 } } },
        ],
        expectedError: "DuplicateLimit",
    },
];

assert.equal(
    Object.keys(refVectors.derived_builders).length,
    derivedCases.length,
    "unexpected number of derived_builders vectors",
);

let derivedMatched = true;
for (const entry of derivedCases) {
    const ref = refVectors.derived_builders[entry.name];
    assert.ok(ref, `missing derived_builders vector: ${entry.name}`);
    assert.deepEqual(derivedBase, ref.base, `base mismatch for derived/${entry.name}`);
    assert.deepEqual(entry.set, ref.set, `set mismatch for derived/${entry.name}`);

    if (entry.expectedError) {
        assert.equal(ref.error, entry.expectedError);
        assert.throws(
            () => resolveDerivedBuilder(derivedBase, entry.set, editionSha256),
            new RegExp(entry.expectedError),
        );
        console.log(`REJECT derived/${entry.name}: error=${entry.expectedError}`);
        continue;
    }

    const expanded = resolveDerivedBuilder(derivedBase, entry.set, editionSha256);
    const canonical = serializeJcs(expanded);
    const sha256 = domainSha256("text-policy-canonical-v1", canonical);
    assert.deepEqual(expanded, ref.expanded, `expanded object mismatch for derived/${entry.name}`);
    const cDiff = firstDiff(ref.canonical, canonical);
    const hDiff = firstDiff(ref.sha256, sha256);
    if (cDiff || hDiff) {
        derivedMatched = false;
        console.log(`MISMATCH derived/${entry.name}:`, { canonicalDiff: cDiff, sha256Diff: hDiff });
    } else {
        assert.equal(serializeJcs(JSON.parse(canonical)), canonical);
        console.log(`MATCH derived/${entry.name}: canonical_bytes=${Buffer.byteLength(canonical, "utf8")} sha256=${sha256}`);
    }
}
assert.ok(derivedMatched, "one or more derived-builder vectors mismatched");

// Order independence for greek-packs-max-80 and direct unrestricted prose@1 check
const reversedMax80 = resolveDerivedBuilder(
    derivedBase,
    [...derivedCases[1].set].reverse(),
    editionSha256,
);
assert.equal(
    serializeJcs(reversedMax80),
    refVectors.derived_builders["greek-packs-max-80"].canonical,
    "derived builder order independence failed",
);
const directUnrestrictedProse = expandCompactPolicy(
    { ...derivedBase, repertoire: { mode: "unrestricted" } },
    editionSha256,
);
assert.deepEqual(
    directUnrestrictedProse,
    refVectors.derived_builders.unrestricted.expanded,
    "direct unrestricted prose@1 mismatch",
);
assert.equal(
    serializeJcs(directUnrestrictedProse),
    refVectors.derived_builders.unrestricted.canonical,
    "direct unrestricted prose@1 canonical mismatch",
);
console.log("DERIVED_BUILDERS: 3/3 digests matched, duplicate-graphemes-max=DuplicateLimit, direct-unrestricted-prose=prose@1, order-independence=passed");

// ---------------------------------------------------------------------------
// 4. Adversarial RFC 8785 / JCS edge tests (UTF-16 order, escaping, integers)
// ---------------------------------------------------------------------------
// Key order example from RFC 8785 Section 3.2.3 + supplementary U+1F600 vs BMP U+E000 / U+FB33 / U+FFFF
const awkwardKeysObj = {
    "\uFFFF": 9,
    "\uFB33": 8,
    "\uE000": 7,
    "\uD83D\uDE00": 6, // U+1F600: UTF-8 F0 9F 98 80 (after U+FFFF), UTF-16 0xD83D 0xDE00 (BEFORE U+E000)
    "\u20AC": 5, // EUR 0x20AC
    "\u00F6": 4, // 0x00F6
    "\u0080": 3,
    "1": 2,
    "\r": 1,
};
const actualAwkward = serializeJcs(awkwardKeysObj);
const expectedAwkward =
    '{"\\r":1,"1":2,"\u0080":3,"\u00F6":4,"\u20AC":5,"\uD83D\uDE00":6,"\uE000":7,"\uFB33":8,"\uFFFF":9}';
assert.equal(actualAwkward, expectedAwkward, "UTF-16 code-unit sort failed");

// All 32 C0 controls, slash unescaped, DEL unescaped, non-NFC preserved verbatim
let allControls = "";
let expectedControls = '"';
for (let cp = 0; cp < 0x20; cp += 1) {
    allControls += String.fromCharCode(cp);
    if (cp === 0x08) expectedControls += "\\b";
    else if (cp === 0x09) expectedControls += "\\t";
    else if (cp === 0x0a) expectedControls += "\\n";
    else if (cp === 0x0c) expectedControls += "\\f";
    else if (cp === 0x0d) expectedControls += "\\r";
    else expectedControls += `\\u00${cp.toString(16).padStart(2, "0")}`;
}
allControls += '/"\\\x7fe\u0301\u2028\u2029\uD83D\uDE00';
expectedControls += '/\\"\\\\\x7fe\u0301\u2028\u2029\uD83D\uDE00"';
assert.equal(escapeJcsString(allControls), expectedControls, "JCS control/UTF-8 escaping failed");
assert.equal(Buffer.from(escapeJcsString("e\u0301\uD83D\uDE00")).toString("utf8"), '"e\u0301😀"');

// Integer boundary and lone-surrogate rejection tests
assert.equal(serializeJcs(0), "0");
assert.equal(serializeJcs(MAX_POLICY_INT), "9007199254740991");
for (const badNum of [-0, -1, 1.5, NaN, Infinity, MAX_POLICY_INT + 1]) {
    assert.throws(() => serializeJcs(badNum), /InvalidInteger|IntegerOutOfRange/);
}
for (const badStr of ["\uD800", "\uDC00", "ok\uD800", "\uD83Dabc", "\uDC00\uD800"]) {
    assert.throws(() => escapeJcsString(badStr), /InvalidString/);
}

console.log("DISK_SHA256SUMS: 24/24 files verified on disk");
console.log("JCS_ADVERSARIAL: UTF-16 key sort, all 32 C0 escapes, unescaped '/' & non-NFC, 2^53-1 bounds, and lone-surrogate rejections passed");
