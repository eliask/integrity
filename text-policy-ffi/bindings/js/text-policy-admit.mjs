/**
 * Admission-only entry point for the text-policy WebAssembly module.
 *
 * Defaults to loading `text_policy_ffi_admit.wasm`, or its `_simd` build, beside this module:
 * `Policy.parse`, `Policy.build`, `policy.admit` and `editions`, with every writing-system pack,
 * emoji support and IVD sequence data, and without the inspection, review, transform, describe,
 * check, batch admission, field schema, catalogue or scalar-names surfaces. Use the default `text-policy` entry
 * point when you need those surfaces.
 */
import { loadTextPolicy as loadFull } from "./text-policy.mjs";
import { chooseWasmModule } from "./wasm-simd.mjs";

export {
  ABI_VERSION_MAJOR,
  ABI_VERSION_MINOR,
  CLEANING_COMPLETE,
  CLEANING_INVALID_ENCODING,
  ENCODING_UTF16_BE,
  ENCODING_UTF16_LE,
  ENCODING_UTF16_NATIVE,
  ENCODING_UTF8,
  EXPERIMENTAL_ABI_VERSION,
  INSPECTION_COMPLETE,
  INSPECTION_FORMAT,
  INSPECTION_INVALID_ENCODING,
  OUTCOME_PASS,
  OUTCOME_REFUSE,
  Options,
  POLICY_ERROR_CHECKSUM_MISMATCH,
  POLICY_ERROR_CONFLICTING_LIMITS,
  POLICY_ERROR_DUPLICATE,
  POLICY_ERROR_FEATURE_DISABLED,
  POLICY_ERROR_INTEGER_OUT_OF_RANGE,
  POLICY_ERROR_INVALID_REPERTOIRE_SCALAR,
  POLICY_ERROR_INVALID_SYNTAX,
  POLICY_ERROR_NONCANONICAL,
  POLICY_ERROR_NO_REPAIR,
  POLICY_ERROR_REDUNDANT_SETTING,
  POLICY_ERROR_UNEXPECTED_CHECKSUM,
  POLICY_ERROR_UNKNOWN_ID,
  POLICY_ERROR_UNSUPPORTED_EDITION,
  POLICY_ERROR_UNSUPPORTED_VERSION,
  REVIEW_ATTENTION,
  REVIEW_CLEAR,
  REVIEW_INVALID_ENCODING,
  STATUS_ALLOCATION_FAILED,
  STATUS_BUFFER_TOO_SMALL,
  STATUS_INPUT_TOO_LARGE,
  STATUS_INTERNAL_ERROR,
  STATUS_INVALID_ARGUMENT,
  STATUS_OK,
  STATUS_OUTPUT_CAPACITY,
  STATUS_POLICY_ERROR,
  STATUS_STORAGE_CAPACITY,
  STATUS_UNSUPPORTED,
  TextPolicyError,
  bindInputValidity,
  formatViolation,
  valibotTransform,
  zodTransform,
} from "./text-policy.mjs";

/**
 * Load the admission-only WebAssembly module and return the API. As `text-policy`'s
 * `loadTextPolicy`, with no `wasmSource` it loads `text_policy_ffi_admit_simd.wasm` beside this
 * module if the engine supports WebAssembly SIMD, and `text_policy_ffi_admit.wasm` otherwise.
 */
export async function loadTextPolicy(wasmSource, options = {}) {
  if (wasmSource !== undefined && wasmSource !== null) {
    return loadFull(wasmSource, options);
  }
  const { source, simd } = chooseWasmModule(
    new URL("./text_policy_ffi_admit.wasm", import.meta.url),
    new URL("./text_policy_ffi_admit_simd.wasm", import.meta.url),
    options?.simd,
  );
  const tp = await loadFull(source, options);
  tp.wasm.simd = simd;
  return tp;
}
