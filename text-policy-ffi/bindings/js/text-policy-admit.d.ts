// Type declarations for text-policy-admit.mjs (the admission-only WebAssembly entry point).

export * from "./text-policy.js";

import type { LoadOptions, TextPolicy } from "./text-policy.js";

/**
 * Load the admission-only WebAssembly module and return the API. With no `source`, it loads
 * `text_policy_ffi_admit_simd.wasm` beside the module if the engine supports WebAssembly SIMD and
 * `text_policy_ffi_admit.wasm` otherwise. Experimental calls, `catalogue()` and `explain()` throw `STATUS_UNSUPPORTED`.
 */
export declare function loadTextPolicy(
  source?: Uint8Array | ArrayBuffer | Response | WebAssembly.Module | string | URL,
  options?: LoadOptions,
): Promise<TextPolicy>;
