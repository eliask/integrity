// No character can make a chip that draws nothing: every scalar whose own glyph can be empty gets
// a token of visible characters, and every such scalar the page names gets a gloss.
import test from "node:test";
import assert from "node:assert/strict";

import { chipTokenForScalar, glossForHiddenScalar, hasNoVisibleGlyph } from "../debugger/present.mjs";

const DRAWS_NOTHING =
  /^[\p{Cc}\p{Cf}\p{Zs}\p{Zl}\p{Zp}\p{Cn}\p{Co}\p{Cs}\p{Default_Ignorable_Code_Point}\p{White_Space}\u2800]*$/u;

test("every scalar gets a chip token with at least one character that draws something", () => {
  const empty = [];
  for (let cp = 0; cp <= 0x10ffff; cp += 1) {
    if (cp >= 0xd800 && cp <= 0xdfff) continue;
    const token = chipTokenForScalar(cp);
    if (token === "" || DRAWS_NOTHING.test(token)) empty.push(cp.toString(16));
  }
  assert.deepEqual(empty, []);
});

test("every scalar that can draw nothing has a one-line explanation", () => {
  const missing = [];
  for (let cp = 0; cp <= 0x10ffff; cp += 1) {
    if (cp >= 0xd800 && cp <= 0xdfff) continue;
    if (hasNoVisibleGlyph(cp) && !glossForHiddenScalar(cp)) missing.push(cp.toString(16));
  }
  assert.deepEqual(missing, []);
});

test("the direction marks and common hidden characters have their own names", () => {
  assert.equal(chipTokenForScalar(0x200f), "RLM");
  assert.equal(chipTokenForScalar(0x200e), "LRM");
  assert.equal(chipTokenForScalar(0x061c), "ALM");
  assert.equal(chipTokenForScalar(0x2800), "U+2800");
  assert.equal(chipTokenForScalar(0x0007), "BEL");
  assert.equal(chipTokenForScalar(0x0430), "а");
});
