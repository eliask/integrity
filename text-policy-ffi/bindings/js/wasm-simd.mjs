// In a checkout this re-exports the shared source; the package and the browser extension carry
// that file's content here instead, so the binding's import resolves beside it.
export * from "../../../web/shared/wasm-simd.mjs";
