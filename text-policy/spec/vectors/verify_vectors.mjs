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
    id: "u18",
    unicode: "18.0.0",
    emoji: "18.0",
    cldr: "49",
    algorithms: {
        grapheme: { standard: "uax-29", revision: 49, tailorings: [] },
        normalization: { standard: "uax-15", revision: 58, tailorings: [] },
        script_extensions: { standard: "uax-24", revision: 41, tailorings: [] },
        emoji_sequences: { standard: "uts-51", revision: 31, tailorings: ["cldr-annex-c"] },
    },
    files: filesMap,
};

const editionCanonical = serializeJcs(manifest);
const editionSha256 = domainSha256("text-policy-edition-manifest-v1", editionCanonical);

// ---------------------------------------------------------------------------
// 2. Compare the edition manifest's canonical bytes and digest against vectors.json
// ---------------------------------------------------------------------------
const PINNED_EDITION_SHA256 = "07eee882b53f1ea57db0f5e01470162c7b19abb53a388b2a0626d9496eadb75a";

function verifyEditionVector(vectors, expectedManifest, expectedCanonical, expectedSha256) {
    assert.equal(vectors.edition.sha256, PINNED_EDITION_SHA256, "pinned edition digest changed in vectors.json");
    assert.deepEqual(vectors.edition.manifest, expectedManifest, "edition manifest");
    const editionDiff = firstDiff(vectors.edition.canonical, expectedCanonical)
        ?? firstDiff(vectors.edition.sha256, expectedSha256);
    assert.equal(editionDiff, null, `edition vector mismatch: ${JSON.stringify(editionDiff)}`);
    assert.equal(serializeJcs(JSON.parse(expectedCanonical)), expectedCanonical);
}

const refVectors = JSON.parse(fs.readFileSync(VECTORS_PATH, "utf8"));
verifyEditionVector(refVectors, manifest, editionCanonical, editionSha256);
console.log(`MATCH edition: canonical_bytes=${Buffer.byteLength(editionCanonical, "utf8")} sha256=${editionSha256}`);

// ---------------------------------------------------------------------------
// 3. Adversarial RFC 8785 / JCS edge tests (UTF-16 order, escaping, integers)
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

// ---------------------------------------------------------------------------
// 4. Policy strings (policy-string-1.md): an independent strict reader and writer
// ---------------------------------------------------------------------------
// Rule IDs with whether each has a repair.
const CATALOGUE_RULES = {
    "tag-payloads": false,
    "emoji": false,
    "bidi-controls": false,
    "direction-marks": true,
    "invisibles": false,
    "controls": false,
    "controls-except-tab-lf": false,
    "controls-except-lf": false,
    "styled-alphanumerics": false,
    "width-forms": false,
    "private-use": false,
    "unassigned": false,
    "object-replacements": false,
    "non-nfc": true,
    "cr": true,
    "line-breaks": false,
    "soft-hyphens": true,
    "paste-debris": true,
    "space-variants": true,
    "hyphen-variants": true,
    "nonstandard-separators": false,
    "line-end-whitespace": true,
    "outer-whitespace": true,
    "repeated-spaces": false,
    "detached-marks": false,
    "excessive-marks": false,
    "blank": false,
    "blank-substitutes": false,
    "mixed-script-words": false,
    "latin-ligatures": true,
    "word-joiners": true,
    "source-controls": false,
    "replacement-characters": false,
};
const CATALOGUE_PACKS = new Set([
    "arabic-script",
    "cyrillic-text",
    "east-asian-text",
    "greek-text",
    "latin-text",
]);
const PRESETS = new Set(["label", "prose", "source"]);
const INSTALLED_EDITION = "u18";
const LIMIT_UNITS = ["bytes", "scalars", "utf16", "graphemes"];
const MAX_REPERTOIRE_SPANS = 64;
const SCALAR_HEX = /^u([0-9a-f]{4}|[1-9a-f][0-9a-f]{4,5})$/;

// Load Gate 4 scalar eligibility properties independently from UCD_DIR.
function loadRangeSet(filename, wantedProp) {
    const set = new Set();
    for (const raw of fs.readFileSync(path.join(UCD_DIR, filename), "utf8").split("\n")) {
        const line = raw.split("#")[0].trim();
        if (!line) continue;
        const fields = line.split(";").map((s) => s.trim());
        const prop = fields.slice(1).join("; ");
        if (wantedProp !== null && fields[1] !== wantedProp && prop !== wantedProp) continue;
        const range = fields[0].split("..");
        const lo = Number.parseInt(range[0], 16);
        const hi = range.length === 2 ? Number.parseInt(range[1], 16) : lo;
        for (let cp = lo; cp <= hi; cp += 1) set.add(cp);
    }
    return set;
}

const WHITE_SPACE = loadRangeSet("PropList.txt", "White_Space");
const NONCHARACTER = loadRangeSet("PropList.txt", "Noncharacter_Code_Point");
const PCM = loadRangeSet("PropList.txt", "Prepended_Concatenation_Mark");
const NFC_QC_NOT_YES = new Set();
for (const raw of fs.readFileSync(path.join(UCD_DIR, "DerivedNormalizationProps.txt"), "utf8").split("\n")) {
    const line = raw.split("#")[0].trim();
    if (!line) continue;
    const fields = line.split(";").map((s) => s.trim());
    if (fields[1] === "NFC_QC" && (fields[2] === "N" || fields[2] === "M")) {
        const range = fields[0].split("..");
        const lo = Number.parseInt(range[0], 16);
        const hi = range.length === 2 ? Number.parseInt(range[1], 16) : lo;
        for (let cp = lo; cp <= hi; cp += 1) NFC_QC_NOT_YES.add(cp);
    }
}
const GENERAL_CATEGORY = new Map();
{
    let rangeStart = null;
    for (const line of fs.readFileSync(path.join(UCD_DIR, "UnicodeData.txt"), "utf8").split("\n")) {
        if (!line) continue;
        const cols = line.split(";");
        const cp = Number.parseInt(cols[0], 16);
        if (cols[1].endsWith(", First>")) {
            rangeStart = cp;
            continue;
        }
        const lo = rangeStart !== null ? rangeStart : cp;
        rangeStart = null;
        for (let v = lo; v <= cp; v += 1) GENERAL_CATEGORY.set(v, cols[2]);
    }
}

function isEligibleScalar(cp) {
    const gc = GENERAL_CATEGORY.get(cp) ?? "Cn";
    if (gc === "Cn" || gc === "Co" || NONCHARACTER.has(cp)) return false;
    if (gc === "Cc" || WHITE_SPACE.has(cp) || (gc === "Cf" && !PCM.has(cp))) return false;
    if (gc === "Mn" || gc === "Mc" || gc === "Me") return false;
    if (NFC_QC_NOT_YES.has(cp)) return false;
    return true;
}

function parseScalarSpan(token) {
    const parts = token.split("..");
    if (parts.length !== 1 && parts.length !== 2) refuse("InvalidSyntax");
    const cps = parts.map((part) => {
        const m = SCALAR_HEX.exec(part);
        if (!m) refuse("InvalidSyntax");
        const cp = Number.parseInt(m[1], 16);
        if (cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) refuse("InvalidSyntax");
        return cp;
    });
    const lo = cps[0];
    const hi = cps[cps.length - 1];
    if (parts.length === 2 && lo === hi) refuse("Noncanonical");
    if (lo > hi || (lo <= 0xd7ff && hi >= 0xe000)) refuse("InvalidSyntax");
    return [lo, hi];
}

const UINT = "(?:0|[1-9][0-9]*)";
const POSITIVE = "[1-9][0-9]*";
const NAME_RE = /^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/;
const POSITIVE_RE = /^[1-9][0-9]*$/;
const RESERVED_NAMES = new Set(["any", "bytes", "scalars", "utf16", "graphemes", "bom"]);
const SCALAR_LIKE_RE = /^u[0-9a-f]+$/;
const TP_MARKER_RE = /^tp[0-9]+$/;

function looksLikeScalarSpan(item) {
    return item.includes("..") || SCALAR_LIKE_RE.test(item);
}

function isReservedName(name) {
    return RESERVED_NAMES.has(name) || SCALAR_LIKE_RE.test(name) || TP_MARKER_RE.test(name);
}

function classifyDefinition(text) {
    const at = text.indexOf("@");
    if (at >= 0) {
        const name = text.slice(0, at);
        const ver = text.slice(at + 1);
        if (!NAME_RE.test(name) || isReservedName(name)) return { kind: "invalid" };
        if (ver === "1") return { kind: "explicit_v1", family: name };
        if (POSITIVE_RE.test(ver)) return { kind: "valid", family: name };
        return { kind: "invalid" };
    }
    if (NAME_RE.test(text) && !isReservedName(text)) return { kind: "valid", family: text };
    return { kind: "invalid" };
}

function definitionFamily(text) {
    const at = text.indexOf("@");
    return at >= 0 ? text.slice(0, at) : text;
}

function classifyEdition(text) {
    if (!text.startsWith("u")) return "invalid";
    let rest = text.slice(1);
    let rev = null;
    const rAt = rest.indexOf("r");
    if (rAt >= 0) {
        rev = rest.slice(rAt + 1);
        rest = rest.slice(0, rAt);
        if (!POSITIVE_RE.test(rev)) return "invalid";
    }
    let minor = null;
    const dAt = rest.indexOf(".");
    if (dAt >= 0) {
        minor = rest.slice(dAt + 1);
        rest = rest.slice(0, dAt);
        if (!new RegExp(`^${UINT}$`).test(minor)) return "invalid";
    }
    if (!POSITIVE_RE.test(rest)) return "invalid";
    if (minor === "0" || rev === "1") return "noncanonical";
    return "canonical";
}
const CHECK = /^[0-9a-f]{16}$/;

class PolicyStringError extends Error {}
function refuse(name) {
    throw new PolicyStringError(name);
}

function checksum(body) {
    return crypto.createHash("sha256").update(Buffer.from(body, "ascii")).digest("hex").slice(0, 16);
}

// The pinned string of a policy given as {edition, repertoire, rules, limits, bom}.
function writePinned(policy) {
    let packs;
    if (policy.repertoire === "any") {
        packs = "any";
    } else {
        const packIds = policy.repertoire.filter((x) => !looksLikeScalarSpan(x)).sort(cmpAscii);
        const spans = policy.repertoire.filter((x) => looksLikeScalarSpan(x));
        packs = [...packIds, ...spans].join("+");
    }
    const settings = [];
    for (const [rule, action] of Object.entries(policy.rules)) {
        settings.push([rule, action]);
    }
    for (const [unit, bounds] of Object.entries(policy.limits)) {
        settings.push([unit, `${bounds.min ?? ""}..${bounds.max ?? ""}`]);
    }
    if (policy.bom === "strip") {
        settings.push(["bom", "strip"]);
    }
    settings.sort(([a], [b]) => cmpAscii(a, b));
    let body = `tp1:${policy.edition}:${packs}`;
    if (settings.length > 0) {
        body += `:${settings.map(([key, value]) => `${key}=${value}`).join(",")}`;
    }
    return `${body}:${checksum(body)}`;
}

function readUint(text) {
    if (!new RegExp(`^${UINT}$`).test(text)) refuse("InvalidSyntax");
    // Compare as decimal strings so no bound is rounded through a double.
    const max = String(MAX_POLICY_INT);
    if (text.length > max.length || (text.length === max.length && text > max)) refuse("IntegerOutOfRange");
    return Number(text);
}

// Read a pinned string strictly, checking in the order policy-string-1.md gives.
function readPinned(text) {
    const marker = text.split(":")[0];
    if (marker.length < text.length && /^tp[1-9][0-9]*$/.test(marker) && marker !== "tp1") {
        refuse("UnsupportedVersion");
    }
    if (!/^[a-z0-9.@+,=:-]*$/.test(text)) refuse("InvalidSyntax");
    const sections = text.split(":");
    if (sections[0] !== "tp1") refuse("InvalidSyntax");
    if (sections.length !== 4 && sections.length !== 5) refuse("InvalidSyntax");
    const check = sections[sections.length - 1];
    if (!CHECK.test(check)) refuse("InvalidSyntax");
    const body = sections.slice(0, -1).join(":");
    if (checksum(body) !== check) refuse("ChecksumMismatch");
    const edKind = classifyEdition(sections[1]);
    if (edKind === "invalid") refuse("InvalidSyntax");
    if (edKind === "noncanonical") refuse("Noncanonical");
    if (sections[1] !== INSTALLED_EDITION) refuse("UnsupportedEdition");

    const policy = { edition: sections[1], repertoire: "any", rules: {}, limits: {}, bom: "text" };
    const repertoire = sections[2];
    if (repertoire !== "any") {
        if (PRESETS.has(repertoire)) refuse("InvalidSyntax");
        const items = repertoire.split("+");
        let inScalars = false;
        let prevPack = null;
        let prevSpan = null;
        let spanCount = 0;
        for (let i = 0; i < items.length; i += 1) {
            const item = items[i];
            if (looksLikeScalarSpan(item)) {
                inScalars = true;
                const [lo, hi] = parseScalarSpan(item);
                if (prevSpan !== null) {
                    if (lo < prevSpan[0]) refuse("Noncanonical");
                    if (lo <= prevSpan[1]) refuse("Duplicate");
                    if (prevSpan[1] !== 0xd7ff && prevSpan[1] + 1 === lo) refuse("Noncanonical");
                }
                spanCount += 1;
                if (spanCount > MAX_REPERTOIRE_SPANS) refuse("InvalidSyntax");
                for (let cp = lo; cp <= hi; cp += 1) {
                    if (!isEligibleScalar(cp)) refuse("InvalidRepertoireScalar");
                }
                prevSpan = [lo, hi];
            } else {
                if (inScalars) refuse("Noncanonical");
                const cls = classifyDefinition(item);
                if (cls.kind === "invalid") refuse("InvalidSyntax");
                if (cls.kind === "explicit_v1") refuse("Noncanonical");
                if (prevPack !== null && item === prevPack) refuse("Duplicate");
                if (prevPack !== null && cmpAscii(item, prevPack) < 0) refuse("Noncanonical");
                if (!CATALOGUE_PACKS.has(item)) refuse("UnknownId");
                prevPack = item;
            }
        }
        policy.repertoire = items;
    }
    if (sections.length === 5) {
        let previous = null;
        const seenFamilies = new Set();
        for (const setting of sections[3].split(",")) {
            const at = setting.indexOf("=");
            if (at < 0) refuse("InvalidSyntax");
            const key = setting.slice(0, at);
            const value = setting.slice(at + 1);
            if (previous !== null && key === previous) refuse("Duplicate");
            if (previous !== null && cmpAscii(key, previous) < 0) refuse("Noncanonical");
            previous = key;
            if (key === "bom") {
                if (value === "text") refuse("RedundantSetting");
                if (value !== "strip") refuse("InvalidSyntax");
                policy.bom = "strip";
            } else if (LIMIT_UNITS.includes(key)) {
                const dots = value.indexOf("..");
                if (dots < 0) refuse("InvalidSyntax");
                const low = value.slice(0, dots);
                const high = value.slice(dots + 2);
                const bounds = {
                    min: low === "" ? null : readUint(low),
                    max: high === "" ? null : readUint(high),
                };
                if (bounds.min === null && bounds.max === null) refuse("InvalidSyntax");
                if (bounds.min !== null && bounds.max !== null && bounds.min > bounds.max) {
                    refuse("ConflictingLimits");
                }
                policy.limits[key] = bounds;
            } else {
                const cls = classifyDefinition(key);
                if (cls.kind === "invalid") refuse("InvalidSyntax");
                if (value !== "reject" && value !== "repair") refuse("InvalidSyntax");
                if (cls.kind === "explicit_v1") refuse("Noncanonical");
                if (seenFamilies.has(cls.family)) refuse("Duplicate");
                seenFamilies.add(cls.family);
                if (!(key in CATALOGUE_RULES)) refuse("UnknownId");
                if (value === "repair" && !CATALOGUE_RULES[key]) refuse("NoRepair");
                policy.rules[key] = value;
            }
        }
    }
    if (writePinned(policy).slice(0, -17) !== body) refuse("Noncanonical");
    return policy;
}

// A vector's components in the reader's shape: limits in unit order.
function components(entry) {
    const limits = {};
    for (const unit of LIMIT_UNITS) {
        if (entry.limits[unit] !== undefined) limits[unit] = entry.limits[unit];
    }
    return {
        edition: entry.edition,
        repertoire: entry.repertoire,
        rules: entry.rules,
        limits,
        bom: entry.bom,
    };
}

function verifyPolicyStringVectors(stringVectors) {
    for (const [name, entry] of Object.entries(stringVectors.valid)) {
        const read = readPinned(entry.string);
        assert.deepEqual(read, components(entry), `policy string ${name}: components`);
        assert.equal(writePinned(components(entry)), entry.string, `policy string ${name}: writer`);
        assert.equal(writePinned(read), entry.string, `policy string ${name}: round trip`);
    }
    const seenKinds = new Set();
    for (const [name, entry] of Object.entries(stringVectors.invalid)) {
        assert.throws(
            () => readPinned(entry.string),
            (error) => error instanceof PolicyStringError && error.message === entry.error,
            `policy string ${name}: expected ${entry.error}`,
        );
        seenKinds.add(entry.error);
    }
    for (const kind of [
        "InvalidSyntax", "UnsupportedVersion", "UnsupportedEdition", "UnknownId", "Duplicate",
        "RedundantSetting", "Noncanonical", "ChecksumMismatch", "NoRepair", "ConflictingLimits",
        "IntegerOutOfRange", "InvalidRepertoireScalar",
    ]) {
        assert.ok(seenKinds.has(kind), `no invalid vector gives ${kind}`);
    }
    // A strict reader refuses every short form, and the pinned string each one expands to is valid.
    for (const [name, entry] of Object.entries({ ...stringVectors.short, ...stringVectors.short_invalid })) {
        assert.throws(() => readPinned(entry.short), PolicyStringError, `short form ${name} read as pinned`);
        if (entry.pinned !== undefined) {
            assert.equal(writePinned(readPinned(entry.pinned)), entry.pinned, `short form ${name}: pinned`);
        }
    }
}

const stringVectors = refVectors.policy_strings;
if (process.argv.includes("--self-test")) {
    const flippedSha = structuredClone(refVectors);
    const last = flippedSha.edition.sha256.at(-1);
    flippedSha.edition.sha256 = flippedSha.edition.sha256.slice(0, -1) + (last === "0" ? "1" : "0");
    assert.throws(
        () => verifyEditionVector(flippedSha, manifest, editionCanonical, editionSha256),
        /pinned edition digest changed|edition vector mismatch/,
    );

    const badChecksum = structuredClone(stringVectors);
    const firstValidKey = Object.keys(badChecksum.valid)[0];
    const validStr = badChecksum.valid[firstValidKey].string;
    badChecksum.valid[firstValidKey].string = validStr.slice(0, -1) + (validStr.at(-1) === "0" ? "1" : "0");
    assert.throws(
        () => verifyPolicyStringVectors(badChecksum),
        (error) => error instanceof PolicyStringError && error.message === "ChecksumMismatch",
    );

    const missingKind = structuredClone(stringVectors);
    for (const [k, v] of Object.entries(missingKind.invalid)) {
        if (v.error === "NoRepair") delete missingKind.invalid[k];
    }
    assert.throws(() => verifyPolicyStringVectors(missingKind), /no invalid vector gives NoRepair/);

    const wrongKind = structuredClone(stringVectors);
    const firstInvalidKey = Object.keys(wrongKind.invalid)[0];
    wrongKind.invalid[firstInvalidKey].error = "UnsupportedEdition";
    assert.throws(() => verifyPolicyStringVectors(wrongKind));

    console.log("verify_vectors.mjs self-test passed.");
    process.exit(0);
}
verifyPolicyStringVectors(stringVectors);
console.log(
    `POLICY_STRINGS: ${Object.keys(stringVectors.valid).length} valid strings read back to their ` +
        `components and write back to their bytes, ${Object.keys(stringVectors.invalid).length} invalid ` +
        `strings give their errors, ${Object.keys(stringVectors.short).length + Object.keys(stringVectors.short_invalid).length} ` +
        "short forms are refused",
);

console.log("DISK_SHA256SUMS: 24/24 files verified on disk");
console.log("JCS_ADVERSARIAL: UTF-16 key sort, all 32 C0 escapes, unescaped '/' & non-NFC, 2^53-1 bounds, and lone-surrogate rejections passed");
