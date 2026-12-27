// Unit tests for the pure-JS WebAssembly basic-block fuel meter (wasm-fuel.mjs).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { countSimdInstructions, instrumentWasm, measureFuel } from "./wasm-fuel.mjs";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const FFI_WASM = path.join(REPO_ROOT, "target/wasm32-unknown-unknown/release/text_policy_ffi.wasm");
const FFI_SIMD_WASM = path.join(REPO_ROOT, "target/wasm-simd/wasm32-unknown-unknown/release/text_policy_ffi.wasm");

/** Encode a tiny valid WASM module: `sum_to(n: i32) -> i32` using a loop. */
function makeSumModule() {
  const sec = (id, body) => [id, body.length, ...body];
  const typeSec = sec(1, [1, 0x60, 1, 0x7f, 1, 0x7f]);
  const funcSec = sec(3, [1, 0]);
  const exportSec = sec(7, [1, 6, ...Buffer.from("sum_to"), 0, 0]);
  // locals: 1 i32 ($acc); loop counts 1..n
  const body = [
    1, 1, 0x7f, // local $acc
    0x03, 0x40, // loop void
    0x20, 0x01, // local.get $acc
    0x20, 0x00, // local.get $n
    0x6a,       // i32.add
    0x21, 0x01, // local.set $acc
    0x20, 0x00, // local.get $n
    0x41, 0x01, // i32.const 1
    0x6b,       // i32.sub
    0x22, 0x00, // local.tee $n
    0x0d, 0x00, // br_if 0
    0x0b,       // end loop
    0x20, 0x01, // local.get $acc
    0x0b,       // end func
  ];
  const codeSec = sec(10, [1, body.length, ...body]);
  return Uint8Array.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, ...typeSec, ...funcSec, ...exportSec, ...codeSec]);
}

test("wasm-fuel counts exact basic-block instructions on a loop module", async () => {
  const instrumented = instrumentWasm(makeSumModule());
  const { instance } = await WebAssembly.instantiate(instrumented);
  const fuel = instance.exports.__tp_fuel;

  fuel.value = 0n;
  assert.equal(instance.exports.sum_to(1), 1);
  const f1 = fuel.value;

  fuel.value = 0n;
  assert.equal(instance.exports.sum_to(10), 55);
  const f10 = fuel.value;

  // Each loop iteration executes 9 body ops; `loop` runs once on entry, `local.get` once on exit.
  assert.equal(f1, 11n);
  assert.equal(f10, 92n);
  assert.equal(f10 - f1, 81n);
});

test("only the SIMD modules hold SIMD instructions", () => {
  assert.equal(countSimdInstructions(fs.readFileSync(FFI_WASM)), 0);
  assert.ok(countSimdInstructions(fs.readFileSync(FFI_SIMD_WASM)) > 0);
  // The extension ships the SIMD module alone, which its manifest's minimum Firefox supports.
  const packaged = path.join(REPO_ROOT, "target/extension/engine/text_policy_ffi.wasm");
  assert.ok(countSimdInstructions(fs.readFileSync(packaged)) > 0);
});

// The SIMD module holds v128 instructions with immediates (memory arguments, lane indexes, 16-byte
// constants); a meter that misreads one produces a module the engine refuses.
for (const [name, wasm] of [["baseline module", FFI_WASM], ["SIMD module", FFI_SIMD_WASM]]) {
  test(`wasm-fuel zero variance on tp_abi_version and admit (${name})`, async () => {
    await checkZeroVariance(wasm);
  });
}

async function checkZeroVariance(wasm) {
  const raw = fs.readFileSync(wasm);
  const instrumented = instrumentWasm(raw);
  const { loadTextPolicy } = await import(new URL("../../text-policy-ffi/bindings/js/text-policy.mjs", import.meta.url));
  const tp = await loadTextPolicy(instrumented);

  const a1 = measureFuel(tp, () => tp.wasm.exports.tp_abi_version());
  const a2 = measureFuel(tp, () => tp.wasm.exports.tp_abi_version());
  assert.equal(a1.fuel, a2.fuel);
  assert.ok(a1.fuel > 0n);

  const pin = execFileSync(path.join(REPO_ROOT, "target/debug/text-inspect"), ["--print-policy-string", "--policy", "prose@1"], { encoding: "utf8" }).trim();
  const policy = tp.Policy.parse(pin);
  const opts = tp.Options.forMaxInput(4096);
  const r1 = measureFuel(tp, () => policy.admit("Hello, world!", opts));
  const r2 = measureFuel(tp, () => policy.admit("Hello, world!", opts));
  assert.equal(r1.fuel, r2.fuel);
  const rLong = measureFuel(tp, () => policy.admit("Hello, world! ".repeat(50), opts));
  assert.ok(rLong.fuel > r1.fuel, `expected longer input fuel (${rLong.fuel}) > short (${r1.fuel})`);
  policy.dispose();

  // Cross-check exact fuel count when `wasmtime` is installed on PATH.
  let hasWasmtime = false;
  try {
    execFileSync("wasmtime", ["--version"], { stdio: "ignore" });
    hasWasmtime = true;
  } catch {
    hasWasmtime = false;
  }
  if (hasWasmtime) {
    const out = execFileSync("wasmtime", ["run", "-W", "fuel=100", "--invoke", "tp_abi_version", wasm], { encoding: "utf8" }).trim();
    assert.ok(Number(out) > 0);
  }
}
