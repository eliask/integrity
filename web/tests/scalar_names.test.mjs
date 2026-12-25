import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { decodeScalarNamesTable } from "../shared/scalar-names.mjs";
import { editionForResponse } from "../debugger/worker.mjs";

const REPO_ROOT = new URL("../../", import.meta.url);
const UCD_DIR = new URL("bounded-unicode/tools/ucd-18.0.0/", REPO_ROOT);
const GEN_SCRIPT = new URL("scripts/scalar_names_asset.py", REPO_ROOT);

async function buildAsset() {
  const dir = await mkdtemp(join(tmpdir(), "tpnm-test-"));
  const out = join(dir, "names.bin");
  try {
    execFileSync("uv", ["run", "--offline", "--no-project", "python", "-I", GEN_SCRIPT.pathname, "--ucd-dir", UCD_DIR.pathname, "--out", out]);
    return await readFile(out);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

test("decodeScalarNamesTable matches every named scalar in UnicodeData.txt", async () => {
  const asset = await buildAsset();
  const table = decodeScalarNamesTable(asset);

  const raw = await readFile(new URL("UnicodeData.txt", UCD_DIR), "utf8");
  const expected = new Map();
  let rangeStart = null;
  for (const line of raw.split(/\r?\n/)) {
    if (!line) continue;
    const fields = line.split(";");
    const cp = parseInt(fields[0], 16);
    const name = fields[1];
    const u1 = fields[10];
    if (name.endsWith(", First>")) {
      rangeStart = cp;
      continue;
    }
    const start = rangeStart === null ? cp : rangeStart;
    rangeStart = null;
    if (name.startsWith("<CJK Ideograph")) {
      for (let c = start; c <= cp; c += 1) {
        expected.set(c, `CJK UNIFIED IDEOGRAPH-${c.toString(16).toUpperCase().padStart(4, "0")}`);
      }
    } else if (name.startsWith("<Tangut Ideograph")) {
      for (let c = start; c <= cp; c += 1) {
        expected.set(c, `TANGUT IDEOGRAPH-${c.toString(16).toUpperCase().padStart(4, "0")}`);
      }
    } else if (name === "<Jurchen Character, Last>") {
      for (let c = start; c <= cp; c += 1) {
        expected.set(c, `JURCHEN CHARACTER-${c.toString(16).toUpperCase().padStart(4, "0")}`);
      }
    } else if (name === "<Seal Character, Last>") {
      for (let c = start; c <= cp; c += 1) {
        expected.set(c, `SMALL SEAL CHARACTER-${c.toString(16).toUpperCase().padStart(4, "0")}`);
      }
    } else if (name.startsWith("<Hangul Syllable")) {
      // Checked separately below for exact algorithmic output.
      continue;
    } else if (!name.startsWith("<")) {
      expected.set(cp, name);
    } else if (u1) {
      expected.set(cp, u1);
    }
  }

  for (const [cp, name] of expected) {
    assert.equal(table.nameOf(cp), name, `mismatch at U+${cp.toString(16).toUpperCase()}`);
  }
  assert.equal(table.nameOf(0x0003), "END OF TEXT");
  assert.equal(table.nameOf(0xac00), "HANGUL SYLLABLE GA");
  assert.equal(table.nameOf(0xd7a3), "HANGUL SYLLABLE HIH");
  assert.equal(table.nameOf(0x18800), "TANGUT COMPONENT-001");
  assert.equal(table.nameOf(0xe000), null); // private use
  assert.equal(table.nameOf(0xfdd0), null); // noncharacter
  assert.equal(table.nameOf(0xd800), null); // surrogate
  assert.equal(table.nameOf(0x10ffff), null); // noncharacter
  assert.equal(table.isAlgorithmic(0xac00), true);
  assert.equal(table.isAlgorithmic(0x4e00), true);
  assert.equal(table.isAlgorithmic(0x0041), false);
});

test("decodeScalarNamesTable fails closed on malformed assets", async () => {
  const asset = await buildAsset();
  assert.throws(() => decodeScalarNamesTable(new Uint8Array(0)), /truncated/);
  assert.throws(() => decodeScalarNamesTable(asset.subarray(0, asset.length - 1)), /does not match/);
  const badMagic = new Uint8Array(asset);
  badMagic[0] ^= 0xff;
  assert.throws(() => decodeScalarNamesTable(badMagic), /invalid magic/);
  const badVersion = new Uint8Array(asset);
  badVersion[4] = 99;
  assert.throws(() => decodeScalarNamesTable(badVersion), /unsupported/);
});

test("the names asset is chosen by edition ID whether a response gives the ID or a record", () => {
  const id = "u18.0.0-e18.0-cldr49-r1";
  // The review record names its edition as {digest, id}; an anatomy frame as the ID.
  assert.equal(editionForResponse({ operation: { review: { edition: { digest: "6e3b", id } } } }, null), id);
  assert.equal(editionForResponse({ operation: { frame: { anatomy: { edition: id } } } }, null), id);
  assert.equal(editionForResponse({ operation: {} }, id), id);
});
