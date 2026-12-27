// Which build of the debugger's WebAssembly module the engine tests run on: the baseline one, or
// with TEXT_POLICY_TEST_WASM=simd the one built with WebAssembly SIMD. A test file that imports
// this runs again on the SIMD build in the gate.
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
export const BASELINE_WASM = path.join(REPO_ROOT, "target/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm");
export const SIMD_WASM = path.join(REPO_ROOT, "target/wasm-simd/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm");
export const SIMD = process.env.TEXT_POLICY_TEST_WASM === "simd";
export const WASM = SIMD ? SIMD_WASM : BASELINE_WASM;
