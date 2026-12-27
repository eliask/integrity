/**
 * Chooses between the two builds of a text-policy WebAssembly module: one compiled with
 * WebAssembly SIMD (`+simd128`), which is faster, and a baseline one for engines without it.
 *
 * A WebAssembly module cannot test for SIMD itself: an engine that lacks it refuses to load any
 * module holding a SIMD instruction. So the loader asks first, by validating a tiny module with one
 * SIMD instruction, and loads the SIMD build only if the engine accepts it.
 *
 * This file is shared: the debugger's worker imports it as `../shared/wasm-simd.mjs`, and the
 * JavaScript package carries a copy beside its binding as `wasm-simd.mjs`.
 */

/** A module whose one function runs `i32.const 0; i8x16.splat; drop`. */
const SIMD_PROBE = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, // magic, version
  1, 4, 1, 96, 0, 0, // type section: one function type, () -> ()
  3, 2, 1, 0, // function section: one function of that type
  10, 9, 1, 7, 0, 65, 0, 253, 15, 26, 11, // code section: the body above
]);

/** True when this engine validates WebAssembly SIMD. */
export function wasmSimdSupported() {
  return typeof WebAssembly === "object" && WebAssembly.validate(SIMD_PROBE);
}

/**
 * Pick the module to load: `simd` when `useSimd` is true, `baseline` when false, and by
 * `wasmSimdSupported()` when it is undefined. Returns `{ source, simd }`, the chosen one and
 * whether it is the SIMD build.
 */
export function chooseWasmModule(baseline, simd, useSimd) {
  const chosen = useSimd ?? wasmSimdSupported();
  return { source: chosen ? simd : baseline, simd: Boolean(chosen) };
}
