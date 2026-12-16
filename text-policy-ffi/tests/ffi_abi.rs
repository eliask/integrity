#![allow(unsafe_code, clippy::cast_lossless)]

use std::ptr;

use text_policy::{JcsValue, Profile};
use text_policy_ffi::*;

const PROSE_UNRESTRICTED_JSON: &[u8] = br#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","ingress":{"mode":"strict","bom":"strip-encoded-signature"},"repertoire":{"mode":"unrestricted"}}"#;
const LABEL_UNRESTRICTED_JSON: &[u8] = br#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"unrestricted"}}"#;
const EMPTY_UNRESTRICTED_JSON: &[u8] = br#"{"schema":1,"semantics":"core@1","edition":"u18.0.0-e18.0-cldr49-r1","edition_digest":"6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded","field":null,"ingress":{"mode":"strict","bom":"text"},"repertoire":{"mode":"unrestricted"},"rules":[]}"#;

fn compile_policy(doc: &[u8]) -> Result<*mut TpPolicy, String> {
    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut err_buf = [0u8; 256];
    let mut err_len = 999usize;
    // SAFETY: All pointers and capacities match local stack buffers.
    let status = unsafe {
        tp_policy_compile(
            doc.as_ptr(),
            doc.len(),
            &raw mut policy,
            err_buf.as_mut_ptr(),
            err_buf.len(),
            &raw mut err_len,
        )
    };
    if status != TP_STATUS_OK || policy.is_null() || err_len != 0 {
        return Err(format!(
            "compile failed: status={status} err_len={err_len} msg={:?}",
            String::from_utf8_lossy(err_buf.get(..err_len.min(err_buf.len())).unwrap_or(&[]))
        ));
    }
    Ok(policy)
}

fn read_sized_json(
    mut call: impl FnMut(*mut u8, usize, *mut usize) -> TpStatus,
) -> Result<String, String> {
    let mut needed = 0usize;
    let probe = call(ptr::null_mut(), 0, &raw mut needed);
    if probe != TP_STATUS_BUFFER_TOO_SMALL && probe != TP_STATUS_OK {
        return Err(format!("size probe returned unexpected status {probe}"));
    }
    let mut buf = vec![0u8; needed];
    let mut written = 0usize;
    let status = call(buf.as_mut_ptr(), buf.len(), &raw mut written);
    if status != TP_STATUS_OK {
        return Err(format!("read returned unexpected status {status}"));
    }
    if written != needed {
        return Err(format!("written {written} != needed {needed}"));
    }
    String::from_utf8(buf).map_err(|e| format!("invalid utf8 json: {e}"))
}

#[test]
fn abi_version_and_null_fail_closed_defaults() {
    assert_eq!(tp_abi_version(), 1);
    // SAFETY: Null pointers are explicitly valid and fail closed.
    unsafe {
        assert_eq!(tp_evaluation_outcome(ptr::null()), TP_OUTCOME_INVALID);
        assert_eq!(tp_evaluation_exhaustion(ptr::null()), TP_EXHAUSTION_NONE);
        assert_eq!(tp_evaluation_refusal_class(ptr::null()), TP_REFUSAL_NONE);
        tp_policy_free(ptr::null_mut());
        tp_evaluation_free(ptr::null_mut());
    }

    let zero_proj = tp_projected_span_t::default();
    assert_eq!(zero_proj.kind, TP_PROJECTION_INVALID);

    let mut budget = tp_budget_t::default();
    // SAFETY: `budget` is a valid stack slot.
    assert_eq!(
        unsafe { tp_budget_for_max_input(1024, &raw mut budget) },
        TP_STATUS_OK
    );
    assert_eq!(budget.input_bytes, 1024);
    assert_eq!(budget.output_bytes, 4096);
    assert_eq!(budget.has_optional_work, 1);
    assert_eq!(budget.has_optional_storage_bytes, 1);

    let mut opts = tp_report_options_t::default();
    // SAFETY: `opts` is a valid stack slot.
    assert_eq!(
        unsafe { tp_report_options_default(&raw mut opts) },
        TP_STATUS_OK
    );
    assert_eq!(opts.counts, 1);
    assert_eq!(opts.findings, 64);
    assert_eq!(opts.observations, 0);
    assert_eq!(opts.refused_candidate, 0);
    assert_eq!(opts.edit_map, 0);

    let doc = br#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"unrestricted"}}"#;
    let mut policy: *mut TpPolicy = ptr::null_mut();
    // SAFETY: Valid schema-1 policy JSON and stack pointer.
    let status = unsafe {
        tp_policy_compile(
            doc.as_ptr(),
            doc.len(),
            &raw mut policy,
            ptr::null_mut(),
            0,
            ptr::null_mut(),
        )
    };
    assert_eq!(status, TP_STATUS_OK);
    let zero_budget = tp_budget_t::default();
    let mut eval_empty: *mut TpEvaluation = ptr::null_mut();
    let mut eval_non_empty: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: `policy`, `zero_budget`, and evaluation slots are valid.
    unsafe {
        assert_eq!(
            tp_evaluate_bytes(
                policy,
                TP_ENCODING_UTF8,
                ptr::null(),
                0,
                &raw const zero_budget,
                ptr::null(),
                &raw mut eval_empty,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval_empty), TP_OUTCOME_PASS);
        assert_eq!(
            tp_evaluate_bytes(
                policy,
                TP_ENCODING_UTF8,
                b"a".as_ptr(),
                1,
                &raw const zero_budget,
                ptr::null(),
                &raw mut eval_non_empty,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval_non_empty), TP_OUTCOME_INCOMPLETE);
        assert_eq!(
            tp_evaluation_exhaustion(eval_non_empty),
            TP_EXHAUSTION_INPUT_BYTES
        );
        tp_evaluation_free(eval_non_empty);
        tp_evaluation_free(eval_empty);
        tp_policy_free(policy);
    }
}

#[test]
fn editions_json_and_buffer_too_small_sizing() {
    let json = match read_sized_json(|buf, cap, len| unsafe {
        // SAFETY: Buffer pointers come from `read_sized_json`.
        tp_editions_json(buf, cap, len)
    }) {
        Ok(s) => s,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    let parsed = JcsValue::parse_str(&json);
    assert!(parsed.is_ok(), "invalid editions json: {json}");
    assert!(json.contains("u18.0.0-e18.0-cldr49-r1"));
    assert!(json.contains("6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded"));

    // Invalid argument checks.
    let mut len = 0usize;
    let mut small = [0u8; 4];
    // SAFETY: Testing invalid args and small buffer.
    unsafe {
        assert_eq!(
            tp_editions_json(small.as_mut_ptr(), 1, ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_editions_json(ptr::null_mut(), 1, &raw mut len),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_editions_json(small.as_mut_ptr(), small.len(), &raw mut len),
            TP_STATUS_BUFFER_TOO_SMALL
        );
        assert!(len > small.len());
    }
}

#[test]
fn policy_compile_errors_and_canonical_digest_parity() {
    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut err_buf = [0u8; 8];
    let mut err_len = 0usize;
    let bad_doc = br#"{"schema":99}"#;

    // SAFETY: Stack pointers valid for call.
    let status = unsafe {
        tp_policy_compile(
            bad_doc.as_ptr(),
            bad_doc.len(),
            &raw mut policy,
            err_buf.as_mut_ptr(),
            err_buf.len(),
            &raw mut err_len,
        )
    };
    assert_eq!(status, TP_STATUS_POLICY_ERROR);
    assert!(policy.is_null());
    assert!(err_len > err_buf.len());

    // Null doc with len == 0 gives policy error (InvalidJson), not crash.
    // SAFETY: `doc_ptr` is null with `doc_len == 0`.
    let status_empty = unsafe {
        tp_policy_compile(
            ptr::null(),
            0,
            &raw mut policy,
            ptr::null_mut(),
            0,
            &raw mut err_len,
        )
    };
    assert_eq!(status_empty, TP_STATUS_POLICY_ERROR);
    assert!(policy.is_null());
    assert!(err_len > 0);

    // Null doc with len > 0 is invalid argument.
    // SAFETY: Testing invalid arg guard.
    assert_eq!(
        unsafe {
            tp_policy_compile(
                ptr::null(),
                5,
                &raw mut policy,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        },
        TP_STATUS_INVALID_ARGUMENT
    );

    // Valid unified @1 label@1 unrestricted & prose@1 unrestricted.
    for doc in [PROSE_UNRESTRICTED_JSON, LABEL_UNRESTRICTED_JSON] {
        let handle = match compile_policy(doc) {
            Ok(p) => p,
            Err(e) => {
                assert!(e.is_empty(), "{e}");
                return;
            }
        };
        let rust_profile = match Profile::from_policy_doc(doc) {
            Ok(p) => p,
            Err(e) => {
                assert!(format!("{e}").is_empty(), "{e}");
                return;
            }
        };

        let mut canon_ptr: *const u8 = ptr::null();
        let mut canon_len = 0usize;
        let mut dig_ptr: *const u8 = ptr::null();
        let mut dig_len = 0usize;
        // SAFETY: `handle` is live and out pointers are valid.
        unsafe {
            assert_eq!(
                tp_policy_canonical_json(handle, &raw mut canon_ptr, &raw mut canon_len),
                TP_STATUS_OK
            );
            assert_eq!(
                tp_policy_digest_hex(handle, &raw mut dig_ptr, &raw mut dig_len),
                TP_STATUS_OK
            );
            let canon = std::str::from_utf8(std::slice::from_raw_parts(canon_ptr, canon_len));
            let dig = std::str::from_utf8(std::slice::from_raw_parts(dig_ptr, dig_len));
            assert_eq!(canon.ok(), rust_profile.effective_policy().ok().as_deref());
            assert_eq!(dig.ok(), rust_profile.policy_digest_hex().ok().as_deref());
            tp_policy_free(handle);
        }
    }
}

#[test]
fn utf8_and_utf16le_bom_nfc_projection_and_ownership_independence() {
    let policy = match compile_policy(PROSE_UNRESTRICTED_JSON) {
        Ok(p) => p,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    let mut budget = tp_budget_t::default();
    let mut opts = tp_report_options_t::default();
    // SAFETY: Stack pointers valid.
    unsafe {
        assert_eq!(tp_budget_for_max_input(1024, &raw mut budget), TP_STATUS_OK);
        assert_eq!(tp_report_options_default(&raw mut opts), TP_STATUS_OK);
    }
    opts.edit_map = 1;
    opts.observations = 16;

    // Input: UTF-8 BOM + "e\u0301 @name" (12 bytes) in a mutable buffer we overwrite afterwards.
    let mut input_buf = vec![
        0xEF, 0xBB, 0xBF, b'e', 0xCC, 0x81, b' ', b'@', b'n', b'a', b'm', b'e',
    ];
    let mut eval: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: All pointers valid.
    let status = unsafe {
        tp_evaluate_bytes(
            policy,
            TP_ENCODING_UTF8,
            input_buf.as_ptr(),
            input_buf.len(),
            &raw const budget,
            &raw const opts,
            &raw mut eval,
        )
    };
    assert_eq!(status, TP_STATUS_OK);
    assert!(!eval.is_null());

    // Mutate and drop the caller input buffer to prove `TpEvaluation` does not borrow it.
    input_buf.fill(b'X');
    drop(input_buf);

    // SAFETY: `eval` is live.
    unsafe {
        assert_eq!(tp_evaluation_outcome(eval), TP_OUTCOME_PASS);
        assert_eq!(tp_evaluation_exhaustion(eval), TP_EXHAUSTION_NONE);
        assert_eq!(tp_evaluation_refusal_class(eval), TP_REFUSAL_NONE);

        let mut acc_ptr: *const u8 = ptr::null();
        let mut acc_len = 0usize;
        assert_eq!(
            tp_evaluation_accepted_utf8(eval, &raw mut acc_ptr, &raw mut acc_len),
            TP_STATUS_OK
        );
        let accepted = std::slice::from_raw_parts(acc_ptr, acc_len);
        assert_eq!(accepted, "\u{00e9} @name".as_bytes());

        // Refusal JSON is unsupported on Pass.
        let mut ref_len = 123usize;
        assert_eq!(
            tp_evaluation_refusal_json(eval, ptr::null_mut(), 0, &raw mut ref_len),
            TP_STATUS_UNSUPPORTED
        );
        assert_eq!(ref_len, 0);
    }

    let ledger_json = match read_sized_json(|b, c, l| unsafe {
        // SAFETY: `eval` is live.
        tp_evaluation_ledger_json(eval, b, c, l)
    }) {
        Ok(s) => s,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    assert!(JcsValue::parse_str(&ledger_json).is_ok());
    assert!(ledger_json.contains("\"rule\":\"non-nfc@1\""));
    assert!(ledger_json.contains("\"impact\":\"spelling\""));
    assert!(ledger_json.contains("\"original_attribution\""));
    assert!(ledger_json.contains("\"output_span\":[0,2]"));

    let report_json = match read_sized_json(|b, c, l| unsafe {
        // SAFETY: `eval` is live.
        tp_evaluation_report_json(eval, b, c, l)
    }) {
        Ok(s) => s,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    assert!(JcsValue::parse_str(&report_json).is_ok());
    assert!(report_json.contains("\"consumed_signature\":[0,3]"));
    assert!(report_json.contains("\"sources\""));
    assert!(report_json.contains("\"usage\""));
    assert!(report_json.contains("\"counts_state\":{\"kind\":\"complete\"}"));
    assert!(report_json.contains("\"findings_state\":{\"kind\":\"complete\"}"));
    assert!(report_json.contains("\"observations_state\":{\"kind\":\"complete\"}"));
    assert!(report_json.contains("\"diagnostic_candidate\":null"));

    // Invalid argument and small buffer checks on JSON accessors must not mutate outcome.
    let mut small = [0u8; 4];
    let mut needed = 0usize;
    // SAFETY: `eval` is live.
    unsafe {
        assert_eq!(
            tp_evaluation_ledger_json(eval, ptr::null_mut(), 1, &raw mut needed),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_evaluation_ledger_json(eval, small.as_mut_ptr(), 1, ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_evaluation_report_json(eval, ptr::null_mut(), 1, &raw mut needed),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_evaluation_report_json(eval, small.as_mut_ptr(), 1, ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_evaluation_refusal_json(eval, ptr::null_mut(), 1, &raw mut needed),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_evaluation_refusal_json(eval, small.as_mut_ptr(), 1, ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_evaluation_report_json(eval, small.as_mut_ptr(), small.len(), &raw mut needed),
            TP_STATUS_BUFFER_TOO_SMALL
        );
        assert!(needed > 4);
        assert_eq!(tp_evaluation_outcome(eval), TP_OUTCOME_PASS);
    }

    // Span projections across BOM + NFC:
    let mut proj = tp_projected_span_t::default();
    // SAFETY: `eval` and `proj` are valid.
    unsafe {
        // "@name" at [7, 12) -> [3, 8)
        assert_eq!(
            tp_evaluation_project_span(eval, 7, 12, 1024, &raw mut proj),
            TP_STATUS_OK
        );
        assert_eq!(proj.kind, TP_PROJECTION_EXACT);
        assert_eq!(proj.start, 3);
        assert_eq!(proj.end, 8);

        // Partial "e" of "e\u0301" at [3, 4) -> ambiguous [0, 2)
        assert_eq!(
            tp_evaluation_project_span(eval, 3, 4, 1024, &raw mut proj),
            TP_STATUS_OK
        );
        assert_eq!(proj.kind, TP_PROJECTION_AMBIGUOUS);
        assert_eq!(proj.start, 0);
        assert_eq!(proj.end, 2);

        // Consumed BOM at [0, 3) -> deleted left at 0
        assert_eq!(
            tp_evaluation_project_span(eval, 0, 3, 1024, &raw mut proj),
            TP_STATUS_OK
        );
        assert_eq!(proj.kind, TP_PROJECTION_DELETED_LEFT);
        assert_eq!(proj.offset, 0);
        assert_eq!(proj.affinity, TP_AFFINITY_LEFT);

        // Zero work budget -> unavailable
        assert_eq!(
            tp_evaluation_project_span(eval, 7, 12, 0, &raw mut proj),
            TP_STATUS_OK
        );
        assert_eq!(proj.kind, TP_PROJECTION_UNAVAILABLE);

        // Invalid range -> INVALID_ARGUMENT and TP_PROJECTION_INVALID
        assert_eq!(
            tp_evaluation_project_span(eval, 10, 5, 1024, &raw mut proj),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(proj.kind, TP_PROJECTION_INVALID);

        tp_evaluation_free(eval);
    }

    // Also test UTF-16LE with BOM + NFC + empty input with null ptr.
    let utf16le_bom_nfc: [u8; 8] = [0xFF, 0xFE, b'e', 0x00, 0x01, 0x03, b'a', 0x00];
    let mut eval_le: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: All pointers valid.
    unsafe {
        assert_eq!(
            tp_evaluate_bytes(
                policy,
                TP_ENCODING_UTF16_LE,
                utf16le_bom_nfc.as_ptr(),
                utf16le_bom_nfc.len(),
                &raw const budget,
                &raw const opts,
                &raw mut eval_le,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval_le), TP_OUTCOME_PASS);
        assert_eq!(
            tp_evaluation_project_span(eval_le, 0, 2, 1024, &raw mut proj),
            TP_STATUS_OK
        );
        assert_eq!(proj.kind, TP_PROJECTION_DELETED_LEFT);
        assert_eq!(
            tp_evaluation_project_span(eval_le, 6, 8, 1024, &raw mut proj),
            TP_STATUS_OK
        );
        assert_eq!(proj.kind, TP_PROJECTION_EXACT);
        assert_eq!(proj.start, 2);
        assert_eq!(proj.end, 3);
        tp_evaluation_free(eval_le);

        // Empty input with NULL pointer is valid.
        let mut eval_empty: *mut TpEvaluation = ptr::null_mut();
        assert_eq!(
            tp_evaluate_bytes(
                policy,
                TP_ENCODING_UTF8,
                ptr::null(),
                0,
                &raw const budget,
                ptr::null(),
                &raw mut eval_empty,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval_empty), TP_OUTCOME_PASS);
        tp_evaluation_free(eval_empty);
        tp_policy_free(policy);
    }
}

#[test]
fn utf16_native_lone_surrogates_embedded_nul_and_refusals() {
    let prose = match compile_policy(PROSE_UNRESTRICTED_JSON) {
        Ok(p) => p,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    let allow_nul = match compile_policy(EMPTY_UNRESTRICTED_JSON) {
        Ok(p) => p,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    let mut budget = tp_budget_t::default();
    let mut opts = tp_report_options_t::default();
    // SAFETY: Stack pointers valid.
    unsafe {
        assert_eq!(tp_budget_for_max_input(1024, &raw mut budget), TP_STATUS_OK);
        assert_eq!(tp_report_options_default(&raw mut opts), TP_STATUS_OK);
    }
    opts.refused_candidate = 1;

    // 1. Lone surrogate in native UTF-16.
    let lone_high: [u16; 2] = [0x0061, 0xD800];
    let mut eval: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: Pointers valid.
    unsafe {
        assert_eq!(
            tp_evaluate_utf16(
                prose,
                lone_high.as_ptr(),
                lone_high.len(),
                &raw const budget,
                &raw const opts,
                &raw mut eval,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval), TP_OUTCOME_REFUSE);
        assert_eq!(
            tp_evaluation_refusal_class(eval),
            TP_REFUSAL_INVALID_ENCODING
        );
        let mut acc_ptr: *const u8 = ptr::null();
        let mut acc_len = 0usize;
        assert_eq!(
            tp_evaluation_accepted_utf8(eval, &raw mut acc_ptr, &raw mut acc_len),
            TP_STATUS_UNSUPPORTED
        );
        assert!(acc_ptr.is_null());
        assert_eq!(acc_len, 0);
    }
    let ref_json = match read_sized_json(|b, c, l| unsafe {
        // SAFETY: `eval` is live.
        tp_evaluation_refusal_json(eval, b, c, l)
    }) {
        Ok(s) => s,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    assert!(JcsValue::parse_str(&ref_json).is_ok());
    assert!(ref_json.contains("\"class\":\"invalid_encoding\""));
    assert!(ref_json.contains("\"kind\":\"unpaired_high_surrogate\""));
    assert!(ref_json.contains("\"spans\":[[1,2]]"));
    let mut ref_invalid_buf = [0u8; 4];
    let mut ref_invalid_len = 0usize;
    // SAFETY: `eval` is live.
    unsafe {
        assert_eq!(
            tp_evaluation_refusal_json(eval, ptr::null_mut(), 1, &raw mut ref_invalid_len),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_evaluation_refusal_json(eval, ref_invalid_buf.as_mut_ptr(), 1, ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
        tp_evaluation_free(eval);
    }

    // 2. Embedded NUL in native UTF-16: refused by prose@1, accepted by empty-rules policy.
    let nul_units: [u16; 3] = [0x0061, 0x0000, 0x0062];
    let mut eval_ref: *mut TpEvaluation = ptr::null_mut();
    let mut eval_pass: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: Pointers valid.
    unsafe {
        assert_eq!(
            tp_evaluate_utf16(
                prose,
                nul_units.as_ptr(),
                nul_units.len(),
                &raw const budget,
                &raw const opts,
                &raw mut eval_ref,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval_ref), TP_OUTCOME_REFUSE);
        assert_eq!(tp_evaluation_refusal_class(eval_ref), TP_REFUSAL_RULE);

        assert_eq!(
            tp_evaluate_utf16(
                allow_nul,
                nul_units.as_ptr(),
                nul_units.len(),
                &raw const budget,
                &raw const opts,
                &raw mut eval_pass,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval_pass), TP_OUTCOME_PASS);
        let mut ptr_out: *const u8 = ptr::null();
        let mut len_out = 0usize;
        assert_eq!(
            tp_evaluation_accepted_utf8(eval_pass, &raw mut ptr_out, &raw mut len_out),
            TP_STATUS_OK
        );
        assert_eq!(std::slice::from_raw_parts(ptr_out, len_out), b"a\0b");
        tp_evaluation_free(eval_ref);
        tp_evaluation_free(eval_pass);
    }

    // 3. Odd UTF-16BE byte length.
    let odd_be = [0x00u8, b'a', b'b'];
    let mut eval_odd: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: Pointers valid.
    unsafe {
        assert_eq!(
            tp_evaluate_bytes(
                prose,
                TP_ENCODING_UTF16_BE,
                odd_be.as_ptr(),
                odd_be.len(),
                &raw const budget,
                &raw const opts,
                &raw mut eval_odd,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval_odd), TP_OUTCOME_REFUSE);
        assert_eq!(
            tp_evaluation_refusal_class(eval_odd),
            TP_REFUSAL_INVALID_ENCODING
        );
        tp_evaluation_free(eval_odd);
    }

    // 4. Incomplete work exhaustion & zero-initialized budget fails closed.
    let zero_budget = tp_budget_t::default();
    let mut eval_inc: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: Pointers valid.
    unsafe {
        assert_eq!(
            tp_evaluate_bytes(
                prose,
                TP_ENCODING_UTF8,
                b"hello".as_ptr(),
                5,
                &raw const zero_budget,
                ptr::null(),
                &raw mut eval_inc,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval_inc), TP_OUTCOME_INCOMPLETE);
        assert_eq!(
            tp_evaluation_exhaustion(eval_inc),
            TP_EXHAUSTION_INPUT_BYTES
        );
        tp_evaluation_free(eval_inc);

        // Encoding UTF16_NATIVE rejected on tp_evaluate_bytes.
        let mut dummy: *mut TpEvaluation = ptr::null_mut();
        assert_eq!(
            tp_evaluate_bytes(
                prose,
                TP_ENCODING_UTF16_NATIVE,
                ptr::null(),
                0,
                &raw const budget,
                ptr::null(),
                &raw mut dummy,
            ),
            TP_STATUS_UNSUPPORTED
        );

        // Unaligned UTF-16 pointer rejected cleanly.
        let raw_bytes = [0u8; 6];
        let unaligned = raw_bytes.as_ptr().add(1).cast::<u16>();
        assert_eq!(
            tp_evaluate_utf16(
                prose,
                unaligned,
                1,
                &raw const budget,
                ptr::null(),
                &raw mut dummy,
            ),
            TP_STATUS_INVALID_ARGUMENT
        );

        tp_policy_free(prose);
        tp_policy_free(allow_nul);
    }
}

#[test]
fn refusal_classes_and_wasm_allocator() {
    // Test limit refusals and repair conflict refusals.
    let limit_policy_doc = br#"{"schema":1,"semantics":"core@1","edition":"u18.0.0-e18.0-cldr49-r1","edition_digest":"6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded","field":null,"ingress":{"mode":"strict","bom":"text"},"repertoire":{"mode":"unrestricted"},"rules":[{"id":"line-end-whitespace@1","action":"repair","stages":["repair-input","output-postcondition"]}],"limits":{"bytes":{"min":2,"max":4}}}"#;
    let policy = match compile_policy(limit_policy_doc) {
        Ok(p) => p,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    let mut budget = tp_budget_t::default();
    // SAFETY: Stack pointer valid.
    unsafe {
        assert_eq!(tp_budget_for_max_input(1024, &raw mut budget), TP_STATUS_OK);
    }

    let mut eval_min: *mut TpEvaluation = ptr::null_mut();
    let mut eval_max: *mut TpEvaluation = ptr::null_mut();
    let mut eval_conf: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: Pointers valid.
    unsafe {
        assert_eq!(
            tp_evaluate_bytes(
                policy,
                TP_ENCODING_UTF8,
                b"a".as_ptr(),
                1,
                &raw const budget,
                ptr::null(),
                &raw mut eval_min,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_refusal_class(eval_min), TP_REFUSAL_MIN_LIMIT);

        assert_eq!(
            tp_evaluate_bytes(
                policy,
                TP_ENCODING_UTF8,
                b"abcdef".as_ptr(),
                6,
                &raw const budget,
                ptr::null(),
                &raw mut eval_max,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_refusal_class(eval_max), TP_REFUSAL_MAX_LIMIT);

        let conflict_in = "a \u{0301}".as_bytes();
        assert_eq!(
            tp_evaluate_bytes(
                policy,
                TP_ENCODING_UTF8,
                conflict_in.as_ptr(),
                conflict_in.len(),
                &raw const budget,
                ptr::null(),
                &raw mut eval_conf,
            ),
            TP_STATUS_OK
        );
        assert_eq!(
            tp_evaluation_refusal_class(eval_conf),
            TP_REFUSAL_REPAIR_CONFLICT
        );
    }

    let max_json = match read_sized_json(|b, c, l| unsafe {
        // SAFETY: `eval_max` is live.
        tp_evaluation_refusal_json(eval_max, b, c, l)
    }) {
        Ok(s) => s,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    assert!(max_json.contains("\"class\":\"max_limit_exceeded\""));
    assert!(max_json.contains("\"fits_through\""));

    let conf_json = match read_sized_json(|b, c, l| unsafe {
        // SAFETY: `eval_conf` is live.
        tp_evaluation_refusal_json(eval_conf, b, c, l)
    }) {
        Ok(s) => s,
        Err(e) => {
            assert!(e.is_empty(), "{e}");
            return;
        }
    };
    assert!(conf_json.contains("\"class\":\"repair_conflict\""));
    assert!(conf_json.contains("\"changes_grapheme_segmentation\""));

    // SAFETY: Handles are live.
    unsafe {
        tp_evaluation_free(eval_min);
        tp_evaluation_free(eval_max);
        tp_evaluation_free(eval_conf);
        tp_policy_free(policy);
    }

    // WebAssembly allocator checks.
    let zero_ptr = tp_wasm_alloc(0);
    assert!(!zero_ptr.is_null());
    assert_eq!((zero_ptr as usize) % 8, 0);
    // SAFETY: `zero_ptr` came from `tp_wasm_alloc(0)`.
    unsafe {
        tp_wasm_dealloc(zero_ptr, 0);
        tp_wasm_dealloc(ptr::null_mut(), 16);
    }

    let buf = tp_wasm_alloc(64);
    assert!(!buf.is_null());
    assert_eq!((buf as usize) % 8, 0);
    // SAFETY: `buf` is valid for 64 bytes and was allocated with size 64.
    unsafe {
        ptr::write_bytes(buf, 0xAB, 64);
        tp_wasm_dealloc(buf, 64);
    }

    // Overflow size fails cleanly with NULL instead of aborting.
    assert!(tp_wasm_alloc(usize::MAX).is_null());
}

fn borrowed(
    policy: *const TpPolicy,
    call: unsafe extern "C" fn(*const TpPolicy, *mut *const u8, *mut usize) -> TpStatus,
) -> String {
    let mut out_ptr: *const u8 = ptr::null();
    let mut out_len = 0usize;
    // SAFETY: `policy` is a live handle and the out slots are valid stack locations.
    unsafe {
        assert_eq!(
            call(policy, &raw mut out_ptr, &raw mut out_len),
            TP_STATUS_OK
        );
        String::from_utf8(std::slice::from_raw_parts(out_ptr, out_len).to_vec()).unwrap_or_default()
    }
}

fn compile_string(text: &str) -> (TpStatus, *mut TpPolicy, String) {
    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut err_buf = [0u8; 512];
    let mut err_len = 999usize;
    // SAFETY: All pointers and capacities match local stack buffers.
    let status = unsafe {
        tp_policy_compile_string(
            text.as_ptr(),
            text.len(),
            &raw mut policy,
            err_buf.as_mut_ptr(),
            err_buf.len(),
            &raw mut err_len,
        )
    };
    let message = String::from_utf8_lossy(err_buf.get(..err_len.min(err_buf.len())).unwrap_or(&[]));
    (status, policy, message.into_owned())
}

#[test]
fn policy_strings_compile_format_and_refuse_like_the_vectors() {
    let vectors = JcsValue::parse_with_limits(
        include_bytes!("../../text-policy/spec/vectors/vectors.json"),
        text_policy::ParseLimits::new(1024 * 1024, 32, 4096, 4096),
    )
    .ok();
    let groups = vectors
        .as_ref()
        .and_then(JcsValue::as_object)
        .and_then(|root| root.get("policy_strings"))
        .and_then(JcsValue::as_object);
    let group = |name: &str| {
        groups
            .and_then(|groups| groups.get(name))
            .and_then(JcsValue::as_object)
            .map(|group| group.entries().to_vec())
            .unwrap_or_default()
    };
    let text = |entry: &JcsValue, key: &str| {
        entry
            .as_object()
            .and_then(|entry| entry.get(key))
            .and_then(JcsValue::as_str)
            .unwrap_or_default()
            .to_owned()
    };

    let valid = group("valid");
    assert!(valid.len() >= 16);
    for (name, entry) in &valid {
        let string = text(entry, "string");
        for input in [string.clone(), text(entry, "short")] {
            let (status, handle, message) = compile_string(&input);
            assert_eq!(status, TP_STATUS_OK, "{name}: {message}");
            assert_eq!(borrowed(handle, tp_policy_string), string, "{name}");
            assert_eq!(
                borrowed(handle, tp_policy_canonical_json),
                text(entry, "canonical")
            );
            assert_eq!(
                borrowed(handle, tp_policy_digest_hex),
                text(entry, "sha256")
            );
            // SAFETY: `handle` was returned by `tp_policy_compile_string` above.
            unsafe { tp_policy_free(handle) };
        }
        let canonical = text(entry, "canonical");
        let handle = compile_policy(canonical.as_bytes()).unwrap_or(ptr::null_mut());
        assert_eq!(borrowed(handle, tp_policy_string), string, "{name}");
        // SAFETY: `handle` was returned by `tp_policy_compile` above.
        unsafe { tp_policy_free(handle) };
    }

    let invalid = group("invalid");
    assert!(invalid.len() >= 40);
    for (name, entry) in &invalid {
        let (status, handle, message) = compile_string(&text(entry, "string"));
        assert_eq!(status, TP_STATUS_POLICY_ERROR, "{name}");
        assert!(handle.is_null(), "{name}");
        assert!(message.contains("(bytes "), "{name}: {message}");
    }

    let prose = "tp1:u18.0.0-e18.0-cldr49-r1:prose@1:latin@1:4b4c804777481ace";
    let (_, _, message) = compile_string(prose);
    assert!(message.contains("checksum"), "{message}");

    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut out_ptr: *const u8 = ptr::null();
    let mut out_len = 7usize;
    // SAFETY: Null arguments are rejected before any read or write through them.
    unsafe {
        assert_eq!(
            tp_policy_compile_string(
                ptr::null(),
                4,
                &raw mut policy,
                ptr::null_mut(),
                0,
                ptr::null_mut()
            ),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_policy_compile_string(
                ptr::null(),
                0,
                &raw mut policy,
                ptr::null_mut(),
                0,
                ptr::null_mut()
            ),
            TP_STATUS_POLICY_ERROR
        );
        assert!(policy.is_null());
        assert_eq!(
            tp_policy_string(ptr::null(), &raw mut out_ptr, &raw mut out_len),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert!(out_ptr.is_null());
        assert_eq!(out_len, 0);
    }
}

const SPACES_AND_DIRECTION_JSON: &[u8] = br#"{"schema":1,"semantics":"core@1","edition":"u18.0.0-e18.0-cldr49-r1","edition_digest":"6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded","field":null,"ingress":{"mode":"strict","bom":"text"},"repertoire":{"mode":"unrestricted"},"rules":[{"id":"bidi-controls@1","action":"reject","stages":["candidate-rejection","output-rejection"]},{"id":"space-variants@1","action":"reject","stages":["candidate-rejection","output-rejection"]}]}"#;

fn report_with_findings_cap(doc: &[u8], text: &str, findings: u32) -> (String, String) {
    let compiled = compile_policy(doc);
    assert!(compiled.is_ok(), "{compiled:?}");
    let policy = compiled.unwrap_or(ptr::null_mut());
    let mut budget = tp_budget_t::default();
    let mut opts = tp_report_options_t::default();
    // SAFETY: Stack pointers valid.
    unsafe {
        assert_eq!(tp_budget_for_max_input(1024, &raw mut budget), TP_STATUS_OK);
        assert_eq!(tp_report_options_default(&raw mut opts), TP_STATUS_OK);
    }
    opts.findings = findings;
    let mut eval: *mut TpEvaluation = ptr::null_mut();
    // SAFETY: All pointers valid for the call.
    let status = unsafe {
        tp_evaluate_bytes(
            policy,
            TP_ENCODING_UTF8,
            text.as_ptr(),
            text.len(),
            &raw const budget,
            &raw const opts,
            &raw mut eval,
        )
    };
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: `eval` is live until freed below.
    let report = read_sized_json(|b, c, l| unsafe { tp_evaluation_report_json(eval, b, c, l) });
    // SAFETY: `eval` is live until freed below.
    let refusal = read_sized_json(|b, c, l| unsafe { tp_evaluation_refusal_json(eval, b, c, l) });
    // SAFETY: Both handles came from this test and are freed once.
    unsafe {
        tp_evaluation_free(eval);
        tp_policy_free(policy);
    }
    (report.unwrap_or_default(), refusal.unwrap_or_default())
}

#[test]
fn a_capped_findings_list_reads_truncated_and_findings_name_their_characters() {
    let text = "a\u{00A0}b\u{00A0}c\u{202E}d";
    let (whole, refusal) = report_with_findings_cap(SPACES_AND_DIRECTION_JSON, text, 8);
    assert!(JcsValue::parse_str(&whole).is_ok(), "{whole}");
    assert!(
        whole.contains("\"findings_state\":{\"kind\":\"complete\"}"),
        "{whole}"
    );
    assert!(whole.contains("\"omitted_findings\":0"), "{whole}");
    assert!(
        whole.contains("\"name\":\"RIGHT-TO-LEFT OVERRIDE\",\"scalar\":8238"),
        "{whole}"
    );
    assert_eq!(
        whole
            .matches("\"name\":\"NO-BREAK SPACE\",\"scalar\":160")
            .count(),
        2,
        "{whole}"
    );
    assert!(
        refusal.contains("\"name\":\"RIGHT-TO-LEFT OVERRIDE\",\"scalar\":8238"),
        "{refusal}"
    );

    let (capped, _) = report_with_findings_cap(SPACES_AND_DIRECTION_JSON, text, 1);
    assert!(
        capped.contains("\"findings_state\":{\"kind\":\"truncated\"}"),
        "{capped}"
    );
    assert!(capped.contains("\"omitted_findings\":2"), "{capped}");

    let (omitted, _) = report_with_findings_cap(SPACES_AND_DIRECTION_JSON, text, 0);
    assert!(
        omitted.contains("\"findings_state\":{\"kind\":\"omitted\"}"),
        "{omitted}"
    );

    let styled = String::from_utf8_lossy(SPACES_AND_DIRECTION_JSON)
        .replace("bidi-controls@1", "styled-alphanumerics@1");
    let (squared, _) = report_with_findings_cap(styled.as_bytes(), "m\u{00B2}", 8);
    assert!(
        squared.contains("{\"attribution\":{\"kind\":\"exact\",\"source\":1,\"span\":[1,3]},\"decomposition_tag\":\"<super>\",\"kind\":\"styled_compatibility\",\"matcher\":\"styled-alphanumerics@1\",\"name\":\"SUPERSCRIPT TWO\",\"scalar\":178}"),
        "{squared}"
    );
    assert!(whole.contains("\"decomposition_tag\":null"), "{whole}");
}

fn scripts_utf16(text: &str, budget: &tp_budget_t) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    read_sized_json(|b, c, l| {
        // SAFETY: `units` and `budget` outlive the call; `b`, `c` and `l` follow the probe protocol.
        unsafe { tp_scripts_utf16(units.as_ptr(), units.len(), budget, b, c, l) }
    })
    .unwrap_or_default()
}

#[test]
fn scripts_json_counts_each_script_extensions_value_within_the_budget() {
    let mut budget = tp_budget_t::default();
    // SAFETY: Stack pointer valid.
    unsafe {
        assert_eq!(tp_budget_for_max_input(4096, &raw mut budget), TP_STATUS_OK);
    }

    // "ภาษาไทย" and an Arabic word with a comma.
    let thai = scripts_utf16(
        "\u{0E20}\u{0E32}\u{0E29}\u{0E32}\u{0E44}\u{0E17}\u{0E22}",
        &budget,
    );
    assert!(JcsValue::parse_str(&thai).is_ok(), "{thai}");
    assert!(
        thai.starts_with(
            "{\"counts\":[{\"scalars\":7,\"scripts\":[{\"code\":\"Thai\",\"name\":\"Thai\"}]}],\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"encoding\":null,\"exhaustion\":null,\"outcome\":\"complete\",\"usage\":{"
        ),
        "{thai}"
    );
    let arabic = "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}\u{060C} ok";
    let from_bytes = read_sized_json(|b, c, l| {
        // SAFETY: `arabic` and `budget` outlive the call.
        unsafe {
            tp_scripts_bytes(
                TP_ENCODING_UTF8,
                arabic.as_ptr(),
                arabic.len(),
                &raw const budget,
                b,
                c,
                l,
            )
        }
    })
    .unwrap_or_default();
    assert!(
        from_bytes.starts_with(
            "{\"counts\":[{\"scalars\":5,\"scripts\":[{\"code\":\"Arab\",\"name\":\"Arabic\"}]},{\"scalars\":2,\"scripts\":[{\"code\":\"Latn\",\"name\":\"Latin\"}]},{\"scalars\":1,\"scripts\":[{\"code\":\"Arab\",\"name\":\"Arabic\"},{\"code\":\"Gara\",\"name\":\"Garay\"},"
        ),
        "{from_bytes}"
    );
    // The same counts from UTF-16; only the decoding usage differs.
    let counts = |json: &str| {
        json.split(",\"usage\"")
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    assert_eq!(counts(&scripts_utf16(arabic, &budget)), counts(&from_bytes));

    // A budget that runs out reports where, with no counts.
    let mut short = budget;
    short.work = 3;
    let cut = scripts_utf16(arabic, &short);
    assert!(
        cut.starts_with("{\"counts\":[],\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"encoding\":null,\"exhaustion\":\"work\",\"outcome\":\"incomplete\",\"usage\":null}"),
        "{cut}"
    );
    let invalid = read_sized_json(|b, c, l| {
        // SAFETY: The literal and `budget` outlive the call.
        unsafe {
            tp_scripts_bytes(
                TP_ENCODING_UTF8,
                b"a\xFF".as_ptr(),
                2,
                &raw const budget,
                b,
                c,
                l,
            )
        }
    })
    .unwrap_or_default();
    assert!(
        invalid.contains("\"outcome\":\"invalid-encoding\""),
        "{invalid}"
    );
    assert!(
        invalid.contains("\"encoding\":{\"kind\":\"invalid_utf8\",\"source\":1,\"span\":[1,2]}"),
        "{invalid}"
    );

    // Arguments fail closed.
    let mut needed = 0usize;
    let mut small = [0u8; 8];
    // SAFETY: Null and short arguments are rejected before any read or write through them.
    unsafe {
        assert_eq!(
            tp_scripts_utf16(
                ptr::null(),
                0,
                ptr::null(),
                small.as_mut_ptr(),
                8,
                &raw mut needed
            ),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_scripts_bytes(
                TP_ENCODING_UTF16_NATIVE,
                ptr::null(),
                0,
                &raw const budget,
                small.as_mut_ptr(),
                8,
                &raw mut needed
            ),
            TP_STATUS_UNSUPPORTED
        );
        assert_eq!(
            tp_scripts_bytes(
                TP_ENCODING_UTF8,
                ptr::null(),
                0,
                &raw const budget,
                small.as_mut_ptr(),
                8,
                &raw mut needed
            ),
            TP_STATUS_BUFFER_TOO_SMALL
        );
    }
    assert!(needed > 8);
}

/// `tp_editions_json` lists exactly the editions a policy can name: each listed edition compiles.
#[test]
fn every_listed_edition_compiles() {
    let json = read_sized_json(|buf, cap, len| unsafe {
        // SAFETY: Buffer pointers come from `read_sized_json`.
        tp_editions_json(buf, cap, len)
    })
    .unwrap_or_default();
    let editions = JcsValue::parse_str(&json).ok();
    let listed = editions
        .as_ref()
        .and_then(JcsValue::as_array)
        .unwrap_or_default();
    for edition in listed {
        let id = edition
            .as_object()
            .and_then(|object| object.get("id"))
            .and_then(JcsValue::as_str)
            .unwrap_or_default();
        let doc = format!(
            r#"{{"schema":1,"edition":"{id}","field":"prose@1","repertoire":{{"mode":"unrestricted"}}}}"#
        );
        let policy = compile_policy(doc.as_bytes());
        assert!(
            policy.is_ok(),
            "{id} is listed but does not compile: {policy:?}"
        );
        // SAFETY: The handle came from `compile_policy` and is freed once.
        unsafe { tp_policy_free(policy.unwrap_or(ptr::null_mut())) };
    }
}
