#![allow(unsafe_code, clippy::cast_lossless)]

#[allow(dead_code)]
#[path = "../../text-policy/src/json.rs"]
mod json;
use json::JcsValue;

use std::ptr;

use text_policy_ffi::*;

const EDITION: &str = "u18.0.0-e18.0-cldr49-r1";
const EDITION_DIGEST: &str = "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded";

/// One builder call.
#[derive(Clone, Copy)]
enum Set<'a> {
    Preset(&'a str),
    Action(&'a str, TpAction),
    Any,
    Pack(&'a str),
    Limit(TpUnit, Option<u64>, Option<u64>),
    Bom(TpBom),
}

/// `prose@1` with any character, stripping an encoded signature.
const PROSE_STRIP: &[Set<'static>] = &[Set::Preset("prose@1"), Set::Any, Set::Bom(TP_BOM_STRIP)];

fn apply(builder: *mut TpPolicyBuilder, set: Set<'_>) -> TpStatus {
    // SAFETY: `builder` is null or live, and every ID outlives the call.
    unsafe {
        match set {
            Set::Preset(id) => tp_policy_builder_preset(builder, id.as_ptr(), id.len()),
            Set::Action(id, action) => {
                tp_policy_builder_action(builder, id.as_ptr(), id.len(), action)
            }
            Set::Any => tp_policy_builder_repertoire_any(builder),
            Set::Pack(id) => tp_policy_builder_repertoire_pack(builder, id.as_ptr(), id.len()),
            Set::Limit(unit, min, max) => tp_policy_builder_limit(
                builder,
                unit,
                u8::from(min.is_some()),
                min.unwrap_or(0),
                u8::from(max.is_some()),
                max.unwrap_or(0),
            ),
            Set::Bom(bom) => tp_policy_builder_bom(builder, bom),
        }
    }
}

fn new_builder(edition: &str) -> *mut TpPolicyBuilder {
    let mut builder: *mut TpPolicyBuilder = ptr::null_mut();
    // SAFETY: `edition` outlives the call and `builder` is a valid stack slot.
    let status =
        unsafe { tp_policy_builder_new(edition.as_ptr(), edition.len(), &raw mut builder) };
    assert_eq!(status, TP_STATUS_OK, "{edition}");
    assert!(!builder.is_null());
    builder
}

/// Build from `builder`: the status, the policy (null unless the status is OK) and the diagnostic.
fn build_from(builder: *const TpPolicyBuilder) -> (TpStatus, *mut TpPolicy, String) {
    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut err_buf = [0u8; 512];
    let mut err_len = 999usize;
    // SAFETY: All pointers and capacities match local stack buffers.
    let status = unsafe {
        tp_policy_builder_build(
            builder,
            &raw mut policy,
            err_buf.as_mut_ptr(),
            err_buf.len(),
            &raw mut err_len,
        )
    };
    let message = String::from_utf8_lossy(err_buf.get(..err_len.min(err_buf.len())).unwrap_or(&[]));
    (status, policy, message.into_owned())
}

/// Build a policy under `edition` from `settings`, each of which the builder must accept.
fn build_in(edition: &str, settings: &[Set<'_>]) -> (TpStatus, *mut TpPolicy, String) {
    let builder = new_builder(edition);
    for &set in settings {
        assert_eq!(apply(builder, set), TP_STATUS_OK);
    }
    let built = build_from(builder);
    // SAFETY: `builder` came from `new_builder` and is freed once.
    unsafe { tp_policy_builder_free(builder) };
    built
}

fn build(settings: &[Set<'_>]) -> *mut TpPolicy {
    let (status, policy, message) = build_in(EDITION, settings);
    assert_eq!(status, TP_STATUS_OK, "{message}");
    assert!(!policy.is_null());
    policy
}

fn parse(text: &str) -> (TpStatus, *mut TpPolicy, String) {
    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut err_buf = [0u8; 512];
    let mut err_len = 999usize;
    // SAFETY: All pointers and capacities match local stack buffers.
    let status = unsafe {
        tp_policy_parse(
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

/// The pinned string of `policy`.
fn pinned(policy: *const TpPolicy) -> String {
    let mut out_ptr: *const u8 = ptr::null();
    let mut out_len = 0usize;
    // SAFETY: `policy` is a live handle and the out slots are valid stack locations.
    unsafe {
        assert_eq!(
            tp_policy_string(policy, &raw mut out_ptr, &raw mut out_len),
            TP_STATUS_OK
        );
        String::from_utf8(std::slice::from_raw_parts(out_ptr, out_len).to_vec()).unwrap_or_default()
    }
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
        assert_eq!(tp_evaluation_refusal_class(ptr::null()), TP_REFUSAL_NONE);
        tp_policy_free(ptr::null_mut());
        tp_policy_builder_free(ptr::null_mut());
        tp_evaluation_free(ptr::null_mut());
    }

    let mut options = tp_options_t::default();
    // SAFETY: `options` is a valid stack slot.
    assert_eq!(
        unsafe { tp_options_for_max_input(1024, &raw mut options) },
        TP_STATUS_OK
    );
    assert_eq!(options.input_bytes, 1024);
    assert_eq!(options.output_bytes, 4096);
    assert_eq!(
        options.storage_bytes,
        text_policy::Options::for_max_input(1024).storage_bytes()
    );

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

    let policy = build(&[Set::Preset("prose@1"), Set::Any]);
    let zero_options = tp_options_t::default();
    let mut eval_empty: *mut TpEvaluation = ptr::null_mut();
    let mut eval_non_empty: *mut TpEvaluation = ptr::dangling_mut();
    // SAFETY: `policy`, `zero_options`, and evaluation slots are valid.
    unsafe {
        assert_eq!(
            tp_evaluate_bytes(
                policy,
                TP_ENCODING_UTF8,
                ptr::null(),
                0,
                &raw const zero_options,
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
                &raw const zero_options,
                ptr::null(),
                &raw mut eval_non_empty,
            ),
            TP_STATUS_INPUT_TOO_LARGE
        );
        assert!(eval_non_empty.is_null());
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
fn the_builder_refuses_unknown_ids_and_constants_and_stays_unchanged() {
    let absent = "u99.0.0-e99.0-cldr99-r1";
    let mut none: *mut TpPolicyBuilder = ptr::null_mut();
    // SAFETY: Null and unknown arguments are rejected before any read or write through them.
    unsafe {
        assert_eq!(
            tp_policy_builder_new(absent.as_ptr(), absent.len(), &raw mut none),
            TP_STATUS_UNSUPPORTED
        );
        assert!(none.is_null());
        assert_eq!(
            tp_policy_builder_new(EDITION.as_ptr(), EDITION.len(), ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_policy_builder_new(ptr::null(), 4, &raw mut none),
            TP_STATUS_INVALID_ARGUMENT
        );
    }
    for set in [
        Set::Preset("prose@1"),
        Set::Action("emoji@1", TP_ACTION_REJECT),
        Set::Any,
        Set::Pack("latin@1"),
        Set::Limit(TP_UNIT_BYTES, None, Some(1)),
        Set::Bom(TP_BOM_TEXT),
    ] {
        assert_eq!(apply(ptr::null_mut(), set), TP_STATUS_INVALID_ARGUMENT);
    }

    let builder = new_builder(EDITION);
    for set in PROSE_STRIP {
        assert_eq!(apply(builder, *set), TP_STATUS_OK);
    }
    let (status, first, message) = build_from(builder);
    assert_eq!(status, TP_STATUS_OK, "{message}");
    for set in [
        Set::Preset("prose@9"),
        Set::Action("emoij@1", TP_ACTION_REJECT),
        Set::Pack("klingon@1"),
    ] {
        assert_eq!(apply(builder, set), TP_STATUS_UNSUPPORTED);
    }
    for set in [
        Set::Action("emoji@1", 0),
        Set::Action("emoji@1", TP_ACTION_REPAIR + 1),
        Set::Limit(0, None, Some(1)),
        Set::Limit(TP_UNIT_GRAPHEMES + 1, None, Some(1)),
        Set::Bom(0),
        Set::Bom(TP_BOM_STRIP + 1),
    ] {
        assert_eq!(apply(builder, set), TP_STATUS_INVALID_ARGUMENT);
    }
    // The refused calls changed nothing, and the builder builds the same policy again.
    let (status, second, message) = build_from(builder);
    assert_eq!(status, TP_STATUS_OK, "{message}");
    assert_eq!(pinned(second), pinned(first));
    // SAFETY: Each handle came from this test and is freed once.
    unsafe {
        tp_policy_free(first);
        tp_policy_free(second);
        tp_policy_builder_free(builder);
    }
}

#[test]
fn building_refuses_a_policy_it_cannot_make_with_a_diagnostic() {
    let refused: [(&[Set<'_>], &str); 4] = [
        (
            &[Set::Preset("prose@1")],
            "select a repertoire: unrestricted, or one or more packs",
        ),
        (
            &[Set::Any, Set::Action("emoji@1", TP_ACTION_REPAIR)],
            "emoji@1 has no repair",
        ),
        (
            &[Set::Any, Set::Limit(TP_UNIT_GRAPHEMES, Some(3), Some(2))],
            "graphemes minimum limit exceeds maximum",
        ),
        (
            &[Set::Any, Set::Limit(TP_UNIT_BYTES, None, Some(1 << 53))],
            "bytes limit exceeds the maximum 9007199254740991",
        ),
    ];
    for (settings, expected) in refused {
        let (status, policy, message) = build_in(EDITION, settings);
        assert_eq!(status, TP_STATUS_POLICY_ERROR, "{expected}");
        assert!(policy.is_null());
        assert_eq!(message, expected);
    }

    // A short diagnostic buffer gets the start of the message and the full length.
    let builder = new_builder(EDITION);
    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut err_buf = [0u8; 8];
    let mut err_len = 0usize;
    // SAFETY: `builder` is live; null arguments are rejected before any read or write.
    unsafe {
        assert_eq!(
            tp_policy_builder_build(
                builder,
                &raw mut policy,
                err_buf.as_mut_ptr(),
                err_buf.len(),
                &raw mut err_len
            ),
            TP_STATUS_POLICY_ERROR
        );
        assert!(policy.is_null());
        assert_eq!(&err_buf, b"select a");
        assert!(err_len > err_buf.len());
        assert_eq!(
            tp_policy_builder_build(
                ptr::null(),
                &raw mut policy,
                ptr::null_mut(),
                0,
                ptr::null_mut()
            ),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_policy_builder_build(
                builder,
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                ptr::null_mut()
            ),
            TP_STATUS_INVALID_ARGUMENT
        );
        tp_policy_builder_free(builder);
    }
}

#[test]
fn a_built_policy_round_trips_through_its_pinned_string() {
    let settings = [
        Set::Preset("prose@1"),
        Set::Action("emoji@1", TP_ACTION_REJECT),
        Set::Action("line-end-whitespace@1", TP_ACTION_PERMIT),
        Set::Pack("latin@1"),
        Set::Pack("greek-limited@1"),
        Set::Limit(TP_UNIT_GRAPHEMES, None, Some(80)),
        Set::Limit(TP_UNIT_BYTES, Some(0), None),
        Set::Bom(TP_BOM_STRIP),
    ];
    let policy = build(&settings);
    let text = pinned(policy);
    assert_eq!(
        text.rsplit_once(':').map(|(body, _)| body),
        Some(
            "tp1:u18.0.0-e18.0-cldr49-r1:greek-limited@1+latin@1:bidi-controls@1=reject,bom=strip,\
             bytes=0..,controls-except-lf@1=reject,cr@1=repair,detached-marks@1=reject,\
             emoji@1=reject,excessive-marks@1=reject,graphemes=..80,hyphen-variants@1=repair,\
             invisibles@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,\
             paste-debris@1=repair,private-use@1=reject,space-variants@1=repair,\
             tag-payloads@1=reject,unassigned@1=reject"
        )
    );
    let (status, parsed, message) = parse(&text);
    assert_eq!(status, TP_STATUS_OK, "{message}");
    assert_eq!(pinned(parsed), text);

    // Each setter replaces what it sets: the repertoire becomes any again, empty bounds remove
    // a limit, and the preset restores the rule map.
    let undone = build(
        &[
            settings.as_slice(),
            &[
                Set::Any,
                Set::Limit(TP_UNIT_GRAPHEMES, None, None),
                Set::Limit(TP_UNIT_BYTES, None, None),
                Set::Bom(TP_BOM_TEXT),
                Set::Preset("prose@1"),
            ],
        ]
        .concat(),
    );
    let plain = build(&[Set::Preset("prose@1"), Set::Any]);
    assert_eq!(pinned(undone), pinned(plain));
    // SAFETY: Each handle came from this test and is freed once.
    unsafe {
        tp_policy_free(policy);
        tp_policy_free(parsed);
        tp_policy_free(undone);
        tp_policy_free(plain);
    }
}

#[test]
fn utf8_and_utf16le_bom_nfc_and_ownership_independence() {
    let policy = build(PROSE_STRIP);
    let mut options = tp_options_t::default();
    let mut opts = tp_report_options_t::default();
    // SAFETY: Stack pointers valid.
    unsafe {
        assert_eq!(
            tp_options_for_max_input(1024, &raw mut options),
            TP_STATUS_OK
        );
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
            &raw const options,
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
    assert!(!report_json.contains("\"usage\""));
    assert!(report_json.contains("\"counts_state\":{\"kind\":\"complete\"}"));
    assert!(report_json.contains("\"findings_state\":{\"kind\":\"complete\"}"));
    assert!(report_json.contains("\"observations_state\":{\"kind\":\"complete\"}"));
    assert!(report_json.contains("\"diagnostic_candidate\":null"));
    // The report names the edition; the caller holds the policy itself.
    assert!(report_json.contains(&format!(
        "\"policy\":{{\"edition\":\"{EDITION}\",\"edition_digest\":\"{EDITION_DIGEST}\"}}"
    )));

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
                &raw const options,
                &raw const opts,
                &raw mut eval_le,
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_evaluation_outcome(eval_le), TP_OUTCOME_PASS);
        tp_evaluation_free(eval_le);

        // Empty input with NULL pointer is valid.
        let mut eval_empty: *mut TpEvaluation = ptr::null_mut();
        assert_eq!(
            tp_evaluate_bytes(
                policy,
                TP_ENCODING_UTF8,
                ptr::null(),
                0,
                &raw const options,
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
    let prose = build(PROSE_STRIP);
    let allow_nul = build(&[Set::Any]);
    let mut options = tp_options_t::default();
    let mut opts = tp_report_options_t::default();
    // SAFETY: Stack pointers valid.
    unsafe {
        assert_eq!(
            tp_options_for_max_input(1024, &raw mut options),
            TP_STATUS_OK
        );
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
                &raw const options,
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
                &raw const options,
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
                &raw const options,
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
                &raw const options,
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

    // 4. Zero-initialized options fail closed.
    let zero_options = tp_options_t::default();
    let mut eval_zero: *mut TpEvaluation = ptr::dangling_mut();
    // SAFETY: Pointers valid.
    unsafe {
        assert_eq!(
            tp_evaluate_bytes(
                prose,
                TP_ENCODING_UTF8,
                b"hello".as_ptr(),
                5,
                &raw const zero_options,
                ptr::null(),
                &raw mut eval_zero,
            ),
            TP_STATUS_INPUT_TOO_LARGE
        );
        assert!(eval_zero.is_null());

        // Encoding UTF16_NATIVE rejected on tp_evaluate_bytes.
        let mut dummy: *mut TpEvaluation = ptr::null_mut();
        assert_eq!(
            tp_evaluate_bytes(
                prose,
                TP_ENCODING_UTF16_NATIVE,
                ptr::null(),
                0,
                &raw const options,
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
                &raw const options,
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
    let policy = build(&[
        Set::Any,
        Set::Action("line-end-whitespace@1", TP_ACTION_REPAIR),
        Set::Limit(TP_UNIT_BYTES, Some(2), Some(4)),
    ]);
    let mut options = tp_options_t::default();
    // SAFETY: Stack pointer valid.
    unsafe {
        assert_eq!(
            tp_options_for_max_input(1024, &raw mut options),
            TP_STATUS_OK
        );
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
                &raw const options,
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
                &raw const options,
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
                &raw const options,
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

/// Apply one valid vector's settings to `builder`.
fn apply_vector(builder: *mut TpPolicyBuilder, entry: &JcsValue) {
    let field = |key: &str| entry.as_object().and_then(|entry| entry.get(key));
    match field("repertoire") {
        Some(JcsValue::String(any)) => {
            assert_eq!(any, "any");
            assert_eq!(apply(builder, Set::Any), TP_STATUS_OK);
        }
        Some(JcsValue::Array(packs)) => {
            for pack in packs {
                let pack = pack.as_str().unwrap_or_default();
                assert_eq!(apply(builder, Set::Pack(pack)), TP_STATUS_OK, "{pack}");
            }
        }
        other => assert!(other.is_none(), "repertoire {other:?}"),
    }
    let entries = |key: &str| {
        field(key)
            .and_then(JcsValue::as_object)
            .map(|object| object.entries().to_vec())
            .unwrap_or_default()
    };
    for (rule, action) in entries("rules") {
        let action = match action.as_str() {
            Some("reject") => TP_ACTION_REJECT,
            Some("repair") => TP_ACTION_REPAIR,
            _ => 0,
        };
        assert_eq!(
            apply(builder, Set::Action(&rule, action)),
            TP_STATUS_OK,
            "{rule}"
        );
    }
    for (unit, bounds) in entries("limits") {
        let unit_id = match unit.as_str() {
            "bytes" => TP_UNIT_BYTES,
            "scalars" => TP_UNIT_SCALARS,
            "utf16" => TP_UNIT_UTF16,
            "graphemes" => TP_UNIT_GRAPHEMES,
            _ => 0,
        };
        let bound = |key: &str| {
            bounds
                .as_object()
                .and_then(|bounds| bounds.get(key))
                .and_then(JcsValue::as_u64)
        };
        let set = Set::Limit(unit_id, bound("min"), bound("max"));
        assert_eq!(apply(builder, set), TP_STATUS_OK, "{unit}");
    }
    let bom = match field("bom").and_then(JcsValue::as_str) {
        Some("strip") => TP_BOM_STRIP,
        Some("text") => TP_BOM_TEXT,
        _ => 0,
    };
    assert_eq!(apply(builder, Set::Bom(bom)), TP_STATUS_OK);
}

#[test]
fn policy_strings_parse_build_and_refuse_like_the_vectors() {
    let vectors = JcsValue::parse_with_limits(
        include_bytes!("../../text-policy/spec/vectors/vectors.json"),
        json::ParseLimits::new(1024 * 1024, 32, 4096, 4096),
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
        let (status, handle, message) = parse(&string);
        assert_eq!(status, TP_STATUS_OK, "{name}: {message}");
        assert_eq!(pinned(handle), string, "{name}");

        let builder = new_builder(&text(entry, "edition"));
        apply_vector(builder, entry);
        let (status, built, message) = build_from(builder);
        assert_eq!(status, TP_STATUS_OK, "{name}: {message}");
        assert_eq!(pinned(built), string, "{name}");
        // SAFETY: The handles came from this test and are freed once.
        unsafe {
            tp_policy_free(handle);
            tp_policy_free(built);
            tp_policy_builder_free(builder);
        }
    }

    let invalid = group("invalid");
    assert!(invalid.len() >= 40);
    for (name, entry) in &invalid {
        let (status, handle, message) = parse(&text(entry, "string"));
        assert_eq!(status, TP_STATUS_POLICY_ERROR, "{name}");
        assert!(handle.is_null(), "{name}");
        assert!(message.contains("(bytes "), "{name}: {message}");
    }

    // The strict reader refuses every short form, even one that expands to a valid policy.
    let short = group("short");
    assert!(short.len() >= 10);
    for (name, entry) in &short {
        let (status, handle, message) = parse(&text(entry, "short"));
        assert_eq!(status, TP_STATUS_POLICY_ERROR, "{name}");
        assert!(handle.is_null(), "{name}");
        assert!(message.contains("(bytes "), "{name}: {message}");
        let pinned_text = text(entry, "pinned");
        let (status, handle, message) = parse(&pinned_text);
        assert_eq!(status, TP_STATUS_OK, "{name}: {message}");
        assert_eq!(pinned(handle), pinned_text, "{name}");
        // SAFETY: `handle` came from `parse` and is freed once.
        unsafe { tp_policy_free(handle) };
    }

    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut out_ptr: *const u8 = ptr::null();
    let mut out_len = 7usize;
    // SAFETY: Null arguments are rejected before any read or write through them.
    unsafe {
        assert_eq!(
            tp_policy_parse(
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
            tp_policy_parse(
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

/// A pinned string with one changed checksum digit is refused with a diagnostic naming the
/// checksum and its bytes.
#[test]
fn a_changed_checksum_is_refused_at_its_bytes() {
    let policy = build(&[Set::Preset("label@1"), Set::Any]);
    let text = pinned(policy);
    // SAFETY: `policy` came from `build` and is freed once.
    unsafe { tp_policy_free(policy) };
    let (body, check) = text.rsplit_once(':').unwrap_or_default();
    let changed = format!(
        "{body}:{}{}",
        check.get(..15).unwrap_or_default(),
        if check.ends_with('0') { '1' } else { '0' }
    );
    let (status, handle, message) = parse(&changed);
    assert_eq!(status, TP_STATUS_POLICY_ERROR);
    assert!(handle.is_null());
    let start = body.len() + 1;
    assert_eq!(
        message,
        format!(
            "checksum does not match the policy (bytes {start}..{})",
            start + 16
        )
    );
}

const SPACES_AND_DIRECTION: [&str; 2] = ["bidi-controls@1", "space-variants@1"];

fn report_with_findings_cap(rules: [&str; 2], text: &str, findings: u32) -> (String, String) {
    let [first, second] = rules;
    let policy = build(&[
        Set::Any,
        Set::Action(first, TP_ACTION_REJECT),
        Set::Action(second, TP_ACTION_REJECT),
    ]);
    let mut options = tp_options_t::default();
    let mut opts = tp_report_options_t::default();
    // SAFETY: Stack pointers valid.
    unsafe {
        assert_eq!(
            tp_options_for_max_input(1024, &raw mut options),
            TP_STATUS_OK
        );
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
            &raw const options,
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
    let (whole, refusal) = report_with_findings_cap(SPACES_AND_DIRECTION, text, 8);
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

    let (capped, _) = report_with_findings_cap(SPACES_AND_DIRECTION, text, 1);
    assert!(
        capped.contains("\"findings_state\":{\"kind\":\"truncated\"}"),
        "{capped}"
    );
    assert!(capped.contains("\"omitted_findings\":2"), "{capped}");

    let (omitted, _) = report_with_findings_cap(SPACES_AND_DIRECTION, text, 0);
    assert!(
        omitted.contains("\"findings_state\":{\"kind\":\"omitted\"}"),
        "{omitted}"
    );

    let styled = ["styled-alphanumerics@1", "space-variants@1"];
    let (squared, _) = report_with_findings_cap(styled, "m\u{00B2}", 8);
    assert!(
        squared.contains("{\"attribution\":{\"kind\":\"exact\",\"source\":1,\"span\":[1,3]},\"decomposition_tag\":\"<super>\",\"kind\":\"styled_compatibility\",\"matcher\":\"styled-alphanumerics@1\",\"name\":\"SUPERSCRIPT TWO\",\"scalar\":178}"),
        "{squared}"
    );
    assert!(whole.contains("\"decomposition_tag\":null"), "{whole}");
}

fn scripts_utf16(text: &str, options: &tp_options_t) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    read_sized_json(|b, c, l| {
        // SAFETY: `units` and `options` outlive the call; `b`, `c` and `l` follow the probe protocol.
        unsafe {
            tp_scripts_utf16(
                EDITION.as_ptr(),
                EDITION.len(),
                units.as_ptr(),
                units.len(),
                options,
                b,
                c,
                l,
            )
        }
    })
    .unwrap_or_default()
}

#[test]
fn scripts_json_counts_each_script_extensions_value_within_the_caps() {
    let mut options = tp_options_t::default();
    // SAFETY: Stack pointer valid.
    unsafe {
        assert_eq!(
            tp_options_for_max_input(4096, &raw mut options),
            TP_STATUS_OK
        );
    }

    // "ภาษาไทย" and an Arabic word with a comma.
    let thai = scripts_utf16(
        "\u{0E20}\u{0E32}\u{0E29}\u{0E32}\u{0E44}\u{0E17}\u{0E22}",
        &options,
    );
    assert!(JcsValue::parse_str(&thai).is_ok(), "{thai}");
    assert!(
        thai.starts_with(
            "{\"counts\":[{\"scalars\":7,\"scripts\":[{\"code\":\"Thai\",\"name\":\"Thai\"}]}],\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"encoding\":null,\"outcome\":\"complete\"}"
        ),
        "{thai}"
    );
    let arabic = "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}\u{060C} ok";
    let from_bytes = read_sized_json(|b, c, l| {
        // SAFETY: `arabic` and `options` outlive the call.
        unsafe {
            tp_scripts_bytes(
                EDITION.as_ptr(),
                EDITION.len(),
                TP_ENCODING_UTF8,
                arabic.as_ptr(),
                arabic.len(),
                &raw const options,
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
    // The same counts from UTF-16.
    assert_eq!(scripts_utf16(arabic, &options), from_bytes);

    // Caps too small for the input or the counts give their status and no JSON.
    let units: Vec<u16> = arabic.encode_utf16().collect();
    let input_bytes = 2 * units.len() as u64;
    for (input_cap, storage_cap, expected) in [
        (
            input_bytes - 1,
            options.storage_bytes,
            TP_STATUS_INPUT_TOO_LARGE,
        ),
        (input_bytes, 0, TP_STATUS_STORAGE_CAPACITY),
    ] {
        let short = tp_options_t {
            input_bytes: input_cap,
            storage_bytes: storage_cap,
            ..options
        };
        let mut out = [0u8; 4096];
        let mut len = usize::MAX;
        // SAFETY: `units`, `short` and `out` outlive the call.
        let status = unsafe {
            tp_scripts_utf16(
                EDITION.as_ptr(),
                EDITION.len(),
                units.as_ptr(),
                units.len(),
                &raw const short,
                out.as_mut_ptr(),
                out.len(),
                &raw mut len,
            )
        };
        assert_eq!((status, len), (expected, 0));
        assert!(out.iter().all(|&b| b == 0));
    }
    let invalid = read_sized_json(|b, c, l| {
        // SAFETY: The literal and `options` outlive the call.
        unsafe {
            tp_scripts_bytes(
                EDITION.as_ptr(),
                EDITION.len(),
                TP_ENCODING_UTF8,
                b"a\xFF".as_ptr(),
                2,
                &raw const options,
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
                EDITION.as_ptr(),
                EDITION.len(),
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
                EDITION.as_ptr(),
                EDITION.len(),
                TP_ENCODING_UTF16_NATIVE,
                ptr::null(),
                0,
                &raw const options,
                small.as_mut_ptr(),
                8,
                &raw mut needed
            ),
            TP_STATUS_UNSUPPORTED
        );
        // An edition this build does not install has no fallback.
        let absent = "u99.0.0-e99.0-cldr99-r1";
        assert_eq!(
            tp_scripts_bytes(
                absent.as_ptr(),
                absent.len(),
                TP_ENCODING_UTF8,
                ptr::null(),
                0,
                &raw const options,
                small.as_mut_ptr(),
                8,
                &raw mut needed
            ),
            TP_STATUS_UNSUPPORTED
        );
        assert_eq!(
            tp_scripts_bytes(
                EDITION.as_ptr(),
                EDITION.len(),
                TP_ENCODING_UTF8,
                ptr::null(),
                0,
                &raw const options,
                small.as_mut_ptr(),
                8,
                &raw mut needed
            ),
            TP_STATUS_BUFFER_TOO_SMALL
        );
    }
    assert!(needed > 8);
}

/// `tp_editions_json` lists exactly the editions a policy can name: a builder starts under each
/// listed edition, and each counts scripts.
#[test]
fn every_listed_edition_builds_a_policy() {
    let mut options = tp_options_t::default();
    // SAFETY: Stack pointer valid.
    unsafe {
        assert_eq!(tp_options_for_max_input(64, &raw mut options), TP_STATUS_OK);
    }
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
        let (status, policy, message) = build_in(id, &[Set::Preset("prose@1"), Set::Any]);
        assert_eq!(
            status, TP_STATUS_OK,
            "{id} is listed but builds no policy: {message}"
        );
        // SAFETY: The handle came from `build_in` and is freed once.
        unsafe { tp_policy_free(policy) };
        let mut needed = 0usize;
        // SAFETY: `id` and `options` outlive the call; a zero-capacity probe writes only `needed`.
        let status = unsafe {
            tp_scripts_bytes(
                id.as_ptr(),
                id.len(),
                TP_ENCODING_UTF8,
                b"a".as_ptr(),
                1,
                &raw const options,
                ptr::null_mut(),
                0,
                &raw mut needed,
            )
        };
        assert_eq!(
            status, TP_STATUS_BUFFER_TOO_SMALL,
            "{id} does not count scripts"
        );
    }
}

/// One evaluation of `len` bytes at `input` (as `len / 2` native units for `None`) within
/// `options`: its status, and whether it made a handle.
fn evaluate_status(
    policy: *const TpPolicy,
    encoding: Option<TpEncoding>,
    input: *const u8,
    len: usize,
    options: &tp_options_t,
) -> (TpStatus, bool) {
    let mut eval: *mut TpEvaluation = ptr::dangling_mut();
    // SAFETY: The caller passes `len` bytes at `input` that stay mapped for the call.
    let status = unsafe {
        match encoding {
            Some(encoding) => tp_evaluate_bytes(
                policy,
                encoding,
                input,
                len,
                options,
                ptr::null(),
                &raw mut eval,
            ),
            None => tp_evaluate_utf16(
                policy,
                input.cast::<u16>(),
                len / 2,
                options,
                ptr::null(),
                &raw mut eval,
            ),
        }
    };
    let made = !eval.is_null();
    // SAFETY: `eval` is null or a handle this call made.
    unsafe { tp_evaluation_free(eval) };
    (status, made)
}

/// The status of counting the scripts of `len` bytes at `input` (as `len / 2` native units for
/// `None`) within `options`.
fn scripts_status(
    encoding: Option<TpEncoding>,
    input: *const u8,
    len: usize,
    options: &tp_options_t,
) -> TpStatus {
    let mut out = [0u8; 4096];
    let mut out_len = 0usize;
    // SAFETY: The caller passes `len` bytes at `input` that stay mapped for the call.
    unsafe {
        match encoding {
            Some(encoding) => tp_scripts_bytes(
                EDITION.as_ptr(),
                EDITION.len(),
                encoding,
                input,
                len,
                options,
                out.as_mut_ptr(),
                out.len(),
                &raw mut out_len,
            ),
            None => tp_scripts_utf16(
                EDITION.as_ptr(),
                EDITION.len(),
                input.cast::<u16>(),
                len / 2,
                options,
                out.as_mut_ptr(),
                out.len(),
                &raw mut out_len,
            ),
        }
    }
}

const ENCODINGS: [Option<TpEncoding>; 4] = [
    Some(TP_ENCODING_UTF8),
    Some(TP_ENCODING_UTF16_LE),
    Some(TP_ENCODING_UTF16_BE),
    None,
];

/// 64 bytes, aligned for UTF-16 units.
#[repr(align(2))]
struct Input64([u8; 64]);

/// 64 bytes of text, then 64 bytes malformed from their first byte in `encoding`.
fn sixty_four_bytes(encoding: Option<TpEncoding>) -> [Input64; 2] {
    let malformed = match encoding {
        Some(TP_ENCODING_UTF8) => [0xFF; 64],
        // A lone low surrogate, U+DC00, in the encoding's byte order.
        Some(TP_ENCODING_UTF16_BE) => [[0xDC, 0x00]; 32].concat().try_into().unwrap_or([0; 64]),
        Some(TP_ENCODING_UTF16_LE) => [[0x00, 0xDC]; 32].concat().try_into().unwrap_or([0; 64]),
        _ => [0xDC00u16.to_ne_bytes(); 32]
            .concat()
            .try_into()
            .unwrap_or([0; 64]),
    };
    [Input64([b'a'; 64]), Input64(malformed)]
}

/// An input one byte longer than its cap is not evaluated, however it starts; at the cap it is.
#[test]
fn an_input_over_its_cap_is_not_evaluated_and_one_at_its_cap_is() {
    let policy = build(PROSE_STRIP);
    let mut options = tp_options_t::default();
    // SAFETY: Stack pointer valid.
    unsafe {
        assert_eq!(tp_options_for_max_input(64, &raw mut options), TP_STATUS_OK);
    }
    let over = tp_options_t {
        input_bytes: 63,
        ..options
    };
    for encoding in ENCODINGS {
        for input in sixty_four_bytes(encoding) {
            let at = input.0.as_ptr();
            assert_eq!(
                evaluate_status(policy, encoding, at, 64, &over),
                (TP_STATUS_INPUT_TOO_LARGE, false),
                "{encoding:?}"
            );
            assert_eq!(
                scripts_status(encoding, at, 64, &over),
                TP_STATUS_INPUT_TOO_LARGE,
                "{encoding:?}"
            );
            assert_eq!(
                evaluate_status(policy, encoding, at, 64, &options),
                (TP_STATUS_OK, true),
                "{encoding:?}"
            );
            assert_eq!(
                scripts_status(encoding, at, 64, &options),
                TP_STATUS_OK,
                "{encoding:?}"
            );
        }
    }
    // SAFETY: Built above and freed once.
    unsafe { tp_policy_free(policy) };
}

/// The input cap is checked before the input is read: an input over its cap may lie on pages
/// that fault when touched.
#[cfg(target_os = "linux")]
#[test]
fn an_input_over_its_cap_is_refused_before_any_byte_of_it_is_read() {
    use std::ffi::{c_int, c_void};
    unsafe extern "C" {
        fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: c_int,
            flags: c_int,
            fd: c_int,
            offset: i64,
        ) -> *mut c_void;
        fn munmap(addr: *mut c_void, len: usize) -> c_int;
    }
    const PROT_NONE: c_int = 0;
    const MAP_PRIVATE: c_int = 0x02;
    const MAP_ANONYMOUS: c_int = 0x20;
    const LEN: usize = 1 << 16;

    // SAFETY: An anonymous private mapping with no access; checked for failure below.
    let pages = unsafe {
        mmap(
            ptr::null_mut(),
            LEN,
            PROT_NONE,
            MAP_PRIVATE | MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    assert_ne!(pages as isize, -1, "mmap failed");
    let policy = build(PROSE_STRIP);
    let mut options = tp_options_t::default();
    // SAFETY: Stack pointer valid.
    unsafe {
        assert_eq!(
            tp_options_for_max_input(LEN as u64 - 1, &raw mut options),
            TP_STATUS_OK
        );
    }
    let input = pages.cast::<u8>().cast_const();
    for encoding in ENCODINGS {
        assert_eq!(
            evaluate_status(policy, encoding, input, LEN, &options),
            (TP_STATUS_INPUT_TOO_LARGE, false),
            "{encoding:?}"
        );
        assert_eq!(
            scripts_status(encoding, input, LEN, &options),
            TP_STATUS_INPUT_TOO_LARGE,
            "{encoding:?}"
        );
    }
    // SAFETY: Built above and freed once; the mapping is unmapped once.
    unsafe {
        tp_policy_free(policy);
        assert_eq!(munmap(pages, LEN), 0);
    }
}
