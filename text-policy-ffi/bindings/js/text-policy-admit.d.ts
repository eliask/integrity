// Type declarations for text-policy-admit.mjs (the admission-only WebAssembly entry point).

export * from "./text-policy.js";

import type { TextPolicy } from "./text-policy.js";

/**
 * Load the admission-only WebAssembly module (`text_policy_ffi_admit.wasm` by default) and return
 * the API. Experimental calls, `catalogue()` and `explain()` throw `STATUS_UNSUPPORTED`.
 */
export declare function loadTextPolicy(
  source?: Uint8Array | ArrayBuffer | Response | WebAssembly.Module | string | URL,
): Promise<TextPolicy>;
