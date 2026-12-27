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

/// Build from `builder`: the status and the policy (null unless the status is OK).
fn build_from(builder: *const TpPolicyBuilder) -> (TpStatus, *mut TpPolicy) {
    let mut policy: *mut TpPolicy = ptr::dangling_mut();
    // SAFETY: `builder` is live and `policy` a local slot.
    let status = unsafe { tp_policy_builder_build(builder, &raw mut policy) };
    if status != TP_STATUS_OK {
        assert!(policy.is_null(), "a failed build leaves no policy");
    }
    (status, policy)
}

/// A diagnostic descriptor over `buf`.
fn diagnostic_over(buf: &mut [u8]) -> tp_diagnostic_t {
    tp_diagnostic_t {
        buf: buf.as_mut_ptr(),
        cap: buf.len(),
        ..tp_diagnostic_t::default()
    }
}

/// The words a diagnostic holds after a call: its bytes when its status is OK, checked to be the
/// whole text.
fn diagnostic_words(diagnostic: &tp_diagnostic_t, buf: &[u8]) -> String {
    assert_eq!(diagnostic.status, TP_STATUS_OK, "the diagnostic fits");
    String::from_utf8(buf.get(..diagnostic.len).unwrap_or_default().to_vec()).unwrap_or_default()
}

/// Build a policy under `edition` from `settings`, each of which the builder must accept.
fn build_in(edition: &str, settings: &[Set<'_>]) -> (TpStatus, *mut TpPolicy) {
    let builder = new_builder(edition);
    for &set in settings {
        assert_eq!(apply(builder, set), TP_STATUS_OK);
    }
    let built = build_from(builder);
    // SAFETY: `builder` came from `new_builder` and is freed once.
    unsafe { tp_policy_builder_free(builder) };
    built
}

/// The pinned string of the policy `settings` build.
fn pinned_of(settings: &[Set<'_>]) -> String {
    let policy = build(settings);
    let text = pinned(policy);
    // SAFETY: `policy` came from `build` and is freed once.
    unsafe { tp_policy_free(policy) };
    text
}

fn build(settings: &[Set<'_>]) -> *mut TpPolicy {
    let (status, policy) = build_in(EDITION, settings);
    assert_eq!(status, TP_STATUS_OK);
    assert!(!policy.is_null());
    policy
}

/// Parse `text`: the status, the policy (null unless the status is OK), the diagnostic and the
/// kind and span of a refused string.
fn parse(text: &str) -> (TpStatus, *mut TpPolicy, String, tp_policy_error_t) {
    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut error = tp_policy_error_t {
        kind: 99,
        start: 99,
        end: 99,
        edition_start: 99,
        edition_end: 99,
        ..tp_policy_error_t::default()
    };
    let mut words = [0xA5u8; 512];
    let mut diagnostic = diagnostic_over(&mut words);
    // SAFETY: All pointers and capacities match local stack buffers.
    let status = unsafe {
        tp_policy_parse(
            text.as_ptr(),
            text.len(),
            &raw mut policy,
            &raw mut error,
            &raw mut diagnostic,
        )
    };
    let message = diagnostic_words(&diagnostic, &words);
    (status, policy, message, error)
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

/// `json` parsed with room for a refusal's 64 violations.
fn parse_json(json: &str) -> Result<JcsValue, json::JsonError> {
    JcsValue::parse_with_limits(
        json.as_bytes(),
        json::ParseLimits::new(1 << 20, 16, 1 << 16, 1 << 16),
    )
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

fn options_for(max_input_bytes: u64) -> tp_options_t {
    let mut options = tp_options_t::default();
    // SAFETY: `options` is a valid stack slot.
    let status = unsafe { tp_options_for_max_input(max_input_bytes, &raw mut options) };
    assert_eq!(status, TP_STATUS_OK);
    options
}

/// Admit `bytes` in `encoding`: the status and the handle, null unless the status is OK.
fn admit_bytes(
    policy: *const TpPolicy,
    encoding: TpEncoding,
    bytes: &[u8],
    options: &tp_options_t,
    diagnostic: bool,
) -> (TpStatus, *mut TpAdmission) {
    let mut admission: *mut TpAdmission = ptr::dangling_mut();
    // SAFETY: `bytes` and `options` outlive the call and `admission` is a valid stack slot.
    let status = unsafe {
        tp_admit_bytes(
            policy,
            encoding,
            bytes.as_ptr(),
            bytes.len(),
            options,
            u8::from(diagnostic),
            &raw mut admission,
        )
    };
    (status, admission)
}

/// Admit native UTF-16 `units`: the status and the handle, null unless the status is OK.
fn admit_units(
    policy: *const TpPolicy,
    units: &[u16],
    options: &tp_options_t,
    diagnostic: bool,
) -> (TpStatus, *mut TpAdmission) {
    let mut admission: *mut TpAdmission = ptr::dangling_mut();
    // SAFETY: `units` and `options` outlive the call and `admission` is a valid stack slot.
    let status = unsafe {
        tp_admit_utf16(
            policy,
            units.as_ptr(),
            units.len(),
            options,
            u8::from(diagnostic),
            &raw mut admission,
        )
    };
    (status, admission)
}

fn admission_json(admission: *const TpAdmission) -> String {
    let json = read_sized_json(|b, c, l| {
        // SAFETY: `admission` is live; the buffer arguments follow the probe protocol.
        unsafe { tp_admission_json(admission, b, c, l) }
    });
    let json = json.unwrap_or_else(|e| e);
    assert!(parse_json(&json).is_ok(), "{json}");
    json
}

/// The accepted text of `admission`, or `None` for a refusal.
fn accepted(admission: *const TpAdmission) -> Option<Vec<u8>> {
    let mut out_ptr: *const u8 = ptr::dangling();
    let mut out_len = 99usize;
    // SAFETY: `admission` is live and the out slots are valid stack locations.
    match unsafe { tp_admission_accepted_utf8(admission, &raw mut out_ptr, &raw mut out_len) } {
        // SAFETY: The library borrowed `out_len` bytes at `out_ptr` until the handle is freed.
        TP_STATUS_OK => Some(unsafe { std::slice::from_raw_parts(out_ptr, out_len) }.to_vec()),
        status => {
            assert_eq!(status, TP_STATUS_UNSUPPORTED);
            assert!(out_ptr.is_null());
            assert_eq!(out_len, 0);
            None
        }
    }
}

/// Admit `text` as UTF-8 under `policy`: the outcome and the admission's JSON.
fn admit_text(policy: *const TpPolicy, text: &str, diagnostic: bool) -> (TpOutcome, String) {
    let (status, admission) = admit_bytes(
        policy,
        TP_ENCODING_UTF8,
        text.as_bytes(),
        &options_for(1024),
        diagnostic,
    );
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: `admission` is live until freed below.
    let outcome = unsafe { tp_admission_outcome(admission) };
    let json = admission_json(admission);
    // SAFETY: Freed once.
    unsafe { tp_admission_free(admission) };
    (outcome, json)
}

/// Every feature, keeping up to 16 occurrences of each, 16 characters and 16 distinct scalars.
const DETAILED: tp_inspection_request_t = tp_inspection_request_t {
    occurrences: 64,
    occurrences_per_feature: 16,
    characters: 16,
    scalars: 16,
    every_rule: 1,
    packs: 1,
    skip_plain_whitespace: 1,
    rules: ptr::null(),
    rules_len: 0,
};

/// Inspect `bytes` in `encoding`, or as native units for `None`: the status and the handle.
fn inspect(
    edition: &str,
    encoding: Option<TpEncoding>,
    bytes: *const u8,
    len: usize,
    request: &tp_inspection_request_t,
    options: &tp_options_t,
) -> (TpStatus, *mut TpInspection) {
    let mut inspection: *mut TpInspection = ptr::dangling_mut();
    // SAFETY: The caller passes `len` bytes at `bytes` that stay mapped for the call.
    let status = unsafe {
        match encoding {
            Some(encoding) => tp_inspect_bytes(
                edition.as_ptr(),
                edition.len(),
                encoding,
                bytes,
                len,
                request,
                options,
                &raw mut inspection,
            ),
            None => tp_inspect_utf16(
                edition.as_ptr(),
                edition.len(),
                bytes.cast::<u16>(),
                len / 2,
                request,
                options,
                &raw mut inspection,
            ),
        }
    };
    (status, inspection)
}

/// The format tag the library reports for its inspection results.
fn library_format() -> String {
    let (mut out_ptr, mut out_len): (*const u8, usize) = (ptr::null(), 0);
    // SAFETY: Both out slots are valid stack locations.
    let status = unsafe { tp_inspection_format(&raw mut out_ptr, &raw mut out_len) };
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: The library lends `out_len` bytes at `out_ptr` for its lifetime.
    let tag = unsafe { std::slice::from_raw_parts(out_ptr, out_len) };
    String::from_utf8_lossy(tag).into_owned()
}

/// The inspection's JSON, which carries the format tag the library reports.
fn inspection_json(inspection: *const TpInspection) -> String {
    let json = read_sized_json(|b, c, l| {
        // SAFETY: `inspection` is live; the buffer arguments follow the probe protocol.
        unsafe { tp_inspection_json(inspection, b, c, l) }
    });
    let json = json.unwrap_or_else(|e| e);
    let parsed = parse_json(&json).ok();
    let format = parsed
        .as_ref()
        .and_then(JcsValue::as_object)
        .and_then(|object| object.get("format"))
        .and_then(JcsValue::as_str);
    assert_eq!(format, Some(library_format().as_str()), "{json}");
    json
}

/// Inspect `text` as native UTF-16 and as UTF-8: the outcome and JSON of each.
fn inspect_both(
    text: &str,
    request: &tp_inspection_request_t,
) -> [(TpInspectionOutcome, String); 2] {
    let units: Vec<u16> = text.encode_utf16().collect();
    let options = options_for(4096);
    let runs = [
        inspect(
            EDITION,
            None,
            units.as_ptr().cast(),
            units.len() * 2,
            request,
            &options,
        ),
        inspect(
            EDITION,
            Some(TP_ENCODING_UTF8),
            text.as_ptr(),
            text.len(),
            request,
            &options,
        ),
    ];
    runs.map(|(status, inspection)| {
        assert_eq!(status, TP_STATUS_OK);
        // SAFETY: `inspection` is live until freed below.
        let outcome = unsafe { tp_inspection_outcome(inspection) };
        let json = inspection_json(inspection);
        // SAFETY: Freed once.
        unsafe { tp_inspection_free(inspection) };
        (outcome, json)
    })
}

#[test]
fn abi_version_and_null_fail_closed_defaults() {
    // ABI 1.0: the major version in the high 16 bits, the minor in the low.
    assert_eq!((tp_abi_version(), TP_ABI_VERSION), (0x1_0000, 0x1_0000));
    assert_eq!((TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR), (1, 0));
    // Tier 7 is the one table this library lends, and every other tier is `NULL`.
    assert!(!tp_experimental_api(7).is_null());
    for other in [0, 6, 8, u32::MAX] {
        assert!(tp_experimental_api(other).is_null(), "tier {other}");
    }
    assert_eq!(library_format(), "inspection-experimental-3");
    assert_eq!(library_format(), text_policy::inspection::INSPECTION_FORMAT);
    let (mut out_ptr, mut out_len): (*const u8, usize) = (ptr::null(), 0);
    // SAFETY: Null out slots are refused before any write.
    unsafe {
        assert_eq!(
            tp_inspection_format(ptr::null_mut(), &raw mut out_len),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_inspection_format(&raw mut out_ptr, ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
    }
    let mut len = 7usize;
    // SAFETY: Null handles are explicitly valid and fail closed.
    unsafe {
        assert_eq!(tp_admission_outcome(ptr::null()), TP_OUTCOME_INVALID);
        assert_eq!(tp_inspection_outcome(ptr::null()), TP_INSPECTION_INVALID);
        assert_eq!(
            tp_admission_json(ptr::null(), ptr::null_mut(), 0, &raw mut len),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_inspection_json(ptr::null(), ptr::null_mut(), 0, &raw mut len),
            TP_STATUS_INVALID_ARGUMENT
        );
        tp_policy_free(ptr::null_mut());
        tp_policy_builder_free(ptr::null_mut());
        tp_admission_free(ptr::null_mut());
        tp_inspection_free(ptr::null_mut());
    }
    let (mut out_ptr, mut out_len): (*const u8, usize) = (ptr::dangling(), 7);
    // SAFETY: A null handle is refused, and the out slots are cleared.
    let status =
        unsafe { tp_admission_accepted_utf8(ptr::null(), &raw mut out_ptr, &raw mut out_len) };
    assert_eq!(
        (status, out_ptr, out_len),
        (TP_STATUS_INVALID_ARGUMENT, ptr::null(), 0)
    );

    let options = options_for(1024);
    assert_eq!(options.input_bytes, 1024);
    assert_eq!(options.output_bytes, 4096);
    assert_eq!(
        options.storage_bytes,
        text_policy::Options::for_max_input(1024).storage_bytes()
    );

    // Zeroed caps admit only the empty input and inspect nothing, and a zeroed request counts
    // properties only.
    let policy = build(&[Set::Preset("prose@1"), Set::Any]);
    let zero = tp_options_t::default();
    let (status, empty) = admit_bytes(policy, TP_ENCODING_UTF8, &[], &zero, false);
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: `empty` is live.
    assert_eq!(unsafe { tp_admission_outcome(empty) }, TP_OUTCOME_PASS);
    assert_eq!(accepted(empty), Some(Vec::new()));
    assert_eq!(
        admit_bytes(policy, TP_ENCODING_UTF8, b"a", &zero, false),
        (TP_STATUS_INPUT_TOO_LARGE, ptr::null_mut())
    );
    let nothing = tp_inspection_request_t::default();
    assert_eq!(
        inspect(
            EDITION,
            Some(TP_ENCODING_UTF8),
            ptr::null(),
            0,
            &nothing,
            &zero
        ),
        (TP_STATUS_STORAGE_CAPACITY, ptr::null_mut())
    );
    let (status, inspection) = inspect(
        EDITION,
        Some(TP_ENCODING_UTF8),
        ptr::null(),
        0,
        &nothing,
        &options_for(0),
    );
    assert_eq!(status, TP_STATUS_OK);
    assert_eq!(
        inspection_json(inspection),
        "{\"characters\":{\"items\":[],\"total\":0,\"truncated\":false},\"counts\":{\"bytes\":0,\
         \"graphemes\":0,\"scalars\":0,\"utf16_units\":0},\"features\":[],\
         \"format\":\"inspection-experimental-3\",\"ingress\":\
         {\"consumed_signature\":null,\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\"},\
         \"occurrences\":{\"items\":[],\"total\":0,\"truncated\":false},\"scalars\":null,\
         \"scripts\":[]}"
    );
    // SAFETY: Each handle is freed once.
    unsafe {
        tp_admission_free(empty);
        tp_inspection_free(inspection);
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
    assert!(parse_json(&json).is_ok(), "invalid editions json: {json}");
    assert!(json.contains(&format!(
        "{{\"digest\":\"{EDITION_DIGEST}\",\"id\":\"{EDITION}\"}}"
    )));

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
        Set::Pack("latin-text@1"),
        Set::Limit(TP_UNIT_BYTES, None, Some(1)),
        Set::Bom(TP_BOM_TEXT),
    ] {
        assert_eq!(apply(ptr::null_mut(), set), TP_STATUS_INVALID_ARGUMENT);
    }

    let builder = new_builder(EDITION);
    for set in PROSE_STRIP {
        assert_eq!(apply(builder, *set), TP_STATUS_OK);
    }
    let (status, first) = build_from(builder);
    assert_eq!(status, TP_STATUS_OK);
    for (set, message) in [
        (
            Set::Preset("prose@9"),
            "this build does not know that preset ID",
        ),
        (
            Set::Action("emoij@1", TP_ACTION_REJECT),
            "this build does not know that rule ID",
        ),
        (
            Set::Pack("klingon@1"),
            "this build does not know that pack ID",
        ),
    ] {
        assert_eq!(apply(builder, set), TP_STATUS_UNSUPPORTED);
        assert_eq!(builder_message(builder), message);
    }
    for (set, message) in [
        (Set::Action("emoji@1", 0), "0 is not a tp_action_t constant"),
        (
            Set::Action("emoji@1", TP_ACTION_REPAIR + 1),
            "4 is not a tp_action_t constant",
        ),
        (
            Set::Limit(0, None, Some(1)),
            "0 is not a tp_unit_t constant",
        ),
        (
            Set::Limit(TP_UNIT_GRAPHEMES + 1, None, Some(1)),
            "5 is not a tp_unit_t constant",
        ),
        (Set::Bom(0), "0 is not a tp_bom_t constant"),
        (Set::Bom(TP_BOM_STRIP + 1), "3 is not a tp_bom_t constant"),
    ] {
        assert_eq!(apply(builder, set), TP_STATUS_INVALID_ARGUMENT);
        assert_eq!(builder_message(builder), message);
    }
    // SAFETY: `builder` is live; the ID pointer is null with a nonzero length.
    let status = unsafe { tp_policy_builder_preset(builder, ptr::null(), 7) };
    assert_eq!(status, TP_STATUS_INVALID_ARGUMENT);
    assert_eq!(
        builder_message(builder),
        "a null pointer with a nonzero length"
    );
    // A call that succeeds clears the message.
    assert_eq!(apply(builder, Set::Bom(TP_BOM_STRIP)), TP_STATUS_OK);
    assert_eq!(builder_message(builder), "");
    // The refused calls changed nothing, and the builder builds the same policy again.
    let (status, second) = build_from(builder);
    assert_eq!(status, TP_STATUS_OK);
    assert_eq!(pinned(second), pinned(first));
    // SAFETY: Each handle came from this test and is freed once.
    unsafe {
        tp_policy_free(first);
        tp_policy_free(second);
        tp_policy_builder_free(builder);
    }
}

/// Why the builder's most recent setter call was refused, or empty.
fn builder_message(builder: *const TpPolicyBuilder) -> String {
    let mut buf = [0u8; 256];
    let mut len = 999usize;
    // SAFETY: `builder` is live and the buffer arguments match a local stack buffer.
    let status =
        unsafe { tp_policy_builder_message(builder, buf.as_mut_ptr(), buf.len(), &raw mut len) };
    assert_eq!(status, TP_STATUS_OK);
    String::from_utf8_lossy(buf.get(..len).unwrap_or(&[])).into_owned()
}

#[test]
fn a_setting_that_makes_no_policy_is_refused_at_its_call() {
    // Each of these makes no policy even alone, so the setter refuses it and says why.
    let refused = [
        (
            Set::Action("emoji@1", TP_ACTION_REPAIR),
            "emoji@1 has no repair",
        ),
        (
            Set::Limit(TP_UNIT_GRAPHEMES, Some(3), Some(2)),
            "graphemes minimum limit exceeds maximum",
        ),
        (
            Set::Limit(TP_UNIT_BYTES, None, Some(1 << 53)),
            "bytes limit exceeds the maximum 9007199254740991",
        ),
    ];
    let builder = new_builder(EDITION);
    assert_eq!(apply(builder, Set::Any), TP_STATUS_OK);
    for (set, expected) in refused {
        assert_eq!(apply(builder, set), TP_STATUS_POLICY_ERROR, "{expected}");
        assert_eq!(builder_message(builder), expected);
    }
    // The refused settings left the builder as it was.
    let (status, policy) = build_from(builder);
    assert_eq!(status, TP_STATUS_OK);
    assert_eq!(pinned(policy), format!("{}", pinned_of(&[Set::Any])));
    // SAFETY: Each handle came from this test and is freed once.
    unsafe {
        tp_policy_free(policy);
        tp_policy_builder_free(builder);
    }

    // A builder starts with every character allowed.
    assert_eq!(
        pinned_of(&[Set::Preset("prose@1")]),
        pinned_of(&[Set::Preset("prose@1"), Set::Any])
    );
    // SAFETY: Null arguments are rejected before any read or write through them.
    unsafe {
        let mut len = 7usize;
        assert_eq!(
            tp_policy_builder_message(ptr::null(), ptr::null_mut(), 0, &raw mut len),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(len, 0);
    }

    let builder = new_builder(EDITION);
    let mut policy: *mut TpPolicy = ptr::null_mut();
    // SAFETY: `builder` is live; null arguments are rejected before any read or write.
    unsafe {
        assert_eq!(
            tp_policy_builder_build(ptr::null(), &raw mut policy),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_policy_builder_build(builder, ptr::null_mut()),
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
        Set::Pack("latin-text@1"),
        Set::Pack("greek-text@1"),
        Set::Limit(TP_UNIT_GRAPHEMES, None, Some(80)),
        Set::Limit(TP_UNIT_BYTES, Some(0), None),
        Set::Bom(TP_BOM_STRIP),
    ];
    let policy = build(&settings);
    let text = pinned(policy);
    assert_eq!(
        text.rsplit_once(':').map(|(body, _)| body),
        Some(
            "tp1:u18.0.0-e18.0-cldr49-r1:greek-text@1+latin-text@1:bidi-controls@1=reject,bom=strip,\
             bytes=0..,controls-except-lf@1=reject,cr@1=repair,detached-marks@1=reject,\
             emoji@1=reject,excessive-marks@1=reject,graphemes=..80,invisibles@1=reject,\
             non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,\
             paste-debris@1=repair,\
             private-use@1=reject,replacement-characters@1=reject,tag-payloads@1=reject,unassigned@1=reject"
        )
    );
    let (status, parsed, message, error) = parse(&text);
    assert_eq!(status, TP_STATUS_OK, "{message}");
    assert_eq!(error, tp_policy_error_t::default());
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
fn policy_builder_refuse_hidden_deletions_turns_hidden_deletions_into_rejections() {
    // SAFETY: Null builder is refused without touching memory.
    assert_eq!(
        unsafe { tp_policy_builder_refuse_hidden_deletions(ptr::null_mut()) },
        TP_STATUS_INVALID_ARGUMENT
    );
    let mut builder: *mut TpPolicyBuilder = ptr::null_mut();
    let edition = b"u18.0.0-e18.0-cldr49-r1";
    let prose = b"prose@1";
    let label = b"label@1";
    let soft_hyphens = b"soft-hyphens@1";
    let options = options_for(128);
    // SAFETY: Every pointer is valid for its length and every handle is freed once.
    unsafe {
        assert_eq!(
            tp_policy_builder_new(edition.as_ptr(), edition.len(), &mut builder),
            TP_STATUS_OK
        );
        assert_eq!(
            tp_policy_builder_preset(builder, prose.as_ptr(), prose.len()),
            TP_STATUS_OK
        );
        assert_eq!(
            tp_policy_builder_refuse_hidden_deletions(builder),
            TP_STATUS_OK
        );
        let mut strict_prose: *mut TpPolicy = ptr::null_mut();
        assert_eq!(
            tp_policy_builder_build(builder, &mut strict_prose),
            TP_STATUS_OK
        );
        let prose_pin = pinned(strict_prose);
        assert!(prose_pin.contains("paste-debris@1=reject"), "{prose_pin}");
        assert!(prose_pin.contains("non-nfc@1=repair"), "{prose_pin}");
        assert!(prose_pin.contains("cr@1=repair"), "{prose_pin}");
        assert!(
            prose_pin.contains("line-end-whitespace@1=repair"),
            "{prose_pin}"
        );

        assert_eq!(
            tp_policy_builder_preset(builder, label.as_ptr(), label.len()),
            TP_STATUS_OK
        );
        assert_eq!(
            tp_policy_builder_refuse_hidden_deletions(builder),
            TP_STATUS_OK
        );
        let mut strict_label: *mut TpPolicy = ptr::null_mut();
        assert_eq!(
            tp_policy_builder_build(builder, &mut strict_label),
            TP_STATUS_OK
        );
        let label_pin = pinned(strict_label);
        assert!(label_pin.contains("paste-debris@1=reject"), "{label_pin}");
        assert!(label_pin.contains("soft-hyphens@1=reject"), "{label_pin}");
        assert!(label_pin.contains("word-joiners@1=reject"), "{label_pin}");
        assert!(label_pin.contains("space-variants@1=repair"), "{label_pin}");
        assert!(
            label_pin.contains("hyphen-variants@1=repair"),
            "{label_pin}"
        );

        let section = "12\u{2009}b\u{00A7}".as_bytes();
        let mut adm_ok: *mut TpAdmission = ptr::null_mut();
        assert_eq!(
            tp_admit_bytes(
                strict_label,
                TP_ENCODING_UTF8,
                section.as_ptr(),
                section.len(),
                &options,
                0,
                &mut adm_ok
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_admission_outcome(adm_ok), TP_OUTCOME_PASS);
        tp_admission_free(adm_ok);

        let shy = "hand\u{00AD}book".as_bytes();
        let mut adm_no: *mut TpAdmission = ptr::null_mut();
        assert_eq!(
            tp_admit_bytes(
                strict_label,
                TP_ENCODING_UTF8,
                shy.as_ptr(),
                shy.len(),
                &options,
                0,
                &mut adm_no
            ),
            TP_STATUS_OK
        );
        assert_eq!(tp_admission_outcome(adm_no), TP_OUTCOME_REFUSE);
        tp_admission_free(adm_no);

        // Overriding one rule back to repair after refuse_hidden_deletions works.
        assert_eq!(
            tp_policy_builder_action(
                builder,
                soft_hyphens.as_ptr(),
                soft_hyphens.len(),
                TP_ACTION_REPAIR
            ),
            TP_STATUS_OK
        );
        let mut keep_shy: *mut TpPolicy = ptr::null_mut();
        assert_eq!(
            tp_policy_builder_build(builder, &mut keep_shy),
            TP_STATUS_OK
        );
        let keep_shy_pin = pinned(keep_shy);
        assert!(
            keep_shy_pin.contains("soft-hyphens@1=repair"),
            "{keep_shy_pin}"
        );
        assert!(
            keep_shy_pin.contains("paste-debris@1=reject"),
            "{keep_shy_pin}"
        );
        tp_policy_free(strict_prose);
        tp_policy_free(strict_label);
        tp_policy_free(keep_shy);
        tp_policy_builder_free(builder);
    }
}

#[test]
fn a_pass_gives_its_text_and_record_and_owns_both() {
    let policy = build(PROSE_STRIP);
    let options = options_for(1024);

    // A UTF-8 signature, then "e" U+0301 " @name", in a buffer overwritten after the call.
    let mut input = b"\xEF\xBB\xBFe\xCC\x81 @name".to_vec();
    let (status, admission) = admit_bytes(policy, TP_ENCODING_UTF8, &input, &options, true);
    assert_eq!(status, TP_STATUS_OK);
    input.fill(b'X');
    drop(input);
    // SAFETY: Freed once; the admission owns everything it gives.
    unsafe { tp_policy_free(policy) };

    // SAFETY: `admission` is live.
    assert_eq!(unsafe { tp_admission_outcome(admission) }, TP_OUTCOME_PASS);
    assert_eq!(
        accepted(admission).as_deref(),
        Some("\u{e9} @name".as_bytes())
    );
    assert_eq!(
        admission_json(admission),
        "{\"counts\":{\"bytes\":8,\"graphemes\":7,\"scalars\":7,\"utf16_units\":7},\
         \"ingress\":{\"consumed_signature\":[0,3],\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\"},\
         \"repairs\":[{\"before\":[0,3],\"replacement\":\"\u{e9}\",\
         \"rule\":\"non-nfc@1\",\"source\":{\"kind\":\"exact\",\"span\":[3,6]},\"surviving\":[0,2]}]}"
    );

    // The JSON writer checks its arguments and writes nothing into a short buffer.
    let mut small = [0u8; 4];
    let mut needed = 0usize;
    // SAFETY: `admission` is live; null arguments are rejected before any write through them.
    unsafe {
        assert_eq!(
            tp_admission_json(admission, ptr::null_mut(), 1, &raw mut needed),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_admission_json(admission, small.as_mut_ptr(), 1, ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_admission_json(admission, small.as_mut_ptr(), small.len(), &raw mut needed),
            TP_STATUS_BUFFER_TOO_SMALL
        );
        assert_eq!(small, [0; 4]);
        assert!(needed > small.len());
        assert_eq!(
            tp_admission_accepted_utf8(admission, ptr::null_mut(), &raw mut needed),
            TP_STATUS_INVALID_ARGUMENT
        );
        tp_admission_free(admission);
    }

    // UTF-16LE with its signature, and an empty input given as a null pointer.
    let policy = build(PROSE_STRIP);
    let utf16le = [0xFF, 0xFE, b'e', 0x00, 0x01, 0x03, b'a', 0x00];
    for (bytes, text) in [(&utf16le[..], "\u{e9}a"), (&[][..], "")] {
        let (status, admission) = admit_bytes(policy, TP_ENCODING_UTF16_LE, bytes, &options, false);
        assert_eq!(status, TP_STATUS_OK);
        assert_eq!(accepted(admission).as_deref(), Some(text.as_bytes()));
        // SAFETY: Freed once.
        unsafe { tp_admission_free(admission) };
    }
    let mut empty: *mut TpAdmission = ptr::null_mut();
    // SAFETY: A null pointer with no bytes is valid.
    let status = unsafe {
        tp_admit_bytes(
            policy,
            TP_ENCODING_UTF8,
            ptr::null(),
            0,
            &raw const options,
            0,
            &raw mut empty,
        )
    };
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: Each handle is freed once.
    unsafe {
        tp_admission_free(empty);
        tp_policy_free(policy);
    }
}

#[test]
fn native_utf16_refusals_are_located_in_code_units() {
    let prose = build(PROSE_STRIP);
    let allow_nul = build(&[Set::Any]);
    let options = options_for(1024);

    // A lone surrogate is refused at ingress, at its code unit.
    let (status, lone) = admit_units(prose, &[0x0061, 0xD800], &options, true);
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: `lone` is live.
    assert_eq!(unsafe { tp_admission_outcome(lone) }, TP_OUTCOME_REFUSE);
    assert_eq!(accepted(lone), None);
    assert_eq!(
        admission_json(lone),
        "{\"at\":{\"stage\":\"ingress\"},\"counts\":[{\"count\":1,\"subject\":{\"kind\":\"encoding\"}}],\
         \"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-16\",\"offset_unit\":\"utf16_units\"},\
         \"violations\":{\"items\":[{\"at\":{\"stage\":\"ingress\"},\"location\":{\"kind\":\"exact\",\
         \"span\":[1,2]},\"reason\":{\"error\":\"unpaired_high_surrogate\",\
         \"kind\":\"invalid_encoding\"}}],\"total\":1,\"truncated\":false}}"
    );

    // An embedded NUL: prose@1 refuses it at its unit, and a policy without rules keeps it.
    let nul = [0x0061, 0x0000, 0x0062];
    let (status, refused) = admit_units(prose, &nul, &options, true);
    assert_eq!(status, TP_STATUS_OK);
    let json = admission_json(refused);
    assert!(
        json.contains(
            "{\"at\":{\"stage\":\"candidate\"},\"location\":{\"kind\":\"exact\",\"span\":[1,2]},\
             \"reason\":{\"kind\":\"rule\",\"match\":{\"classes\":[\"Cc\"],\"kind\":\"scalar\",\
             \"name\":\"NULL\",\"scalar\":0},\"rule\":\"controls-except-lf@1\"}}"
        ),
        "{json}"
    );
    assert!(
        json.contains("\"diagnostic\":{\"at\":{\"stage\":\"candidate\"},\"text\":\"a\\u0000b\"}"),
        "{json}"
    );
    let (status, kept) = admit_units(allow_nul, &nul, &options, false);
    assert_eq!(status, TP_STATUS_OK);
    assert_eq!(accepted(kept).as_deref(), Some(&b"a\0b"[..]));

    // An odd UTF-16 byte length is refused at its last byte.
    let (status, odd) = admit_bytes(
        prose,
        TP_ENCODING_UTF16_BE,
        &[0x00, b'a', b'b'],
        &options,
        false,
    );
    assert_eq!(status, TP_STATUS_OK);
    assert!(admission_json(odd).contains(
        "\"location\":{\"kind\":\"exact\",\"span\":[2,3]},\"reason\":{\"error\":\"odd_utf16_byte_length\""
    ));

    // Native units have their own entry point, and an unaligned pointer is refused.
    assert_eq!(
        admit_bytes(prose, TP_ENCODING_UTF16_NATIVE, &[], &options, false),
        (TP_STATUS_UNSUPPORTED, ptr::null_mut())
    );
    assert_eq!(
        admit_bytes(prose, 0, &[], &options, false),
        (TP_STATUS_INVALID_ARGUMENT, ptr::null_mut())
    );
    let raw_bytes = [0u8; 6];
    let mut dummy: *mut TpAdmission = ptr::dangling_mut();
    // SAFETY: The pointer is rejected before it is read.
    unsafe {
        let unaligned = raw_bytes.as_ptr().add(1).cast::<u16>();
        assert_eq!(
            tp_admit_utf16(prose, unaligned, 1, &raw const options, 0, &raw mut dummy),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert!(dummy.is_null());
        assert_eq!(
            tp_admit_utf16(
                ptr::null(),
                ptr::null(),
                0,
                &raw const options,
                0,
                &raw mut dummy
            ),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_admit_utf16(prose, ptr::null(), 0, ptr::null(), 0, &raw mut dummy),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_admit_utf16(
                prose,
                ptr::null(),
                0,
                &raw const options,
                0,
                ptr::null_mut()
            ),
            TP_STATUS_INVALID_ARGUMENT
        );
        for handle in [lone, refused, kept, odd] {
            tp_admission_free(handle);
        }
        tp_policy_free(prose);
        tp_policy_free(allow_nul);
    }
}

#[test]
fn limits_and_repair_conflicts_are_violations_of_their_stage() {
    let policy = build(&[
        Set::Any,
        Set::Action("line-end-whitespace@1", TP_ACTION_REPAIR),
        Set::Limit(TP_UNIT_BYTES, Some(2), Some(4)),
        Set::Limit(TP_UNIT_SCALARS, None, Some(5)),
    ]);
    let limit = |actual: u64, bound: u64, direction: &str, unit: &str| {
        format!(
            "{{\"at\":{{\"stage\":\"output\"}},\"location\":{{\"kind\":\"whole_field\"}},\"reason\":\
             {{\"actual\":{actual},\"bound\":{bound},\"direction\":\"{direction}\",\"kind\":\"limit\",\
             \"unit\":\"{unit}\"}}}}"
        )
    };
    let (outcome, short) = admit_text(policy, "a", false);
    assert_eq!(outcome, TP_OUTCOME_REFUSE);
    assert!(short.contains(&limit(1, 2, "min", "bytes")), "{short}");
    // Both maxima, in unit order.
    let (_, long) = admit_text(policy, "abcdef", false);
    assert!(
        long.contains(&format!(
            "\"items\":[{},{}]",
            limit(6, 4, "max", "bytes"),
            limit(6, 5, "max", "scalars")
        )),
        "{long}"
    );
    assert!(long.contains(
        "\"counts\":[{\"count\":1,\"subject\":{\"direction\":\"max\",\"kind\":\"limit\",\
         \"unit\":\"bytes\"}},{\"count\":1,\"subject\":{\"direction\":\"max\",\"kind\":\"limit\",\
         \"unit\":\"scalars\"}}]"
    ));
    // Removing the space before a combining mark would change the graphemes.
    let (_, conflict) = admit_text(policy, "a \u{301}", true);
    assert_eq!(
        conflict,
        "{\"at\":{\"rule\":\"line-end-whitespace@1\",\"stage\":\"repair\"},\"counts\":[{\"count\":1,\
         \"subject\":{\"kind\":\"rule\",\"rule\":\"line-end-whitespace@1\"}}],\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\"},\"violations\":\
         {\"items\":[{\"at\":{\"rule\":\"line-end-whitespace@1\",\"stage\":\"repair\"},\"location\":\
         {\"kind\":\"disjoint\",\"spans\":[[0,1],[2,4]]},\"reason\":{\"cause\":\
         \"changes_grapheme_segmentation\",\"kind\":\"repair_conflict\",\"rule\":\
         \"line-end-whitespace@1\"}}],\"total\":1,\"truncated\":false}}"
    );
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };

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
    assert!(tp_wasm_alloc(usize::MAX).is_null());
}

const SPACES_AND_DIRECTION: [Set<'static>; 3] = [
    Set::Any,
    Set::Action("bidi-controls@1", TP_ACTION_REJECT),
    Set::Action("space-variants@1", TP_ACTION_REJECT),
];

#[test]
fn a_refusal_lists_its_violations_in_order_and_names_their_characters() {
    let policy = build(&SPACES_AND_DIRECTION);
    let text = "a\u{A0}b\u{A0}c\u{202E}d";
    let (_, json) = admit_text(policy, text, true);
    let scalar = |span: [u32; 2], class: &str, name: &str, scalar: u32, rule: &str| {
        format!(
            "{{\"at\":{{\"stage\":\"candidate\"}},\"location\":{{\"kind\":\"exact\",\"span\":[{},{}]}},\
             \"reason\":{{\"kind\":\"rule\",\"match\":{{\"classes\":[\"{class}\"],\"kind\":\"scalar\",\
             \"name\":\"{name}\",\"scalar\":{scalar}}},\"rule\":\"{rule}\"}}}}",
            span[0], span[1]
        )
    };
    let nbsp = |at| {
        scalar(
            at,
            "White_Space",
            "NO-BREAK SPACE",
            0xA0,
            "space-variants@1",
        )
    };
    assert_eq!(
        json,
        format!(
            "{{\"at\":{{\"stage\":\"candidate\"}},\"counts\":[{{\"count\":1,\"subject\":{{\"kind\":\
             \"rule\",\"rule\":\"bidi-controls@1\"}}}},{{\"count\":2,\"subject\":{{\"kind\":\"rule\",\
             \"rule\":\"space-variants@1\"}}}}],\"diagnostic\":{{\"at\":{{\"stage\":\"candidate\"}},\
             \"text\":\"a\\u00a0b\\u00a0c\\u202ed\"}},\"ingress\":{{\"consumed_signature\":null,\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\"}},\"violations\":{{\"items\":[{},{},{}],\"total\":3,\
             \"truncated\":false}}}}",
            nbsp([1, 3]),
            nbsp([4, 6]),
            scalar(
                [7, 10],
                "Cf\",\"Bidi_Control\",\"Default_Ignorable_Code_Point",
                "RIGHT-TO-LEFT OVERRIDE",
                0x202E,
                "bidi-controls@1"
            ),
        )
    );
    // Without the diagnostic, the same refusal keeps no text.
    let (_, plain) = admit_text(policy, text, false);
    assert!(!plain.contains("\"diagnostic\""), "{plain}");

    // A refusal keeps the first 64 violations and counts them all.
    let many = "a\u{A0}".repeat(100);
    let (_, truncated) = admit_text(policy, &many, false);
    let value = parse_json(&truncated).ok();
    let violations = value
        .as_ref()
        .and_then(JcsValue::as_object)
        .and_then(|refusal| refusal.get("violations"))
        .and_then(JcsValue::as_object);
    let items = violations
        .and_then(|v| v.get("items"))
        .and_then(JcsValue::as_array)
        .map(<[JcsValue]>::len);
    assert_eq!(items, Some(64), "{truncated}");
    assert!(
        truncated.contains("\"total\":100,\"truncated\":true"),
        "{truncated}"
    );
    assert!(
        truncated.contains(
            "{\"count\":100,\"subject\":{\"kind\":\"rule\",\"rule\":\"space-variants@1\"}}"
        )
    );
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };

    // A styled character gives its compatibility tag.
    let styled = build(&[
        Set::Any,
        Set::Action("styled-alphanumerics@1", TP_ACTION_REJECT),
    ]);
    let (_, squared) = admit_text(styled, "2\u{B2}", false);
    assert!(
        squared.contains(
            "\"location\":{\"kind\":\"exact\",\"span\":[1,3]},\"reason\":{\"kind\":\"rule\",\"match\":\
             {\"kind\":\"styled_compatibility\",\"name\":\"SUPERSCRIPT TWO\",\"scalar\":178,\
             \"tag\":\"<super>\"},\"rule\":\"styled-alphanumerics@1\"}"
        ),
        "{squared}"
    );
    // SAFETY: Freed once.
    unsafe { tp_policy_free(styled) };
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
                if pack.contains('@') {
                    assert_eq!(apply(builder, Set::Pack(pack)), TP_STATUS_OK, "{pack}");
                } else {
                    let (lo, hi) = match pack.split_once("..") {
                        Some((a, b)) => (a, b),
                        None => (pack, pack),
                    };
                    let start = u32::from_str_radix(lo.strip_prefix('u').unwrap_or(lo), 16);
                    let end = u32::from_str_radix(hi.strip_prefix('u').unwrap_or(hi), 16);
                    assert!(start.is_ok() && end.is_ok(), "{pack}");
                    let (Ok(start), Ok(end)) = (start, end) else {
                        return;
                    };
                    assert_eq!(
                        unsafe { tp_policy_builder_repertoire_scalar_range(builder, start, end) },
                        TP_STATUS_OK,
                        "{pack}"
                    );
                }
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

/// The ABI constant for the policy string error the vectors name.
fn error_kind(name: &str) -> TpPolicyErrorKind {
    match name {
        "InvalidSyntax" => TP_POLICY_ERROR_INVALID_SYNTAX,
        "UnsupportedVersion" => TP_POLICY_ERROR_UNSUPPORTED_VERSION,
        "UnsupportedEdition" => TP_POLICY_ERROR_UNSUPPORTED_EDITION,
        "UnknownId" => TP_POLICY_ERROR_UNKNOWN_ID,
        "Duplicate" => TP_POLICY_ERROR_DUPLICATE,
        "RedundantSetting" => TP_POLICY_ERROR_REDUNDANT_SETTING,
        "Noncanonical" => TP_POLICY_ERROR_NONCANONICAL,
        "ChecksumMismatch" => TP_POLICY_ERROR_CHECKSUM_MISMATCH,
        "UnexpectedChecksum" => TP_POLICY_ERROR_UNEXPECTED_CHECKSUM,
        "NoRepair" => TP_POLICY_ERROR_NO_REPAIR,
        "ConflictingLimits" => TP_POLICY_ERROR_CONFLICTING_LIMITS,
        "IntegerOutOfRange" => TP_POLICY_ERROR_INTEGER_OUT_OF_RANGE,
        "FeatureDisabled" => TP_POLICY_ERROR_FEATURE_DISABLED,
        "InvalidRepertoireScalar" => TP_POLICY_ERROR_INVALID_REPERTOIRE_SCALAR,
        _ => 0,
    }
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
        let (status, handle, message, _) = parse(&string);
        assert_eq!(status, TP_STATUS_OK, "{name}: {message}");
        assert_eq!(pinned(handle), string, "{name}");

        let builder = new_builder(&text(entry, "edition"));
        apply_vector(builder, entry);
        let (status, built) = build_from(builder);
        assert_eq!(status, TP_STATUS_OK, "{name}");
        assert_eq!(pinned(built), string, "{name}");

        // A parsed policy reads back the settings it was built from.
        assert_eq!(settings_json(handle), vector_settings(entry), "{name}");
        // Its settings under its own edition make the same policy again.
        let (status, again, message) = with_edition(handle, &text(entry, "edition"));
        assert_eq!(status, TP_STATUS_OK, "{name}: {message}");
        assert_eq!(pinned(again), string, "{name}");
        // SAFETY: The handles came from this test and are freed once.
        unsafe {
            tp_policy_free(handle);
            tp_policy_free(built);
            tp_policy_free(again);
            tp_policy_builder_free(builder);
        }
    }

    // Each refused string gives the kind the vector names, and the byte range its message ends
    // with.
    let invalid = group("invalid");
    assert!(invalid.len() >= 40);
    let unavailable = [
        "UnsupportedVersion",
        "UnsupportedEdition",
        "UnknownId",
        "FeatureDisabled",
    ];
    for (name, entry) in &invalid {
        let string = text(entry, "string");
        let (status, handle, message, error) = parse(&string);
        let kind = text(entry, "error");
        assert_eq!(status, TP_STATUS_POLICY_ERROR, "{name}");
        assert!(handle.is_null(), "{name}");
        assert_eq!(error.kind, error_kind(&kind), "{name}");
        assert!(
            message.ends_with(&format!("(bytes {}..{})", error.start, error.end)),
            "{name}: {message}"
        );
        assert_eq!(
            tp_policy_error_is_unavailable(error.kind),
            u8::from(unavailable.contains(&kind.as_str())),
            "{name}"
        );
        // The edition is known from the reader's edition step on, after the checksum: the second
        // section.
        let edition = string
            .get(index(error.edition_start)..index(error.edition_end))
            .unwrap_or_default();
        if ["InvalidSyntax", "UnsupportedVersion", "ChecksumMismatch"].contains(&kind.as_str()) {
            assert_eq!((error.edition_start, error.edition_end), (0, 0), "{name}");
        } else {
            assert_eq!(Some(edition), string.split(':').nth(1), "{name}");
        }
        if kind == "UnsupportedEdition" {
            assert_eq!(
                message,
                format!(
                    "edition is not supported by this build: {edition}; it installs {EDITION} \
                     (bytes {}..{})",
                    error.start, error.end
                ),
                "{name}"
            );
        }
        if kind == "UnknownId" {
            let id = string
                .get(index(error.start)..index(error.end))
                .unwrap_or_default();
            assert!(
                message.starts_with(&format!("unknown preset, rule or pack ID: {id} (bytes ")),
                "{name}: {message}"
            );
        }
    }
    for kind in [
        0,
        TP_POLICY_ERROR_INVALID_SYNTAX,
        TP_POLICY_ERROR_FEATURE_DISABLED + 1,
    ] {
        assert_eq!(tp_policy_error_is_unavailable(kind), 0, "{kind}");
    }

    // The strict reader refuses every short form, even one that expands to a valid policy.
    let short = group("short");
    assert!(short.len() >= 10);
    for (name, entry) in &short {
        let (status, handle, message, error) = parse(&text(entry, "short"));
        assert_eq!(status, TP_STATUS_POLICY_ERROR, "{name}");
        assert!(handle.is_null(), "{name}");
        assert_ne!(error.kind, 0, "{name}");
        assert!(message.contains("(bytes "), "{name}: {message}");
        let pinned_text = text(entry, "pinned");
        let (status, handle, message, _) = parse(&pinned_text);
        assert_eq!(status, TP_STATUS_OK, "{name}: {message}");
        assert_eq!(pinned(handle), pinned_text, "{name}");
        // SAFETY: `handle` came from `parse` and is freed once.
        unsafe { tp_policy_free(handle) };
    }

    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut out_ptr: *const u8 = ptr::null();
    let mut out_len = 7usize;
    // SAFETY: Null arguments are rejected before any read or write through them; the error
    // and diagnostic slots are optional.
    unsafe {
        assert_eq!(
            tp_policy_parse(
                ptr::null(),
                4,
                &raw mut policy,
                ptr::null_mut(),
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

/// A byte offset the library reported, as an index.
fn index(offset: u64) -> usize {
    usize::try_from(offset).unwrap_or(usize::MAX)
}

/// `policy`'s settings JSON.
fn settings_json(policy: *const TpPolicy) -> String {
    read_sized_json(|b, c, l| {
        // SAFETY: `policy` is live; the buffer arguments follow the probe protocol.
        unsafe { tp_policy_settings_json(policy, b, c, l) }
    })
    .unwrap_or_else(|e| e)
}

/// The settings JSON a valid vector's components describe: its rules as `actions`, and only
/// the bounds it sets.
fn vector_settings(entry: &JcsValue) -> String {
    let field = |key: &str| entry.as_object().and_then(|entry| entry.get(key));
    let object = |key: &str| {
        field(key)
            .and_then(JcsValue::as_object)
            .map(|object| object.entries().to_vec())
            .unwrap_or_default()
    };
    let actions: Vec<String> = object("rules")
        .iter()
        .map(|(rule, action)| format!("\"{rule}\":\"{}\"", action.as_str().unwrap_or_default()))
        .collect();
    let limits: Vec<String> = object("limits")
        .iter()
        .map(|(unit, bounds)| {
            let bound = |key: &str| {
                bounds
                    .as_object()
                    .and_then(|bounds| bounds.get(key))
                    .and_then(JcsValue::as_u64)
                    .map(|value| format!("\"{key}\":{value}"))
            };
            let set: Vec<String> = [bound("max"), bound("min")].into_iter().flatten().collect();
            format!("\"{unit}\":{{{}}}", set.join(","))
        })
        .collect();
    let repertoire = match field("repertoire") {
        Some(JcsValue::Array(packs)) => format!(
            "[{}]",
            packs
                .iter()
                .map(|pack| format!("\"{}\"", pack.as_str().unwrap_or_default()))
                .collect::<Vec<_>>()
                .join(",")
        ),
        _ => "\"any\"".to_owned(),
    };
    let text = |key: &str| field(key).and_then(JcsValue::as_str).unwrap_or_default();
    format!(
        "{{\"actions\":{{{}}},\"bom\":\"{}\",\"edition\":\"{}\",\"limits\":{{{}}},\"repertoire\":{repertoire}}}",
        actions.join(","),
        text("bom"),
        text("edition"),
        limits.join(",")
    )
}

/// `tp_policy_with_edition`: the status, the policy (null unless the status is OK) and the
/// diagnostic.
fn with_edition(policy: *const TpPolicy, edition: &str) -> (TpStatus, *mut TpPolicy, String) {
    let mut out: *mut TpPolicy = ptr::dangling_mut();
    let mut words = [0xA5u8; 512];
    let mut diagnostic = diagnostic_over(&mut words);
    // SAFETY: All pointers and capacities match local values that outlive the call.
    let status = unsafe {
        tp_policy_with_edition(
            policy,
            edition.as_ptr(),
            edition.len(),
            &raw mut out,
            &raw mut diagnostic,
        )
    };
    let message = diagnostic_words(&diagnostic, &words);
    (status, out, message)
}

#[test]
fn with_edition_builds_the_same_settings_only_under_an_installed_edition() {
    let policy = build(&[
        Set::Preset("label@1"),
        Set::Pack("latin-text@1"),
        Set::Pack("greek-text@1"),
        Set::Limit(TP_UNIT_GRAPHEMES, Some(3), Some(20)),
        Set::Bom(TP_BOM_STRIP),
    ]);
    let settings = settings_json(policy);
    assert!(
        settings.contains(
            ",\"bom\":\"strip\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\
             \"limits\":{\"graphemes\":{\"max\":20,\"min\":3}},\
             \"repertoire\":[\"greek-text@1\",\"latin-text@1\"]}"
        ),
        "{settings}"
    );
    assert!(parse_json(&settings).is_ok(), "{settings}");

    let absent = "u99.0.0-e99.0-cldr99-r1";
    let (status, out, message) = with_edition(policy, absent);
    assert_eq!(status, TP_STATUS_UNSUPPORTED);
    assert!(out.is_null());
    assert_eq!(
        message,
        format!("this build does not install edition {absent}; it installs {EDITION}")
    );
    let (status, out, _) = with_edition(ptr::null(), EDITION);
    assert_eq!(status, TP_STATUS_INVALID_ARGUMENT);
    assert!(out.is_null());
    let mut len = 0usize;
    // SAFETY: Null arguments are rejected before any read or write through them.
    unsafe {
        assert_eq!(
            tp_policy_settings_json(ptr::null(), ptr::null_mut(), 0, &raw mut len),
            TP_STATUS_INVALID_ARGUMENT
        );
        tp_policy_free(policy);
    }
}

#[test]
fn every_status_has_its_constant_name() {
    let name = |status| {
        // SAFETY: The library returns a static NUL-terminated string for every value.
        unsafe { std::ffi::CStr::from_ptr(tp_status_name(status)) }
            .to_str()
            .unwrap_or_default()
            .to_owned()
    };
    let header = include_str!("../include/text_policy.h");
    let mut named = 0;
    for line in header.lines() {
        let Some((constant, value)) = line
            .strip_prefix("#define ")
            .and_then(|rest| rest.split_once(' '))
            .filter(|(constant, _)| constant.starts_with("TP_STATUS_"))
        else {
            continue;
        };
        let value = value
            .trim()
            .strip_prefix("UINT32_C(")
            .and_then(|value| value.strip_suffix(')'))
            .and_then(|value| value.parse().ok())
            .unwrap_or(u32::MAX);
        assert_eq!(name(value), constant);
        named += 1;
    }
    assert_eq!(named, 10);
    assert_eq!(name(10), "unknown status");
    assert_eq!(name(u32::MAX), "unknown status");
}

#[test]
fn each_violation_reads_without_json_as_the_record_gives_it() {
    let policy = build(&[
        Set::Preset("label@1"),
        Set::Action("paste-debris@1", TP_ACTION_REJECT),
        Set::Pack("latin-text@1"),
        Set::Limit(TP_UNIT_GRAPHEMES, Some(3), None),
    ]);
    let options = options_for(1024);
    // ZERO WIDTH SPACE at bytes 2..5: two rules and the repertoire name it.
    let (status, admission) = admit_bytes(
        policy,
        TP_ENCODING_UTF8,
        "Al\u{200B}ice".as_bytes(),
        &options,
        false,
    );
    assert_eq!(status, TP_STATUS_OK);
    let violations: Vec<(TpLocationKind, TpReasonKind, u64, u64, String)> = (0..)
        .map_while(|index| {
            let mut violation = tp_violation_t {
                location: 99,
                reason: 99,
                start: 99,
                end: 99,
                rule: ptr::dangling(),
                rule_len: 99,
                ..tp_violation_t::default()
            };
            // SAFETY: `admission` is live and `violation` is a valid stack slot.
            let status = unsafe { tp_admission_violation(admission, index, &raw mut violation) };
            if status != TP_STATUS_OK {
                assert_eq!(status, TP_STATUS_INVALID_ARGUMENT);
                assert!(violation.rule.is_null());
                assert_eq!((violation.location, violation.reason), (0, 0));
                return None;
            }
            let rule = if violation.rule.is_null() {
                assert_eq!(violation.rule_len, 0);
                String::new()
            } else {
                // SAFETY: The library borrows `rule_len` bytes at `rule` for its lifetime.
                String::from_utf8_lossy(unsafe {
                    std::slice::from_raw_parts(violation.rule, violation.rule_len)
                })
                .into_owned()
            };
            Some((
                violation.location,
                violation.reason,
                violation.start,
                violation.end,
                rule,
            ))
        })
        .collect();
    let json = admission_json(admission);
    // SAFETY: Freed once.
    unsafe { tp_admission_free(admission) };
    let exact = |reason, rule: &str| (TP_LOCATION_EXACT, reason, 2, 5, rule.to_owned());
    assert_eq!(
        violations,
        [
            exact(TP_REASON_RULE, "invisibles@1"),
            exact(TP_REASON_RULE, "paste-debris@1"),
        ],
        "{json}"
    );

    // A length limit is the whole field and names no rule; a pass has no violations.
    let (_, short) = admit_bytes(policy, TP_ENCODING_UTF8, b"ab", &options, false);
    let mut violation = tp_violation_t {
        start: 9,
        end: 9,
        ..tp_violation_t::default()
    };
    // SAFETY: `short` is live and `violation` is a valid stack slot.
    unsafe {
        assert_eq!(
            tp_admission_violation(short, 0, &raw mut violation),
            TP_STATUS_OK
        );
        assert_eq!(
            (
                violation.location,
                violation.reason,
                violation.start,
                violation.end
            ),
            (TP_LOCATION_WHOLE_FIELD, TP_REASON_LIMIT, 0, 0)
        );
        assert!(violation.rule.is_null());
        // The limit's numbers come without JSON: 2 graphemes, at least 3.
        assert_eq!(
            (violation.unit, violation.bound, violation.actual),
            (TP_UNIT_GRAPHEMES, 3, 2)
        );
        // A struct one byte short of the first published size is refused, unwritten.
        let mut short_struct = tp_violation_t {
            size: u32::try_from(std::mem::size_of::<tp_violation_t>() - 1).unwrap_or(0),
            ..tp_violation_t::default()
        };
        assert_eq!(
            tp_admission_violation(short, 0, &raw mut short_struct),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(short_struct.reason, 0);
        tp_admission_free(short);
    }
    // Every other reason leaves the limit members 0.
    let (_, wide) = admit_bytes(
        policy,
        TP_ENCODING_UTF8,
        "Al\u{200B}ice".as_bytes(),
        &options,
        false,
    );
    let mut violation = tp_violation_t {
        unit: 9,
        bound: 9,
        actual: 9,
        ..tp_violation_t::default()
    };
    // SAFETY: `wide` is live and `violation` is a valid stack slot.
    unsafe {
        assert_eq!(
            tp_admission_violation(wide, 0, &raw mut violation),
            TP_STATUS_OK
        );
        assert_eq!(
            (violation.unit, violation.bound, violation.actual),
            (0, 0, 0)
        );
        tp_admission_free(wide);
    }
    let (_, pass) = admit_bytes(policy, TP_ENCODING_UTF8, b"alice", &options, false);
    // SAFETY: `pass` is live; null arguments are rejected before any write through them.
    unsafe {
        assert_eq!(
            tp_admission_violation(pass, 0, &raw mut violation),
            TP_STATUS_UNSUPPORTED
        );
        assert_eq!(
            tp_admission_violation(pass, 0, ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_admission_violation(ptr::null(), 0, &raw mut violation),
            TP_STATUS_INVALID_ARGUMENT
        );
        tp_admission_free(pass);
        tp_policy_free(policy);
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
    let (status, handle, message, error) = parse(&changed);
    assert_eq!(status, TP_STATUS_POLICY_ERROR);
    assert!(handle.is_null());
    let start = body.len() as u64 + 1;
    assert_eq!(
        error,
        tp_policy_error_t {
            kind: TP_POLICY_ERROR_CHECKSUM_MISMATCH,
            start,
            end: start + 16,
            // The checksum is checked before the edition is read.
            edition_start: 0,
            edition_end: 0,
            ..tp_policy_error_t::default()
        }
    );
    assert_eq!(
        message,
        format!(
            "checksum does not match the policy (bytes {start}..{})",
            start + 16
        )
    );
}

#[test]
fn inspection_counts_scripts_once_per_script_extensions_value() {
    // Seven Thai letters, then an Arabic word with a comma and two Latin letters.
    let text = "\u{0E20}\u{0E32}\u{0E29}\u{0E32}\u{0E44}\u{0E17}\u{0E22} \
                \u{0645}\u{0631}\u{062D}\u{0628}\u{0627}\u{060C} ok";
    let properties = tp_inspection_request_t::default();
    let [(outcome, units), (_, bytes)] = inspect_both(text, &properties);
    assert_eq!(outcome, TP_INSPECTION_COMPLETE);
    let scripts = |json: &str| {
        json.split_once("\"scripts\":")
            .map(|(_, rest)| rest.to_owned())
            .unwrap_or_default()
    };
    assert_eq!(
        scripts(&units),
        "[{\"scalars\":7,\"scripts\":[{\"code\":\"Thai\",\"name\":\"Thai\"}]},\
         {\"scalars\":5,\"scripts\":[{\"code\":\"Arab\",\"name\":\"Arabic\"}]},\
         {\"scalars\":2,\"scripts\":[{\"code\":\"Latn\",\"name\":\"Latin\"}]},\
         {\"scalars\":1,\"scripts\":[{\"code\":\"Arab\",\"name\":\"Arabic\"},\
         {\"code\":\"Gara\",\"name\":\"Garay\"},{\"code\":\"Nkoo\",\"name\":\"Nko\"},\
         {\"code\":\"Rohg\",\"name\":\"Hanifi_Rohingya\"},{\"code\":\"Syrc\",\"name\":\"Syriac\"},\
         {\"code\":\"Thaa\",\"name\":\"Thaana\"},{\"code\":\"Yezi\",\"name\":\"Yezidi\"}]}]}"
    );
    assert_eq!(scripts(&bytes), scripts(&units));
    // Properties only: no rule feature is counted.
    assert!(!units.contains("\"feature\":\"rule/"), "{units}");
    assert!(
        units.contains("{\"count\":7,\"feature\":\"script/scx/Thai@1\"}"),
        "{units}"
    );
    assert!(units.contains("\"encoding\":\"utf-16\",\"offset_unit\":\"utf16_units\""));
    assert!(bytes.contains("\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\""));
}

#[test]
fn inspection_locates_occurrences_and_characters_in_the_input_units() {
    // U+1F600 takes two UTF-16 units and four bytes before the zero width space.
    let text = "\u{1F600}a\u{200B}b";
    let [(_, units), (_, bytes)] = inspect_both(text, &DETAILED);
    let zwsp = |span: &str| {
        format!(
            "{{\"feature\":\"rule/invisibles@1\",\"location\":{{\"kind\":\"exact\",\"span\":{span}}},\
             \"match\":{{\"classes\":[\"Cf\",\"Default_Ignorable_Code_Point\"],\"kind\":\"scalar\",\
             \"name\":\"ZERO WIDTH SPACE\",\"scalar\":8203}}}}"
        )
    };
    assert!(units.contains(&zwsp("[3,4]")), "{units}");
    assert!(bytes.contains(&zwsp("[5,8]")), "{bytes}");
    assert!(
        units.contains(
            "\"characters\":{\"items\":[{\"classes\":[\"Cf\",\"Default_Ignorable_Code_Point\"],\
             \"location\":{\"kind\":\"exact\",\"span\":[3,4]},\"name\":\"ZERO WIDTH SPACE\",\
             \"scalar\":8203}],\"total\":1,\"truncated\":false}"
        ),
        "{units}"
    );
    assert!(
        units.contains("{\"count\":1,\"feature\":\"rule/invisibles@1\"}"),
        "{units}"
    );
    assert!(
        units.contains("{\"count\":1,\"feature\":\"rule/emoji@1\"}"),
        "{units}"
    );

    // A request that keeps less changes no count.
    let fewer = tp_inspection_request_t {
        occurrences_per_feature: 0,
        characters: 0,
        ..DETAILED
    };
    let [(_, counted), _] = inspect_both(text, &fewer);
    assert!(
        counted.contains("\"occurrences\":{\"items\":[],\"total\":"),
        "{counted}"
    );
    assert!(counted.contains("\"characters\":{\"items\":[],\"total\":1,\"truncated\":true}"));
    let features = |json: &str| {
        json.split("\"features\":").nth(1).map(|rest| {
            rest.split("\"ingress\"")
                .next()
                .unwrap_or_default()
                .to_owned()
        })
    };
    assert_eq!(features(&counted), features(&units));

    // A malformed input is located, and nothing is counted.
    let lone = [0x0061u16, 0xDC00];
    let (status, invalid) = inspect(
        EDITION,
        None,
        lone.as_ptr().cast(),
        4,
        &DETAILED,
        &options_for(64),
    );
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: `invalid` is live.
    assert_eq!(
        unsafe { tp_inspection_outcome(invalid) },
        TP_INSPECTION_INVALID_ENCODING
    );
    assert_eq!(
        inspection_json(invalid),
        "{\"error\":\"unpaired_low_surrogate\",\"format\":\"inspection-experimental-3\",\
         \"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-16\",\"offset_unit\":\"utf16_units\"},\
         \"location\":{\"kind\":\"exact\",\"span\":[1,2]}}"
    );
    // SAFETY: Freed once.
    unsafe { tp_inspection_free(invalid) };
}

#[test]
fn inspection_arguments_and_caps_fail_closed() {
    let options = options_for(4096);
    let text = "\u{0E20}\u{0E32}";
    let units: Vec<u16> = text.encode_utf16().collect();
    let at = units.as_ptr().cast::<u8>();
    let input_bytes = 2 * units.len() as u64;
    let request = tp_inspection_request_t::default();
    for (caps, expected) in [
        (
            tp_options_t {
                input_bytes: input_bytes - 1,
                ..options
            },
            TP_STATUS_INPUT_TOO_LARGE,
        ),
        (
            tp_options_t {
                storage_bytes: 0,
                ..options
            },
            TP_STATUS_STORAGE_CAPACITY,
        ),
        (
            tp_options_t {
                output_bytes: 1,
                ..options
            },
            TP_STATUS_OUTPUT_CAPACITY,
        ),
    ] {
        assert_eq!(
            inspect(EDITION, None, at, units.len() * 2, &request, &caps),
            (expected, ptr::null_mut())
        );
    }
    let absent = "u99.0.0-e99.0-cldr99-r1";
    assert_eq!(
        inspect(
            absent,
            Some(TP_ENCODING_UTF8),
            ptr::null(),
            0,
            &request,
            &options
        ),
        (TP_STATUS_UNSUPPORTED, ptr::null_mut())
    );
    assert_eq!(
        inspect(
            EDITION,
            Some(TP_ENCODING_UTF16_NATIVE),
            ptr::null(),
            0,
            &request,
            &options
        ),
        (TP_STATUS_UNSUPPORTED, ptr::null_mut())
    );
    // A rule this build does not know, a list beside every rule, and a list with no bytes.
    let unknown = b"controls@1,no-such-rule@1";
    let listed = |rules: &[u8], every_rule| tp_inspection_request_t {
        rules: rules.as_ptr(),
        rules_len: rules.len(),
        every_rule,
        ..request
    };
    for (rules, expected) in [
        (listed(unknown, 0), TP_STATUS_UNSUPPORTED),
        (listed(b"controls@1", 1), TP_STATUS_INVALID_ARGUMENT),
        (
            tp_inspection_request_t {
                rules: ptr::null(),
                rules_len: 3,
                ..request
            },
            TP_STATUS_INVALID_ARGUMENT,
        ),
    ] {
        assert_eq!(
            inspect(EDITION, None, at, units.len() * 2, &rules, &options),
            (expected, ptr::null_mut())
        );
    }
    let mut out: *mut TpInspection = ptr::dangling_mut();
    // SAFETY: Null arguments are rejected before any read or write through them.
    unsafe {
        assert_eq!(
            tp_inspect_utf16(
                EDITION.as_ptr(),
                EDITION.len(),
                ptr::null(),
                0,
                ptr::null(),
                &raw const options,
                &raw mut out
            ),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert!(out.is_null());
        assert_eq!(
            tp_inspect_utf16(
                EDITION.as_ptr(),
                EDITION.len(),
                ptr::null(),
                0,
                &raw const request,
                ptr::null(),
                &raw mut out
            ),
            TP_STATUS_INVALID_ARGUMENT
        );
        assert_eq!(
            tp_inspect_utf16(
                EDITION.as_ptr(),
                EDITION.len(),
                ptr::null(),
                0,
                &raw const request,
                &raw const options,
                ptr::null_mut()
            ),
            TP_STATUS_INVALID_ARGUMENT
        );
    }
}

/// An inspection runs only the rules it lists, and the packs only when asked.
#[test]
fn inspection_counts_only_the_rules_and_packs_it_asks_for() {
    // A right-to-left override, a zero width space and a Cyrillic letter.
    let text = "a\u{202E}b\u{200B}c\u{0430}";
    let rules = b"bidi-controls@1,cr@1";
    let selected = tp_inspection_request_t {
        rules: rules.as_ptr(),
        rules_len: rules.len(),
        occurrences: 8,
        occurrences_per_feature: 8,
        ..tp_inspection_request_t::default()
    };
    let [(outcome, json), (_, from_bytes)] = inspect_both(text, &selected);
    assert_eq!(outcome, TP_INSPECTION_COMPLETE);
    assert!(
        json.contains("{\"count\":1,\"feature\":\"rule/bidi-controls@1\"}"),
        "{json}"
    );
    assert!(!json.contains("rule/invisibles@1"), "{json}");
    assert!(!json.contains("repertoire/"), "{json}");
    assert!(
        json.contains("\"occurrences\":{\"items\":[{\"feature\":\"rule/bidi-controls@1\""),
        "{json}"
    );
    assert!(!from_bytes.contains("repertoire/"), "{from_bytes}");
    let packs = tp_inspection_request_t {
        packs: 1,
        ..selected
    };
    let [(_, json), _] = inspect_both(text, &packs);
    assert!(
        json.contains("\"feature\":\"repertoire/latin-text@1\""),
        "{json}"
    );
    assert!(!json.contains("rule/invisibles@1"), "{json}");
}

/// `tp_editions_json` lists exactly the editions a policy can name: a builder starts under each
/// listed edition, and each inspects.
#[test]
fn every_listed_edition_builds_a_policy_and_inspects() {
    let options = options_for(64);
    let json = read_sized_json(|buf, cap, len| unsafe {
        // SAFETY: Buffer pointers come from `read_sized_json`.
        tp_editions_json(buf, cap, len)
    })
    .unwrap_or_default();
    let editions = parse_json(&json).ok();
    let listed = editions
        .as_ref()
        .and_then(JcsValue::as_array)
        .unwrap_or_default();
    assert!(!listed.is_empty());
    for edition in listed {
        let id = edition
            .as_object()
            .and_then(|object| object.get("id"))
            .and_then(JcsValue::as_str)
            .unwrap_or_default();
        let (status, policy) = build_in(id, &[Set::Preset("prose@1"), Set::Any]);
        assert_eq!(status, TP_STATUS_OK, "{id} is listed but builds no policy");
        // SAFETY: The handle came from `build_in` and is freed once.
        unsafe { tp_policy_free(policy) };
        let (status, inspection) = inspect(
            id,
            Some(TP_ENCODING_UTF8),
            b"a".as_ptr(),
            1,
            &DETAILED,
            &options,
        );
        assert_eq!(status, TP_STATUS_OK, "{id} does not inspect");
        // SAFETY: Freed once.
        unsafe { tp_inspection_free(inspection) };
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

/// The statuses of admitting and inspecting `len` bytes at `input` (as `len / 2` native units for
/// `None`) within `options`, and whether each made a handle.
fn both_statuses(
    policy: *const TpPolicy,
    encoding: Option<TpEncoding>,
    input: *const u8,
    len: usize,
    options: &tp_options_t,
) -> [(TpStatus, bool); 2] {
    let mut admission: *mut TpAdmission = ptr::dangling_mut();
    // SAFETY: The caller passes `len` bytes at `input` that stay mapped for the call.
    let admitted = unsafe {
        match encoding {
            Some(encoding) => {
                tp_admit_bytes(policy, encoding, input, len, options, 0, &raw mut admission)
            }
            None => tp_admit_utf16(
                policy,
                input.cast(),
                len / 2,
                options,
                0,
                &raw mut admission,
            ),
        }
    };
    let (inspected, inspection) = inspect(EDITION, encoding, input, len, &DETAILED, options);
    let made = [!admission.is_null(), !inspection.is_null()];
    // SAFETY: Each is null or a handle this call made.
    unsafe {
        tp_admission_free(admission);
        tp_inspection_free(inspection);
    }
    [(admitted, made[0]), (inspected, made[1])]
}

/// An input one byte longer than its cap is neither admitted nor inspected, however it starts;
/// at the cap it is.
#[test]
fn an_input_over_its_cap_is_not_read_and_one_at_its_cap_is() {
    let policy = build(PROSE_STRIP);
    let options = options_for(64);
    let over = tp_options_t {
        input_bytes: 63,
        ..options
    };
    for encoding in ENCODINGS {
        for input in sixty_four_bytes(encoding) {
            let at = input.0.as_ptr();
            assert_eq!(
                both_statuses(policy, encoding, at, 64, &over),
                [(TP_STATUS_INPUT_TOO_LARGE, false); 2],
                "{encoding:?}"
            );
            assert_eq!(
                both_statuses(policy, encoding, at, 64, &options),
                [(TP_STATUS_OK, true); 2],
                "{encoding:?}"
            );
        }
    }
    // SAFETY: Built above and freed once.
    unsafe { tp_policy_free(policy) };
}

#[cfg(target_os = "linux")]
mod sys {
    use std::ffi::{c_int, c_void};
    unsafe extern "C" {
        pub fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: c_int,
            flags: c_int,
            fd: c_int,
            offset: i64,
        ) -> *mut c_void;
        pub fn munmap(addr: *mut c_void, len: usize) -> c_int;
    }
    pub const PROT_NONE: c_int = 0;
    pub const MAP_PRIVATE: c_int = 0x02;
    pub const MAP_ANONYMOUS: c_int = 0x20;
    pub const MAP_NORESERVE: c_int = 0x4000;
}

/// Address space that faults when any byte of it is touched, and reserves no memory.
#[cfg(target_os = "linux")]
struct Unreadable {
    start: *mut std::ffi::c_void,
    len: usize,
}

#[cfg(target_os = "linux")]
impl Unreadable {
    fn new(len: usize) -> Self {
        // SAFETY: An anonymous private mapping with no access; checked for failure below.
        let start = unsafe {
            sys::mmap(
                ptr::null_mut(),
                len,
                sys::PROT_NONE,
                sys::MAP_PRIVATE | sys::MAP_ANONYMOUS | sys::MAP_NORESERVE,
                -1,
                0,
            )
        };
        assert_ne!(start as isize, -1, "mmap failed");
        Self { start, len }
    }

    fn as_ptr(&self) -> *const u8 {
        self.start.cast::<u8>().cast_const()
    }
}

#[cfg(target_os = "linux")]
impl Drop for Unreadable {
    fn drop(&mut self) {
        // SAFETY: Mapped in `new` and unmapped once.
        assert_eq!(unsafe { sys::munmap(self.start, self.len) }, 0);
    }
}

/// The input cap is checked before the input is read: an input over its cap may lie on pages
/// that fault when touched.
#[cfg(target_os = "linux")]
#[test]
fn an_input_over_its_cap_is_refused_before_any_byte_of_it_is_read() {
    const LEN: usize = 1 << 16;
    let pages = Unreadable::new(LEN);
    let policy = build(PROSE_STRIP);
    let options = options_for(LEN as u64 - 1);
    for encoding in ENCODINGS {
        assert_eq!(
            both_statuses(policy, encoding, pages.as_ptr(), LEN, &options),
            [(TP_STATUS_INPUT_TOO_LARGE, false); 2],
            "{encoding:?}"
        );
    }
    // SAFETY: Built above and freed once.
    unsafe { tp_policy_free(policy) };
}

/// Input and output caps above 4294967295 count as 4294967295.
const CAP_CEILING: u64 = 4_294_967_295;

#[test]
fn default_caps_stop_at_the_most_the_library_addresses() {
    for (maximum, input, output) in [
        (u64::MAX, CAP_CEILING, CAP_CEILING),
        (CAP_CEILING + 1, CAP_CEILING, CAP_CEILING),
        (CAP_CEILING, CAP_CEILING, CAP_CEILING),
        (1 << 30, 1 << 30, CAP_CEILING),
        ((1 << 30) - 1, (1 << 30) - 1, 4 * ((1 << 30) - 1)),
        (0, 0, 0),
    ] {
        let options = options_for(maximum);
        assert_eq!(
            (
                options.input_bytes,
                options.output_bytes,
                options.storage_bytes
            ),
            (input, output, 72 * input + 65_536),
            "{maximum}"
        );
    }
}

/// An input longer than 4294967295 bytes is refused before it is read, whatever its cap. The
/// input lies on 4 GiB of address space that reserves no memory.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn an_input_over_the_ceiling_is_refused_unread_whatever_the_cap() {
    let len = usize::try_from(CAP_CEILING + 1).unwrap_or(usize::MAX);
    let pages = Unreadable::new(len);
    let policy = build(PROSE_STRIP);
    let unlimited = tp_options_t {
        input_bytes: u64::MAX,
        output_bytes: u64::MAX,
        storage_bytes: u64::MAX,
        ..tp_options_t::default()
    };
    for encoding in ENCODINGS {
        assert_eq!(
            both_statuses(policy, encoding, pages.as_ptr(), len, &unlimited),
            [(TP_STATUS_INPUT_TOO_LARGE, false); 2],
            "{encoding:?}"
        );
    }
    // SAFETY: Built above and freed once.
    unsafe { tp_policy_free(policy) };
}

/// Inspect `len` bytes at `input` with the request at `request`, which may be only partly
/// readable: the status and whether it made a handle.
fn inspect_raw(
    encoding: Option<TpEncoding>,
    input: &[u8],
    request: *const tp_inspection_request_t,
) -> (TpStatus, bool) {
    let options = options_for(64);
    let mut inspection: *mut TpInspection = ptr::dangling_mut();
    let units: Vec<u16> = input.iter().map(|&byte| u16::from(byte)).collect();
    // SAFETY: `input`, `units` and `options` outlive the call; the library reads `request` only
    // as far as its version says.
    let status = unsafe {
        match encoding {
            Some(encoding) => tp_inspect_bytes(
                EDITION.as_ptr(),
                EDITION.len(),
                encoding,
                input.as_ptr(),
                input.len(),
                request,
                &raw const options,
                &raw mut inspection,
            ),
            None => tp_inspect_utf16(
                EDITION.as_ptr(),
                EDITION.len(),
                units.as_ptr(),
                units.len(),
                request,
                &raw const options,
                &raw mut inspection,
            ),
        }
    };
    let made = !inspection.is_null();
    // SAFETY: Null or a handle this call made.
    unsafe { tp_inspection_free(inspection) };
    (status, made)
}

/// The tier's request is read and inspects; a null or misaligned one is refused.
#[test]
fn a_null_or_misaligned_request_is_refused() {
    let request = tp_inspection_request_t::default();
    assert_eq!(
        inspect_raw(Some(TP_ENCODING_UTF8), b"ab", &raw const request),
        (TP_STATUS_OK, true)
    );
    let mut buffer = [0u64; 6];
    let misaligned = buffer.as_mut_ptr().cast::<u8>().wrapping_add(1);
    // SAFETY: `misaligned` points into `buffer` with room for a request after it.
    unsafe {
        misaligned
            .cast::<tp_inspection_request_t>()
            .write_unaligned(request);
    }
    for at in [misaligned.cast_const().cast(), ptr::null()] {
        assert_eq!(
            inspect_raw(Some(TP_ENCODING_UTF8), b"ab", at),
            (TP_STATUS_INVALID_ARGUMENT, false)
        );
    }
}

/// `(scalar, category, White_Space, the codes of its script_set entry)` of each kept scalar, and
/// the table's total and truncation.
type ScalarRow = (u64, String, bool, Option<Vec<String>>);

fn scalar_table(json: &str) -> (Vec<ScalarRow>, Option<u64>, Option<bool>) {
    let parsed = parse_json(json).ok();
    let object = parsed.as_ref().and_then(JcsValue::as_object);
    let scripts = object
        .and_then(|o| o.get("scripts"))
        .and_then(JcsValue::as_array)
        .unwrap_or_default();
    let codes = |index: u64| {
        let entry = usize::try_from(index).ok().and_then(|i| scripts.get(i));
        let listed = entry
            .and_then(JcsValue::as_object)
            .and_then(|o| o.get("scripts"))
            .and_then(JcsValue::as_array)
            .unwrap_or_default();
        listed
            .iter()
            .filter_map(|script| script.as_object()?.get("code")?.as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let table = object
        .and_then(|o| o.get("scalars"))
        .and_then(JcsValue::as_object);
    let rows = table
        .and_then(|t| t.get("items"))
        .and_then(JcsValue::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| {
            let item = item.as_object()?;
            let script_set = match item.get("script_set")? {
                JcsValue::Null => None,
                index => Some(codes(index.as_u64()?)),
            };
            let white_space = matches!(item.get("white_space")?, JcsValue::Bool(true));
            Some((
                item.get("scalar")?.as_u64()?,
                item.get("category")?.as_str()?.to_owned(),
                white_space,
                script_set,
            ))
        })
        .collect();
    let truncated = table
        .and_then(|t| t.get("truncated"))
        .and_then(|value| match value {
            JcsValue::Bool(flag) => Some(*flag),
            _ => None,
        });
    (
        rows,
        table
            .and_then(|t| t.get("total"))
            .and_then(JcsValue::as_u64),
        truncated,
    )
}

#[test]
fn inspection_keeps_the_lowest_distinct_scalars_with_their_facts() {
    // Two Latin a's, a digit, a space, VARIATION SELECTOR-1 (Inherited and nothing else), ROMAN
    // NUMERAL EIGHT (Latin, Nl), SUPERSCRIPT TWO (Common, No), an unassigned scalar, the Arabic
    // comma (Common, with seven Script_Extensions), a Thai letter and the combining acute accent
    // (Inherited, with eight Script_Extensions).
    let text = "aa1 \u{FE00}\u{2167}\u{B2}\u{378}\u{60C}\u{E01}\u{301}";
    let codes = |list: &[&str]| Some(list.iter().map(|&code| code.to_owned()).collect());
    let row = |scalar, category: &str, white_space, scripts| {
        (scalar, category.to_owned(), white_space, scripts)
    };
    let all = vec![
        row(0x20, "Zs", true, None),
        row(0x31, "Nd", false, None),
        row(0x61, "Ll", false, codes(&["Latn"])),
        row(0xB2, "No", false, None),
        row(
            0x301,
            "Mn",
            false,
            codes(&[
                "Cher", "Cyrl", "Grek", "Latn", "Osge", "Sunu", "Tale", "Todr",
            ]),
        ),
        row(0x378, "Cn", false, None),
        row(
            0x60C,
            "Po",
            false,
            codes(&["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"]),
        ),
        row(0xE01, "Lo", false, codes(&["Thai"])),
        row(0x2167, "Nl", false, codes(&["Latn"])),
        row(0xFE00, "Mn", false, None),
    ];
    let kept = |scalars| tp_inspection_request_t {
        scalars,
        ..tp_inspection_request_t::default()
    };
    let [(_, units), (_, bytes)] = inspect_both(text, &kept(64));
    assert_eq!(
        scalar_table(&units),
        (all.clone(), Some(10), Some(false)),
        "{units}"
    );
    assert_eq!(scalar_table(&bytes), scalar_table(&units));
    assert_eq!(
        scalar_table(&inspect_both(text, &kept(10))[0].1),
        scalar_table(&units)
    );
    // Fewer kept: the lowest, the exact total, truncated, and the same counts.
    let [(_, four), _] = inspect_both(text, &kept(4));
    assert_eq!(
        scalar_table(&four),
        (
            all.get(..4).unwrap_or_default().to_vec(),
            Some(10),
            Some(true)
        )
    );
    let without = |json: &str| {
        json.split("\"scalars\":{\"items\"")
            .next()
            .map(str::to_owned)
    };
    assert_eq!(without(&four), without(&units));
    // No table unless asked for, and an empty text has an empty one.
    let [(_, none), _] = inspect_both(text, &kept(0));
    assert!(none.contains("\"scalars\":null"), "{none}");
    let [(_, empty), _] = inspect_both("", &kept(4));
    assert!(
        empty.contains("\"scalars\":{\"items\":[],\"total\":0,\"truncated\":false}"),
        "{empty}"
    );
}

/// The C type spellings of the header in Rust: `const uint8_t **` is `*mut *const u8`.
fn rust_spelling(c_type: &str, aliases: &[(String, String)]) -> String {
    let depth = c_type.matches('*').count();
    let words: Vec<String> = c_type
        .replace('*', " ")
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let constant = words.first().is_some_and(|word| word == "const");
    let base = words
        .iter()
        .rfind(|word| *word != "const")
        .cloned()
        .unwrap_or_default();
    let base = aliases
        .iter()
        .find(|(alias, _)| *alias == base)
        .map_or(base.clone(), |(_, target)| target.clone());
    let mut spelled = match base.as_str() {
        "uint8_t" => "u8".to_owned(),
        "uint16_t" => "u16".to_owned(),
        "uint32_t" => "u32".to_owned(),
        "uint64_t" => "u64".to_owned(),
        "size_t" => "usize".to_owned(),
        "char" => "c_char".to_owned(),
        "void" if depth > 0 => "c_void".to_owned(),
        "void" => "()".to_owned(),
        _ => base,
    };
    for level in 0..depth {
        let pointer = if level == 0 && constant {
            "*const"
        } else {
            "*mut"
        };
        spelled = format!("{pointer} {spelled}");
    }
    spelled
}

/// A function, or a struct's members: the name and each `(name, Rust type)`, with a function's
/// return type.
type Declared = (String, Vec<(String, String)>, String);

/// The header's statements without comments or preprocessor lines, split at top-level `;`.
fn header_statements(header: &str) -> Vec<String> {
    // The WebAssembly allocator, which the header declares for WebAssembly alone, is no native
    // export: drop its block.
    let header = match header.split_once("#if defined(__wasm__)\n") {
        Some((before, after)) => {
            let tail = after.split_once("#endif\n").map_or("", |(_, tail)| tail);
            format!("{before}{tail}")
        }
        None => header.to_owned(),
    };
    // An inline helper, such as `tp_abi_compatible`, is not an export: drop it through the `}`
    // that ends its body.
    let mut kept = String::new();
    let mut rest = header.as_str();
    while let Some((before, after)) = rest.split_once("static inline ") {
        kept.push_str(before);
        rest = after.split_once("\n}\n").map_or("", |(_, tail)| tail);
    }
    kept.push_str(rest);
    let mut code = String::new();
    let mut rest = kept.as_str();
    while let Some((before, after)) = rest.split_once("/*") {
        code.push_str(before);
        rest = after.split_once("*/").map_or("", |(_, tail)| tail);
    }
    code.push_str(rest);
    let code: Vec<&str> = code
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#') && *line != "extern \"C\" {" && *line != "}")
        .collect();
    let mut statements = Vec::new();
    let (mut current, mut depth) = (String::new(), 0usize);
    for ch in code.join(" ").chars() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                statements.push(current.split_whitespace().collect::<Vec<_>>().join(" "));
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(ch);
    }
    statements
}

/// `const uint8_t *str_ptr` as `("str_ptr", "*const u8")`.
fn c_member(declaration: &str, aliases: &[(String, String)]) -> (String, String) {
    let split = declaration.rfind([' ', '*']).map_or(0, |at| at + 1);
    let (c_type, name) = (
        declaration.get(..split).unwrap_or_default(),
        declaration.get(split..).unwrap_or_default(),
    );
    (name.to_owned(), rust_spelling(c_type, aliases))
}

/// `tp_status_t (*name)(const TpAdmission *admission, size_t *out_count)`, a function-pointer
/// member of the experimental table, as `(name, [Rust parameter types], Rust return type)`.
fn c_table_member(declaration: &str, aliases: &[(String, String)]) -> Option<Declared> {
    let (ret, rest) = declaration.split_once("(*")?;
    let (name, params) = rest.split_once(")(")?;
    let params = params
        .strip_suffix(')')?
        .split(',')
        .map(str::trim)
        .filter(|param| !param.is_empty() && *param != "void")
        .map(|param| (String::new(), c_member(param, aliases).1))
        .collect();
    Some((
        name.trim().to_owned(),
        params,
        rust_spelling(ret.trim(), aliases),
    ))
}

/// What the header declares: its `uint32_t` aliases, structs (with the experimental table's
/// function pointers as functions) and functions.
fn header_declarations() -> (Vec<(String, String)>, Vec<Declared>, Vec<Declared>) {
    let statements = header_statements(include_str!("../include/text_policy.h"));
    let mut aliases = Vec::new();
    for statement in &statements {
        if let Some(rest) = statement.strip_prefix("typedef uint32_t ") {
            aliases.push((rest.to_owned(), "uint32_t".to_owned()));
        }
    }
    let (mut structs, mut functions) = (Vec::new(), Vec::new());
    for statement in &statements {
        if let Some(rest) = statement.strip_prefix("typedef struct ") {
            if let Some((name, body)) = rest.split_once('{') {
                let members = body.rsplit_once('}').map_or("", |(members, _)| members);
                let members: Vec<&str> = members
                    .split(';')
                    .map(str::trim)
                    .filter(|member| !member.is_empty())
                    .collect();
                if members.iter().any(|member| member.contains("(*")) {
                    // The table: each member is a function, spelled as its Rust field type.
                    let entries = members
                        .iter()
                        .map(|member| {
                            let (name, params, ret) =
                                c_table_member(member, &aliases).unwrap_or_default();
                            let params: Vec<String> =
                                params.into_iter().map(|(_, ty)| ty).collect();
                            (name, format!("fn({}) -> {ret}", params.join(", ")))
                        })
                        .collect();
                    structs.push((name.trim().to_owned(), entries, String::new()));
                    continue;
                }
                let members = members
                    .into_iter()
                    .map(|member| c_member(member, &aliases))
                    .collect();
                structs.push((name.trim().to_owned(), members, String::new()));
            }
        } else if let Some((head, params)) = statement.split_once('(') {
            let (name, ret) = c_member(head, &aliases);
            let params = params.trim_end_matches(')');
            let params = params
                .split(',')
                .map(str::trim)
                .filter(|param| !param.is_empty() && *param != "void")
                .map(|param| c_member(param, &aliases))
                .collect();
            functions.push((name, params, ret));
        }
    }
    (aliases, structs, functions)
}

/// `name: *const u8` as `("name", "*const u8")`, with `u32` aliases resolved.
fn rust_member(declaration: &str, aliases: &[(String, String)]) -> (String, String) {
    let (name, rust_type) = declaration.split_once(':').unwrap_or((declaration, ""));
    let words: Vec<&str> = rust_type.split_whitespace().collect();
    let resolved: Vec<&str> = words
        .iter()
        .map(|word| {
            aliases
                .iter()
                .find(|(alias, _)| alias == word)
                .map_or(*word, |(_, target)| target.as_str())
        })
        .collect();
    (
        name.trim().trim_start_matches("pub ").to_owned(),
        resolved.join(" "),
    )
}

/// What the Rust source exports: its `#[repr(C)]` structs and `extern "C"` functions.
fn rust_declarations() -> (Vec<Declared>, Vec<Declared>) {
    let source = include_str!("../src/lib.rs");
    let aliases: Vec<(String, String)> = source
        .lines()
        .filter_map(|line| {
            let (alias, target) = line.strip_prefix("pub type ")?.split_once(" = ")?;
            Some((alias.to_owned(), target.trim_end_matches(';').to_owned()))
        })
        .collect();
    let structs = source
        .split("#[repr(C)]")
        .skip(1)
        .filter_map(|rest| {
            let (_, rest) = rest.split_once("pub struct ")?;
            let (name, rest) = rest.split_once('{')?;
            let (body, _) = rest.split_once("\n}")?;
            if body.contains("extern \"C\" fn(") {
                // The table: `pub name: unsafe extern "C" fn(T, U) -> R,` for each member.
                let members = body
                    .split("pub ")
                    .skip(1)
                    .map(|member| {
                        let (field, ty) = member.split_once(':').unwrap_or_default();
                        let ty = ty.split_whitespace().collect::<Vec<_>>().join(" ");
                        let ty = ty.trim_end_matches(',').replace(", )", ")");
                        let (params, ret) = ty
                            .strip_prefix("unsafe extern \"C\" fn(")
                            .and_then(|ty| ty.split_once(')'))
                            .unwrap_or_default();
                        let params: Vec<String> = params
                            .split(',')
                            .map(str::trim)
                            .filter(|param| !param.is_empty())
                            .map(|param| rust_member(&format!(":{param}"), &aliases).1)
                            .collect();
                        let ret = ret
                            .trim()
                            .strip_prefix("->")
                            .map_or("()".to_owned(), |ret| {
                                rust_member(&format!(":{ret}"), &aliases).1
                            });
                        (
                            field.trim().to_owned(),
                            format!("fn({}) -> {ret}", params.join(", ")),
                        )
                    })
                    .collect();
                return Some((name.trim().to_owned(), members, String::new()));
            }
            let members = body
                .split(',')
                .map(str::trim)
                .filter(|member| !member.is_empty())
                .map(|member| rust_member(member, &aliases))
                .collect();
            Some((name.trim().to_owned(), members, String::new()))
        })
        .collect();
    // Only the stable exports: an experimental function is a table member, which the table's
    // struct compares.
    let functions = source
        .split("#[unsafe(no_mangle)]\npub ")
        .skip(1)
        .filter_map(|rest| {
            let (_, rest) = rest.split_once("extern \"C\" fn ")?;
            let (name, rest) = rest.split_once('(')?;
            let (params, rest) = rest.split_once(')')?;
            let (ret, _) = rest.split_once('{')?;
            let ret = ret
                .trim()
                .strip_prefix("->")
                .map_or("()".to_owned(), |ret| {
                    rust_member(&format!(":{ret}"), &aliases).1
                });
            let params = params
                .split(',')
                .map(str::trim)
                .filter(|param| !param.is_empty())
                .map(|param| rust_member(param, &aliases))
                .collect();
            Some((name.to_owned(), params, ret))
        })
        .collect();
    (structs, functions)
}

/// The published header declares exactly what the library exports: every constant with its
/// value, every struct member in order with its type, and every function with its parameters.
#[test]
fn the_header_declares_what_the_library_exports() {
    let header = include_str!("../include/text_policy.h");
    let number = |value: &str| match value.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    };
    let mut defined: Vec<(String, u64)> = header
        .lines()
        .filter_map(|line| {
            let (name, value) = line.strip_prefix("#define ")?.split_once(' ')?;
            let value = value.trim().strip_prefix("UINT32_C(")?.strip_suffix(')')?;
            Some((name.to_owned(), number(value)?))
        })
        .collect();
    // Every object-like `TP_` macro is a constant, but for the struct initializers and
    // `TP_ABI_VERSION`, which packs the major and minor versions; `TP_STR(s)` is the one
    // function-like macro.
    assert!(
        header.contains(
            "#define TP_ABI_VERSION ((TP_ABI_VERSION_MAJOR << 16) | TP_ABI_VERSION_MINOR)"
        )
    );
    let defines = header
        .lines()
        .filter(|line| {
            line.starts_with("#define TP_")
                && !line.starts_with("#define TP_STR(")
                && !line.starts_with("#define TP_ABI_VERSION ")
                && !line
                    .split_whitespace()
                    .nth(1)
                    .is_some_and(|name| name.ends_with("_INIT"))
        })
        .count();
    // Each growable struct has its initializer, which sets its size.
    for name in [
        "options",
        "policy_error",
        "violation",
        "diagnostic",
        "refusal_info",
    ] {
        let init = format!(
            "#define TP_{}_INIT {{sizeof(tp_{name}_t), ",
            name.to_ascii_uppercase()
        );
        assert!(header.contains(&init), "{init}");
    }
    assert_eq!(
        defined.len(),
        defines,
        "a TP_ constant not spelled UINT32_C(N)"
    );
    let source = include_str!("../src/lib.rs");
    let mut exported: Vec<(String, u64)> = source
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.strip_prefix("pub const ")?.split_once(':')?;
            let value = rest.split_once('=')?.1.trim().strip_suffix(';')?;
            Some((name.to_owned(), value.parse().ok()?))
        })
        .collect();
    assert_eq!(
        exported.len() + 1,
        source
            .lines()
            .filter(|line| line.starts_with("pub const TP_"))
            .count(),
        "every Rust constant but TP_ABI_VERSION is a literal"
    );
    defined.sort();
    exported.sort();
    assert_eq!(defined, exported);
    assert!(defined.contains(&(
        "TP_ABI_VERSION_MINOR".to_owned(),
        u64::from(TP_ABI_VERSION_MINOR)
    )));

    let (aliases, mut c_structs, mut c_functions) = header_declarations();
    assert!(aliases.iter().any(|(alias, _)| alias == "tp_status_t"));
    let (mut rust_structs, mut rust_functions) = rust_declarations();
    c_structs.sort();
    rust_structs.sort();
    c_functions.sort();
    rust_functions.sort();
    assert_eq!(c_structs, rust_structs);
    assert_eq!(c_functions, rust_functions);
    // Every export was read, and a signature with a double pointer reads as Rust spells it.
    assert_eq!(
        c_functions.len(),
        source.matches("#[unsafe(no_mangle)]").count()
    );
    // The WebAssembly allocator is declared for WebAssembly alone, and exported there alone.
    let (_, wasm) = header
        .split_once("#if defined(__wasm__)\n")
        .unwrap_or_default();
    let (wasm, _) = wasm.split_once("#endif\n").unwrap_or_default();
    for name in ["tp_wasm_alloc", "tp_wasm_dealloc"] {
        assert!(wasm.contains(&format!(" *{name}(")) || wasm.contains(&format!(" {name}(")));
        assert!(source.contains(&format!(
            "#[cfg_attr(target_arch = \"wasm32\", unsafe(export_name = \"{name}\"))]"
        )));
    }
    // Every experimental function is a table member under its name without `tp_`, and nothing
    // else is: on a native target none is exported.
    let table = c_structs
        .iter()
        .find(|(name, _, _)| name == "tp_experimental_v7_t")
        .map(|(_, members, _)| members.clone())
        .unwrap_or_default();
    let experimental = source
        .matches("#[cfg_attr(target_arch = \"wasm32\", unsafe(no_mangle))]")
        .count();
    assert_eq!(table.len(), experimental);
    assert_eq!(table.len(), 31);
    for (member, _) in &table {
        assert!(
            source.contains(&format!("    {member}: tp_{member},")),
            "{member} is the table's tp_{member}"
        );
    }
    let borrowed = |name: &str, first: &str| {
        let param = |name: &str, rust_type: &str| (name.to_owned(), rust_type.to_owned());
        (
            name.to_owned(),
            vec![
                param(first, "*const TpPolicy"),
                param("out_ptr", "*mut *const u8"),
                param("out_len", "*mut usize"),
            ],
            "u32".to_owned(),
        )
    };
    assert!(c_functions.contains(&borrowed("tp_policy_string", "policy")));
    assert_eq!(c_structs.len(), source.matches("#[repr(C)]\n").count());

    // The tier's request: four counts and three flags padded to 24 bytes, then the rule list.
    assert_eq!(std::mem::offset_of!(tp_inspection_request_t, rules), 24);
    assert_eq!(
        std::mem::size_of::<tp_inspection_request_t>(),
        24 + 2 * std::mem::size_of::<usize>()
    );
}

/// Review `bytes` in `encoding`, or as native units for `None`: the status and the handle.
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
fn review_raw(
    encoding: Option<TpEncoding>,
    bytes: &[u8],
    medium: TpMedium,
    shown: u32,
    options: &tp_options_t,
) -> (TpStatus, *mut TpReview) {
    let mut review: *mut TpReview = ptr::dangling_mut();
    // SAFETY: `bytes` stays mapped for the call; a UTF-16 run is built from aligned units below.
    let status = unsafe {
        match encoding {
            Some(encoding) => tp_review_bytes(
                EDITION.as_ptr(),
                EDITION.len(),
                encoding,
                bytes.as_ptr(),
                bytes.len(),
                medium,
                shown,
                options,
                &raw mut review,
            ),
            None => {
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
                    .collect();
                tp_review_utf16(
                    EDITION.as_ptr(),
                    EDITION.len(),
                    units.as_ptr(),
                    units.len(),
                    medium,
                    shown,
                    options,
                    &raw mut review,
                )
            }
        }
    };
    (status, review)
}

/// The review's outcome and parsed JSON; the handle is freed.
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
fn review_result(review: *mut TpReview) -> (TpReviewOutcome, JcsValue) {
    // SAFETY: `review` is live until freed below.
    let outcome = unsafe { tp_review_outcome(review) };
    let json = read_sized_json(|b, c, l| {
        // SAFETY: `review` is live; the buffer arguments follow the probe protocol.
        unsafe { tp_review_json(review, b, c, l) }
    })
    .unwrap_or_else(|e| e);
    // SAFETY: Freed once.
    unsafe { tp_review_free(review) };
    (
        outcome,
        parse_json(&json).unwrap_or_else(|_| panic!("{json}")),
    )
}

#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
fn member<'v>(value: &'v JcsValue, key: &str) -> &'v JcsValue {
    value
        .as_object()
        .and_then(|object| object.get(key))
        .unwrap_or_else(|| panic!("no {key}"))
}

/// `tp_review_*` gives the review@1 JSON the command and the debugger read: the same document in
/// both input forms, locations in the input's units, the medium deciding a leading U+FEFF, and
/// no handle for a review that could not finish.
#[test]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
fn review_gives_the_review_document_and_never_an_unfinished_clear() {
    let options = options_for(4096);
    let text = "a\u{202E}b";
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_ne_bytes).collect();
    let (status, review) = review_raw(
        Some(TP_ENCODING_UTF8),
        text.as_bytes(),
        TP_MEDIUM_STRING,
        64,
        &options,
    );
    assert_eq!(status, TP_STATUS_OK);
    let (outcome, utf8) = review_result(review);
    assert_eq!(outcome, TP_REVIEW_ATTENTION);
    assert_eq!(member(&utf8, "classification").as_str(), Some("review@1"));
    assert_eq!(
        member(&utf8, "format").as_str(),
        Some(library_format().as_str())
    );
    assert_eq!(member(&utf8, "outcome").as_str(), Some("attention"));
    let first = &member(member(&utf8, "locations"), "items")
        .as_array()
        .unwrap()[0];
    assert_eq!(member(first, "reason").as_str(), Some("direction-override"));
    assert_eq!(
        member(first, "span").as_array().unwrap()[0].as_u64(),
        Some(1)
    );
    assert_eq!(
        member(first, "span").as_array().unwrap()[1].as_u64(),
        Some(4)
    );
    let (status, review) = review_raw(None, &units, TP_MEDIUM_STRING, 64, &options);
    assert_eq!(status, TP_STATUS_OK);
    let (_, utf16) = review_result(review);
    let first = &member(member(&utf16, "locations"), "items")
        .as_array()
        .unwrap()[0];
    assert_eq!(
        member(first, "span").as_array().unwrap()[1].as_u64(),
        Some(2)
    );

    let bom = "\u{FEFF}# title\n".as_bytes();
    let (_, file) = review_raw(Some(TP_ENCODING_UTF8), bom, TP_MEDIUM_FILE, 64, &options);
    assert_eq!(review_result(file).0, TP_REVIEW_CLEAR);
    let (_, copied) = review_raw(Some(TP_ENCODING_UTF8), bom, TP_MEDIUM_STRING, 64, &options);
    assert_eq!(review_result(copied).0, TP_REVIEW_ATTENTION);

    let lone_surrogate: Vec<u8> = [0x61u16, 0xD800]
        .into_iter()
        .flat_map(u16::to_ne_bytes)
        .collect();
    for (encoding, bytes, error, ingress_enc, ingress_unit, span) in [
        (
            Some(TP_ENCODING_UTF8),
            b"a\xFF".as_slice(),
            "invalid_utf8",
            "utf-8",
            "bytes",
            [1u64, 2],
        ),
        (
            Some(TP_ENCODING_UTF16_LE),
            [b'a', 0x00, 0x00, 0xD8].as_slice(),
            "unpaired_high_surrogate",
            "utf-16le",
            "bytes",
            [2, 4],
        ),
        (
            None,
            lone_surrogate.as_slice(),
            "unpaired_high_surrogate",
            "utf-16",
            "utf16_units",
            [1, 2],
        ),
    ] {
        let (status, invalid) = review_raw(encoding, bytes, TP_MEDIUM_FILE, 64, &options);
        assert_eq!(status, TP_STATUS_OK);
        let (outcome, json) = review_result(invalid);
        assert_eq!(outcome, TP_REVIEW_INVALID_ENCODING);
        assert_eq!(member(&json, "outcome").as_str(), Some("invalid"));
        assert_eq!(member(&json, "error").as_str(), Some(error));
        let ingress = member(&json, "ingress");
        assert_eq!(member(ingress, "encoding").as_str(), Some(ingress_enc));
        assert_eq!(member(ingress, "offset_unit").as_str(), Some(ingress_unit));
        assert_eq!(member(ingress, "consumed_signature"), &JcsValue::Null);
        let loc_span = member(member(&json, "location"), "span")
            .as_array()
            .unwrap();
        assert_eq!(
            [loc_span[0].as_u64(), loc_span[1].as_u64()],
            [Some(span[0]), Some(span[1])]
        );
    }

    // Counts stay exact however few locations are kept.
    let many = format!("{}x\u{202E}", "\u{200B}".repeat(150));
    let (_, capped) = review_raw(
        Some(TP_ENCODING_UTF8),
        many.as_bytes(),
        TP_MEDIUM_STRING,
        2,
        &options,
    );
    let (_, json) = review_result(capped);
    assert_eq!(member(&json, "warnings").as_u64(), Some(151));
    let locations = member(&json, "locations");
    assert_eq!(member(locations, "items").as_array().unwrap().len(), 2);
    assert_eq!(member(locations, "total").as_u64(), Some(151));

    // An input over its cap or a review over its storage gives a status and no handle.
    let tiny = options_for(2);
    let (status, review) = review_raw(
        Some(TP_ENCODING_UTF8),
        text.as_bytes(),
        TP_MEDIUM_STRING,
        64,
        &tiny,
    );
    assert_eq!(
        (status, review),
        (TP_STATUS_INPUT_TOO_LARGE, ptr::null_mut())
    );
    let tight = tp_options_t {
        storage_bytes: 0,
        ..options_for(1 << 16)
    };
    let long = "\u{200B}".repeat(4000);
    let (status, review) = review_raw(
        Some(TP_ENCODING_UTF8),
        long.as_bytes(),
        TP_MEDIUM_STRING,
        64,
        &tight,
    );
    assert_eq!(
        (status, review),
        (TP_STATUS_STORAGE_CAPACITY, ptr::null_mut())
    );
    // Unknown medium, unknown edition, null handle.
    let (status, _) = review_raw(Some(TP_ENCODING_UTF8), b"a", 9, 64, &options);
    assert_eq!(status, TP_STATUS_INVALID_ARGUMENT);
    // SAFETY: A null handle is accepted.
    assert_eq!(unsafe { tp_review_outcome(ptr::null()) }, TP_REVIEW_INVALID);
    // SAFETY: A null handle is a no-op.
    unsafe { tp_review_free(ptr::null_mut()) };
}

/// A growable struct is read and written within the `size` its caller set: one from an older or
/// broken caller below the first published size is refused, a newer caller's longer one works, and a nonzero
/// member past what this library knows is refused because the library cannot honor it.
#[test]
fn growable_structs_are_read_and_written_within_their_size() {
    /// A caller compiled against a later minor version, whose options have one more member.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct LaterOptions {
        options: tp_options_t,
        later: u64,
    }
    let later = |later: u64| LaterOptions {
        options: tp_options_t {
            size: u32::try_from(std::mem::size_of::<LaterOptions>()).unwrap_or(0),
            ..options_for(64)
        },
        later,
    };
    let policy = build(PROSE_STRIP);
    let text = b"plain text";
    let zero_tail = later(0);
    let (status, admission) =
        admit_bytes(policy, TP_ENCODING_UTF8, text, &zero_tail.options, false);
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: Freed once.
    unsafe { tp_admission_free(admission) };
    let asks_more = later(1);
    let (status, admission) =
        admit_bytes(policy, TP_ENCODING_UTF8, text, &asks_more.options, false);
    assert_eq!(
        (status, admission),
        (TP_STATUS_UNSUPPORTED, ptr::null_mut())
    );
    let short = tp_options_t {
        size: 8,
        ..options_for(64)
    };
    let (status, admission) = admit_bytes(policy, TP_ENCODING_UTF8, text, &short, false);
    assert_eq!(
        (status, admission),
        (TP_STATUS_INVALID_ARGUMENT, ptr::null_mut())
    );

    // Written: the library keeps the caller's size and a later member it does not know.
    let mut out = later(7);
    // SAFETY: `out` is a valid stack slot as long as its size says.
    let status = unsafe { tp_options_for_max_input(100, &raw mut out.options) };
    assert_eq!(status, TP_STATUS_OK);
    assert_eq!(out.options.input_bytes, 100);
    assert_eq!(out.later, 7);
    assert_eq!(
        out.options.size as usize,
        std::mem::size_of::<LaterOptions>()
    );
    let mut too_small = tp_options_t {
        size: 4,
        ..tp_options_t::default()
    };
    // SAFETY: As above.
    let status = unsafe { tp_options_for_max_input(100, &raw mut too_small) };
    assert_eq!(
        (status, too_small.input_bytes),
        (TP_STATUS_INVALID_ARGUMENT, 0)
    );
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

/// The experimental findings, the checks left unrun and the catalogue, without reading JSON.
#[test]
#[allow(clippy::expect_used, clippy::indexing_slicing)]
fn findings_checks_and_explanations_need_no_json() {
    let policy = build(&[
        Set::Preset("label@1"),
        Set::Pack("latin-text@1"),
        Set::Action("paste-debris@1", TP_ACTION_REJECT),
        Set::Limit(TP_UNIT_GRAPHEMES, Some(3), Some(20)),
    ]);
    let options = options_for(1024);
    let (status, admission) = admit_bytes(
        policy,
        TP_ENCODING_UTF8,
        "Al\u{200B}ice".as_bytes(),
        &options,
        false,
    );
    assert_eq!(status, TP_STATUS_OK);
    // SAFETY: `admission` is live until freed below, and every out slot is on the stack.
    unsafe {
        assert_eq!(
            tp_admission_checks_not_run(admission),
            TP_CHECK_NORMALIZATION | TP_CHECK_LIMITS
        );
        let mut finding = tp_finding_t::default();
        assert_eq!(
            tp_admission_finding(admission, 0, &raw mut finding),
            TP_STATUS_OK
        );
        assert_eq!(
            (
                finding.location,
                finding.start,
                finding.end,
                finding.scalar,
                finding.reasons
            ),
            (TP_LOCATION_EXACT, 2, 5, 0x200B, 2)
        );
        assert_eq!(finding.edited_location, 0);
        assert_eq!(
            tp_admission_finding(admission, 1, &raw mut finding),
            TP_STATUS_INVALID_ARGUMENT
        );
        let ids: Vec<String> = (0..2)
            .map(|reason| {
                let mut violation = tp_violation_t::default();
                assert_eq!(
                    tp_admission_finding_reason(admission, 0, reason, &raw mut violation),
                    TP_STATUS_OK
                );
                assert_eq!((violation.start, violation.end), (2, 5));
                String::from_utf8_lossy(std::slice::from_raw_parts(
                    violation.reason_id,
                    violation.reason_id_len,
                ))
                .into_owned()
            })
            .collect();
        assert_eq!(ids, ["invisibles@1", "paste-debris@1"]);
        let mut name = [0u8; 64];
        let mut len = 0usize;
        assert_eq!(
            tp_admission_finding_name(admission, 0, name.as_mut_ptr(), name.len(), &raw mut len),
            TP_STATUS_OK
        );
        assert_eq!(name.get(..len), Some(&b"ZERO WIDTH SPACE"[..]));
        let findings = read_sized_json(|b, c, l| tp_admission_findings_json(admission, b, c, l))
            .unwrap_or_else(|e| e);
        assert!(parse_json(&findings).is_ok(), "{findings}");
        assert!(
            findings.starts_with(
                "{\"at\":{\"stage\":\"candidate\"},\"checks_not_run\":[\"normalization\",\"limits\"],\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\"},\"items\":[{\"edited\":null,\"location\":{\"kind\":\"exact\",\"span\":[2,5]},\"name\":\"ZERO WIDTH SPACE\",\"reasons\":[{\"id\":\"invisibles@1\""
            ),
            "{findings}"
        );
        tp_admission_free(admission);

        let (explanation, next_step) =
            explain("limit:max").expect("a reason the catalogue explains");
        assert_eq!(
            explanation,
            text_policy::catalogue::explain("limit:max")
                .map(|e| e.explanation)
                .unwrap_or_default()
        );
        assert!(!next_step.is_empty());
        assert_eq!(explain("cr@2"), None);
        let catalogue = read_sized_json(|b, c, l| tp_catalogue_json(b, c, l)).unwrap_or_else(|e| e);
        assert!(parse_json(&catalogue).is_ok());
        assert!(catalogue.contains("\"id\":\"repertoire:unsupported_spelling\""));
        assert!(catalogue.contains("{\"bom\":\"strip\",\"description\":"));
        assert!(catalogue.contains("{\"bom\":\"text\",\"description\":"));

        let mut sized = tp_options_t::default();
        assert_eq!(
            tp_policy_options_for_input(policy, 4096, &raw mut sized),
            TP_STATUS_OK
        );
        assert_eq!((sized.input_bytes, sized.output_bytes), (4096, 16384));
        tp_policy_free(policy);
    }
    let rejecting = build(&[Set::Action("bidi-controls@1", TP_ACTION_REJECT)]);
    let mut sized = tp_options_t::default();
    // SAFETY: `rejecting` is live and `sized` a valid stack slot.
    unsafe {
        assert_eq!(
            tp_policy_options_for_input(rejecting, 4096, &raw mut sized),
            TP_STATUS_OK
        );
        tp_policy_free(rejecting);
    }
    assert_eq!((sized.input_bytes, sized.output_bytes), (4096, 6144));
}

/// The catalogue's explanation and next step of `id`, or `None` for one it does not know.
fn explain(id: &str) -> Option<(String, String)> {
    let (mut explanation, mut explanation_len) = (ptr::dangling::<u8>(), 99usize);
    let (mut next_step, mut next_step_len) = (ptr::dangling::<u8>(), 99usize);
    // SAFETY: `id` outlives the call and the out slots are on the stack; the library borrows
    // static strings.
    unsafe {
        let status = tp_explain(
            id.as_ptr(),
            id.len(),
            &raw mut explanation,
            &raw mut explanation_len,
            &raw mut next_step,
            &raw mut next_step_len,
        );
        if status != TP_STATUS_OK {
            assert_eq!(status, TP_STATUS_UNSUPPORTED);
            assert!(explanation.is_null() && next_step.is_null());
            return None;
        }
        let text =
            |ptr, len| String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned();
        Some((
            text(explanation, explanation_len),
            text(next_step, next_step_len),
        ))
    }
}

/// The name `tp_scalar_name` writes for `scalar` under `edition`, or its status.
#[allow(clippy::expect_used, clippy::indexing_slicing)]
fn scalar_name(edition: &str, scalar: u32) -> Result<String, TpStatus> {
    let mut buf = [0u8; 128];
    let mut len = 99usize;
    // SAFETY: `edition` outlives the call and `buf` and `len` are on the stack.
    let status = unsafe {
        tp_scalar_name(
            edition.as_ptr(),
            edition.len(),
            scalar,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        )
    };
    if status != TP_STATUS_OK {
        assert_eq!(len, 0);
        return Err(status);
    }
    assert!(len <= buf.len(), "U+{scalar:04X} has a name of {len} bytes");
    Ok(String::from_utf8(buf[..len].to_vec()).expect("names are ASCII"))
}

/// Names tell apart characters that look alike, such as a composed letter and its decomposition,
/// every scalar's name fits the 128 bytes the header promises, and only scalars have one.
#[test]
#[allow(clippy::expect_used, clippy::indexing_slicing)]
fn every_scalar_has_a_name_that_tells_lookalikes_apart() {
    let names = |scalars: &[u32]| -> Vec<String> {
        scalars
            .iter()
            .map(|&s| scalar_name(EDITION, s).expect("a scalar"))
            .collect()
    };
    assert_eq!(names(&[0xE9]), ["LATIN SMALL LETTER E WITH ACUTE"]);
    assert_eq!(
        names(&[0x65, 0x301]),
        ["LATIN SMALL LETTER E", "COMBINING ACUTE ACCENT"]
    );
    assert_eq!(
        names(&[0x0, 0xE000, 0x378]),
        ["NULL", "PRIVATE USE", "UNASSIGNED"]
    );
    for scalar in (0..=0x10_FFFF).filter(|s| !(0xD800..=0xDFFF).contains(s)) {
        scalar_name(EDITION, scalar).expect("every scalar has a name or a label");
    }
    assert_eq!(
        scalar_name(EDITION, 0xD800),
        Err(TP_STATUS_INVALID_ARGUMENT)
    );
    assert_eq!(
        scalar_name(EDITION, 0x11_0000),
        Err(TP_STATUS_INVALID_ARGUMENT)
    );
    assert_eq!(
        scalar_name("u99.0.0-e99.0-cldr99-r1", 0xE9),
        Err(TP_STATUS_UNSUPPORTED)
    );

    // A short buffer is left as it was, with the whole length.
    let (mut buf, mut len) = ([0xA5u8; 4], 0usize);
    // SAFETY: as in `scalar_name`.
    let status = unsafe {
        tp_scalar_name(
            EDITION.as_ptr(),
            EDITION.len(),
            0xE9,
            buf.as_mut_ptr(),
            buf.len(),
            &raw mut len,
        )
    };
    assert_eq!(
        (status, &buf, len),
        (TP_STATUS_BUFFER_TOO_SMALL, &[0xA5; 4], 31)
    );
    // SAFETY: a null `out_len` is refused before anything is written.
    let status = unsafe {
        tp_scalar_name(
            EDITION.as_ptr(),
            EDITION.len(),
            0xE9,
            ptr::null_mut(),
            0,
            ptr::null_mut(),
        )
    };
    assert_eq!(status, TP_STATUS_INVALID_ARGUMENT);
}

/// A policy handle is shared by several threads admitting at once, as the threading table says,
/// and each gets the decision it would get alone; calls that take no handle are shared too.
#[test]
#[allow(clippy::expect_used, clippy::indexing_slicing)]
fn one_policy_serves_many_threads_at_once() {
    struct Shared(*const TpPolicy);
    // SAFETY: `TpPolicy` is immutable and `Send + Sync`; the pointer is freed after every thread
    // has joined.
    unsafe impl Send for Shared {}
    // SAFETY: As above.
    unsafe impl Sync for Shared {}
    let policy = build(PROSE_STRIP);
    let shared = Shared(policy);
    let inputs: [&[u8]; 4] = [b"plain", b"a\xE2\x80\xAEb", b"x\r\ny", b"\xFF"];
    let alone: Vec<String> = inputs
        .iter()
        .map(|input| {
            let (status, admission) =
                admit_bytes(policy, TP_ENCODING_UTF8, input, &options_for(64), false);
            assert_eq!(status, TP_STATUS_OK);
            let json = admission_json(admission);
            // SAFETY: Freed once.
            unsafe { tp_admission_free(admission) };
            json
        })
        .collect();
    std::thread::scope(|scope| {
        for worker in 0..8 {
            let (shared, alone) = (&shared, &alone);
            scope.spawn(move || {
                let options = options_for(64);
                for round in 0..200 {
                    let index = (worker + round) % inputs.len();
                    let (status, admission) =
                        admit_bytes(shared.0, TP_ENCODING_UTF8, inputs[index], &options, false);
                    assert_eq!(status, TP_STATUS_OK);
                    assert_eq!(admission_json(admission), alone[index]);
                    // SAFETY: This thread owns `admission` and frees it once.
                    unsafe { tp_admission_free(admission) };
                    assert!(explain("bidi-controls@1").is_some());
                    // SAFETY: The name is a static NUL-terminated string.
                    let name = unsafe { std::ffi::CStr::from_ptr(tp_status_name(TP_STATUS_OK)) };
                    assert_eq!(name.to_bytes(), b"TP_STATUS_OK");
                }
            });
        }
    });
    // SAFETY: Every thread has joined.
    unsafe { tp_policy_free(policy) };
}

const REMOVE_ETX: &str = "tx-experimental-1:u18.0.0-e18.0-cldr49-r1:remove=U+0003";

/// The input of a transform or cleaning: bytes in an encoding, or native UTF-16 code units.
#[derive(Clone, Copy)]
enum Text<'a> {
    Bytes(TpEncoding, &'a [u8]),
    Units(&'a [u16]),
}

/// Run `recipe` over `input` and, with a policy, clean it: the status, the handle (null unless the
/// status is OK) and the diagnostic.
fn clean_raw(
    policy: Option<*const TpPolicy>,
    recipe: &[u8],
    input: Text<'_>,
    options: *const tp_options_t,
) -> (TpStatus, *mut TpCleaning, String) {
    let mut cleaning: *mut TpCleaning = ptr::dangling_mut();
    let mut words = [0xA5u8; 512];
    let mut diagnostic = diagnostic_over(&mut words);
    let d = &raw mut diagnostic;
    let (r, rl) = (recipe.as_ptr(), recipe.len());
    // SAFETY: Every pointer is to a local that outlives the call, with its length.
    let status = unsafe {
        match (policy, input) {
            (None, Text::Bytes(encoding, bytes)) => tp_transform_bytes(
                r,
                rl,
                encoding,
                bytes.as_ptr(),
                bytes.len(),
                options,
                &raw mut cleaning,
                d,
            ),
            (None, Text::Units(units)) => tp_transform_utf16(
                r,
                rl,
                units.as_ptr(),
                units.len(),
                options,
                &raw mut cleaning,
                d,
            ),
            (Some(policy), Text::Bytes(encoding, bytes)) => tp_clean_bytes(
                policy,
                r,
                rl,
                encoding,
                bytes.as_ptr(),
                bytes.len(),
                options,
                &raw mut cleaning,
                d,
            ),
            (Some(policy), Text::Units(units)) => tp_clean_utf16(
                policy,
                r,
                rl,
                units.as_ptr(),
                units.len(),
                options,
                &raw mut cleaning,
                d,
            ),
        }
    };
    if status != TP_STATUS_OK {
        assert!(cleaning.is_null());
    }
    let message = diagnostic_words(&diagnostic, &words);
    (status, cleaning, message)
}

/// What a cleaning handle gives: its outcome, its proposed text and its JSON. Frees the handle,
/// after `admission` has read the admission it lends.
fn cleaning_result(
    cleaning: *mut TpCleaning,
    admission: impl FnOnce(*const TpAdmission),
) -> (TpCleaningOutcome, Option<String>, String) {
    // SAFETY: `cleaning` is live until freed below, and the out slots are on the stack.
    unsafe {
        let outcome = tp_cleaning_outcome(cleaning);
        let mut out_ptr: *const u8 = ptr::dangling();
        let mut out_len = 99usize;
        let proposed = match tp_cleaning_proposed_utf8(cleaning, &raw mut out_ptr, &raw mut out_len)
        {
            TP_STATUS_OK => Some(
                String::from_utf8(std::slice::from_raw_parts(out_ptr, out_len).to_vec())
                    .unwrap_or_default(),
            ),
            status => {
                assert_eq!(status, TP_STATUS_UNSUPPORTED);
                assert!(out_ptr.is_null());
                None
            }
        };
        let json =
            read_sized_json(|b, c, l| tp_cleaning_json(cleaning, b, c, l)).unwrap_or_else(|e| e);
        assert!(parse_json(&json).is_ok(), "{json}");
        admission(tp_cleaning_admission(cleaning));
        tp_cleaning_free(cleaning);
        (outcome, proposed, json)
    }
}

/// The record of one removal, at `original` in the input's units and `output` in UTF-8 bytes of
/// the result, by the recipe's operation 0, with the history of a `remove=U+0003` recipe whose
/// edit is at `before` and `after`, UTF-8 bytes of the texts the operation read and wrote.
fn etx_record(
    original: [usize; 2],
    output: [usize; 2],
    before: [usize; 2],
    ingress: &str,
) -> String {
    format!(
        "{{\"changes\":[{{\"may_stand_for_character\":true,\"operations\":[0],\"original\":[{},{}],\"output\":[{},{}],\
         \"precision\":\"exact\",\"removed\":\"\\u0003\",\"replacement\":\"\",\"rules\":[]}}],\
         \"history\":{{\"recipe\":\"{REMOVE_ETX}\",\"steps\":[{{\"edits\":[{{\"after\":[{},{}],\
         \"before\":[{},{}],\"replacement\":\"\"}}],\"index\":0,\"operation\":\"remove=U+0003\"}}]}},\
         \"ingress\":{ingress}}}",
        original[0], original[1], output[0], output[1], before[0], before[0], before[0], before[1]
    )
}

/// The `ingress` of an input: its encoding name, its offset unit and any consumed signature.
fn ingress_of(encoding: &str, unit: &str, signature: Option<[usize; 2]>) -> String {
    let signature = signature.map_or("null".to_owned(), |[start, end]| format!("[{start},{end}]"));
    format!(
        "{{\"consumed_signature\":{signature},\"encoding\":\"{encoding}\",\"offset_unit\":\"{unit}\"}}"
    )
}

/// The field case: END OF TEXT pasted into a command line, removed by the recipe, and the rest
/// accepted under `prose@1`, with the change and the admission the handle lends.
#[test]
fn a_cleaning_removes_what_the_recipe_names_and_admits_the_rest() {
    let policy = build(&[Set::Preset("prose@1")]);
    let input = "echo hi\u{3} && rm -rf foo\n";
    let (status, cleaning, message) = clean_raw(
        Some(policy),
        REMOVE_ETX.as_bytes(),
        Text::Bytes(TP_ENCODING_UTF8, input.as_bytes()),
        &options_for(1024),
    );
    assert_eq!((status, message.as_str()), (TP_STATUS_OK, ""));
    let (outcome, proposed, json) = cleaning_result(cleaning, |admission| {
        // SAFETY: The cleaning lends `admission` until it is freed.
        assert_eq!(unsafe { tp_admission_outcome(admission) }, TP_OUTCOME_PASS);
        assert_eq!(
            accepted(admission).as_deref(),
            Some(b"echo hi && rm -rf foo\n".as_slice())
        );
    });
    assert_eq!(outcome, TP_CLEANING_COMPLETE);
    assert_eq!(proposed.as_deref(), Some("echo hi && rm -rf foo\n"));
    assert_eq!(
        json,
        etx_record([7, 8], [7, 7], [7, 8], &ingress_of("utf-8", "bytes", None))
    );
    // SAFETY: Freed once, after the cleaning.
    unsafe { tp_policy_free(policy) };
}

/// A change's original range counts the input as passed: UTF-8 bytes, UTF-16LE bytes or native
/// code units, after a character above U+FFFF and a byte-order mark a policy strips. The output
/// range and the history count UTF-8 bytes.
#[test]
fn change_ranges_count_the_input_as_passed() {
    let text = "\u{1F600}a\u{3}b";
    let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let units: Vec<u16> = text.encode_utf16().collect();
    let options = options_for(1024);
    for (input, original, ingress) in [
        (
            Text::Bytes(TP_ENCODING_UTF8, text.as_bytes()),
            [5, 6],
            ingress_of("utf-8", "bytes", None),
        ),
        (
            Text::Bytes(TP_ENCODING_UTF16_LE, &le),
            [6, 8],
            ingress_of("utf-16le", "bytes", None),
        ),
        (
            Text::Units(&units),
            [3, 4],
            ingress_of("utf-16", "utf16_units", None),
        ),
    ] {
        let (status, cleaning, _) = clean_raw(None, REMOVE_ETX.as_bytes(), input, &options);
        assert_eq!(status, TP_STATUS_OK);
        let (outcome, proposed, json) =
            cleaning_result(cleaning, |admission| assert!(admission.is_null()));
        assert_eq!(outcome, TP_CLEANING_COMPLETE);
        assert_eq!(proposed.as_deref(), Some("\u{1F600}ab"));
        assert_eq!(json, etx_record(original, [5, 5], [5, 6], &ingress));
    }
    let policy = build(PROSE_STRIP);
    let with_bom = [b"\xEF\xBB\xBF".as_slice(), b"a\x03b"].concat();
    let le_bom = [b"\xFF\xFE".as_slice(), b"a\0\x03\0b\0"].concat();
    for (input, original, ingress) in [
        (
            Text::Bytes(TP_ENCODING_UTF8, &with_bom),
            [4, 5],
            ingress_of("utf-8", "bytes", Some([0, 3])),
        ),
        (
            Text::Bytes(TP_ENCODING_UTF16_LE, &le_bom),
            [4, 6],
            ingress_of("utf-16le", "bytes", Some([0, 2])),
        ),
    ] {
        let (status, cleaning, _) = clean_raw(Some(policy), REMOVE_ETX.as_bytes(), input, &options);
        assert_eq!(status, TP_STATUS_OK);
        let (_, proposed, json) = cleaning_result(cleaning, |admission| {
            assert_eq!(accepted(admission).as_deref(), Some(b"ab".as_slice()));
        });
        assert_eq!(proposed.as_deref(), Some("ab"));
        assert_eq!(json, etx_record(original, [1, 1], [1, 2], &ingress));
    }
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

/// A proposed text the policy refuses is no accepted text: the handle lends the refusal, located
/// in the proposed text, and gives no net changes.
#[test]
fn a_refused_cleaning_gives_the_proposed_text_and_the_refusal() {
    let policy = build(&[Set::Preset("prose@1")]);
    let input: Vec<u16> = "a\u{3}b\u{7}".encode_utf16().collect();
    let (status, cleaning, _) = clean_raw(
        Some(policy),
        REMOVE_ETX.as_bytes(),
        Text::Units(&input),
        &options_for(1024),
    );
    assert_eq!(status, TP_STATUS_OK);
    let (outcome, proposed, json) = cleaning_result(cleaning, |admission| {
        // SAFETY: The cleaning lends `admission` until it is freed.
        assert_eq!(
            unsafe { tp_admission_outcome(admission) },
            TP_OUTCOME_REFUSE
        );
        assert_eq!(accepted(admission), None);
        let mut violation = tp_violation_t::default();
        // SAFETY: As above, with `violation` on the stack.
        let status = unsafe { tp_admission_violation(admission, 0, &raw mut violation) };
        assert_eq!(status, TP_STATUS_OK);
        assert_eq!(
            (violation.start, violation.end, violation.scalar),
            (2, 3, 7)
        );
    });
    assert_eq!(outcome, TP_CLEANING_COMPLETE);
    assert_eq!(proposed.as_deref(), Some("ab\u{7}"));
    assert!(
        json.starts_with("{\"changes\":null,\"history\":{"),
        "{json}"
    );
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

/// A recipe that does not parse is a policy error and one this build cannot run is unsupported,
/// each with a diagnostic; malformed input is an outcome located in the input, never replaced.
#[test]
fn recipe_errors_and_malformed_input_are_told_apart() {
    let options = options_for(1024);
    let text = Text::Bytes(TP_ENCODING_UTF8, b"ab");
    for (recipe, expected, said) in [
        (
            b"tx-experimental-1:u18.0.0-e18.0-cldr49-r1:remove=bogus".as_slice(),
            TP_STATUS_POLICY_ERROR,
            "not a recipe: recipe does not parse at byte 42",
        ),
        (
            b"tx-experimental-1:u18.0.0-e18.0-cldr49-r1:remove=u+0003",
            TP_STATUS_POLICY_ERROR,
            "not a recipe: recipe does not parse at byte 42",
        ),
        (
            b"tx-experimental-1:\xFF",
            TP_STATUS_POLICY_ERROR,
            "not a recipe: recipe does not parse at byte 18",
        ),
        (
            b"tx-experimental-1:u99.0.0-e99.0-cldr99-r1:nfkc",
            TP_STATUS_UNSUPPORTED,
            "this build does not install edition u99.0.0-e99.0-cldr99-r1; it installs u18.0.0-e18.0-cldr49-r1",
        ),
    ] {
        let (status, cleaning, message) = clean_raw(None, recipe, text, &options);
        assert_eq!((status, message.as_str()), (expected, said));
        assert!(cleaning.is_null());
    }
    let policy = build(&[Set::Preset("prose@1")]);
    let strip = build(PROSE_STRIP);
    let lone = [0x61, 0xD800];
    // Each record names the input's form, so its location reads alone; a cleaning consumes the
    // byte-order mark its policy strips, as admission does, and a transform reads it as text.
    // Directly before `#!`, a byte-order mark is never consumed, even on malformed input.
    let signed = Text::Bytes(TP_ENCODING_UTF8, b"\xEF\xBB\xBFa\xFF");
    let signed_shebang = Text::Bytes(TP_ENCODING_UTF8, b"\xEF\xBB\xBF#!/bin/sh\n\xFF");
    let signed_shebang_le = Text::Bytes(TP_ENCODING_UTF16_LE, b"\xFF\xFE#\x00!\x00\x00\xD8");
    let signed_shebang_be = Text::Bytes(TP_ENCODING_UTF16_BE, b"\xFE\xFF\x00#\x00!\xD8\x00");
    for (who, input, malformed) in [
        (
            None,
            Text::Bytes(TP_ENCODING_UTF8, b"a\xFF\x03"),
            "{\"error\":\"invalid_utf8\",\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\",\
             \"offset_unit\":\"bytes\"},\"location\":{\"kind\":\"exact\",\"span\":[1,2]}}",
        ),
        (
            Some(policy.cast_const()),
            Text::Units(&lone),
            "{\"error\":\"unpaired_high_surrogate\",\"ingress\":{\"consumed_signature\":null,\
             \"encoding\":\"utf-16\",\"offset_unit\":\"utf16_units\"},\"location\":{\"kind\":\"exact\",\
             \"span\":[1,2]}}",
        ),
        (
            Some(strip.cast_const()),
            signed,
            "{\"error\":\"invalid_utf8\",\"ingress\":{\"consumed_signature\":[0,3],\"encoding\":\"utf-8\",\
             \"offset_unit\":\"bytes\"},\"location\":{\"kind\":\"exact\",\"span\":[4,5]}}",
        ),
        (
            None,
            signed,
            "{\"error\":\"invalid_utf8\",\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\",\
             \"offset_unit\":\"bytes\"},\"location\":{\"kind\":\"exact\",\"span\":[4,5]}}",
        ),
        (
            Some(strip.cast_const()),
            signed_shebang,
            "{\"error\":\"invalid_utf8\",\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\",\
             \"offset_unit\":\"bytes\"},\"location\":{\"kind\":\"exact\",\"span\":[13,14]}}",
        ),
        (
            Some(strip.cast_const()),
            signed_shebang_le,
            "{\"error\":\"unpaired_high_surrogate\",\"ingress\":{\"consumed_signature\":null,\
             \"encoding\":\"utf-16le\",\"offset_unit\":\"bytes\"},\"location\":{\"kind\":\"exact\",\
             \"span\":[6,8]}}",
        ),
        (
            Some(strip.cast_const()),
            signed_shebang_be,
            "{\"error\":\"unpaired_high_surrogate\",\"ingress\":{\"consumed_signature\":null,\
             \"encoding\":\"utf-16be\",\"offset_unit\":\"bytes\"},\"location\":{\"kind\":\"exact\",\
             \"span\":[6,8]}}",
        ),
    ] {
        let (status, cleaning, message) = clean_raw(who, REMOVE_ETX.as_bytes(), input, &options);
        assert_eq!((status, message.as_str()), (TP_STATUS_OK, ""));
        let (outcome, proposed, json) =
            cleaning_result(cleaning, |admission| assert!(admission.is_null()));
        assert_eq!(
            (outcome, proposed, json.as_str()),
            (TP_CLEANING_INVALID_ENCODING, None, malformed)
        );
    }
    // Check tp_admission_refusal_info and tp_admission_json agree on BOM before #! vs plain BOM.
    for (encoding, bytes, expected_sig_len, expected_sig_json) in [
        (
            TP_ENCODING_UTF8,
            b"\xEF\xBB\xBFa\xFF".as_slice(),
            3u64,
            "\"consumed_signature\":[0,3]",
        ),
        (
            TP_ENCODING_UTF8,
            b"\xEF\xBB\xBF#!/bin/sh\n\xFF".as_slice(),
            0u64,
            "\"consumed_signature\":null",
        ),
        (
            TP_ENCODING_UTF16_LE,
            b"\xFF\xFE#\x00!\x00\x00\xD8".as_slice(),
            0u64,
            "\"consumed_signature\":null",
        ),
        (
            TP_ENCODING_UTF16_BE,
            b"\xFE\xFF\x00#\x00!\xD8\x00".as_slice(),
            0u64,
            "\"consumed_signature\":null",
        ),
    ] {
        let (status, admission) = admit_bytes(strip.cast_const(), encoding, bytes, &options, false);
        assert_eq!(status, TP_STATUS_OK);
        let mut info = tp_refusal_info_t {
            size: u32::try_from(size_of::<tp_refusal_info_t>()).unwrap_or(0),
            ..tp_refusal_info_t::default()
        };
        // SAFETY: `admission` is live and `info` is initialized and writable.
        assert_eq!(
            unsafe { tp_admission_refusal_info(admission, &raw mut info) },
            TP_STATUS_OK
        );
        assert_eq!(info.stage, TP_STAGE_INGRESS);
        assert_eq!(info.signature_len, expected_sig_len);
        let json = admission_json(admission);
        assert!(json.contains(expected_sig_json), "{json}");
        // SAFETY: Freed once.
        unsafe { tp_admission_free(admission) };
    }
    // Arguments and caps fail as an admission's do, with no handle and no diagnostic.
    let long = Text::Bytes(TP_ENCODING_UTF8, b"abc");
    let small = options_for(2);
    for (who, input, given, expected) in [
        (
            Some(ptr::null()),
            text,
            &raw const options,
            TP_STATUS_INVALID_ARGUMENT,
        ),
        (None, text, ptr::null(), TP_STATUS_INVALID_ARGUMENT),
        (
            None,
            Text::Bytes(TP_ENCODING_UTF16_NATIVE, b"ab"),
            &raw const options,
            TP_STATUS_UNSUPPORTED,
        ),
        (None, long, &raw const small, TP_STATUS_INPUT_TOO_LARGE),
    ] {
        let (status, cleaning, message) = clean_raw(who, REMOVE_ETX.as_bytes(), input, given);
        assert_eq!((status, message.as_str()), (expected, ""));
        assert!(cleaning.is_null());
    }
    // SAFETY: `NULL` handles are safe for every reader and free.
    unsafe {
        assert_eq!(tp_cleaning_outcome(ptr::null()), TP_CLEANING_INVALID);
        assert!(tp_cleaning_admission(ptr::null()).is_null());
        let mut len = 9usize;
        assert_eq!(
            tp_cleaning_json(ptr::null(), ptr::null_mut(), 0, &raw mut len),
            TP_STATUS_INVALID_ARGUMENT
        );
        tp_cleaning_free(ptr::null_mut());
        tp_policy_free(policy);
        tp_policy_free(strip);
    }
}

/// Describe finding `index` of `admission` from what the refusal kept: the status and the words.
fn describe(admission: *const TpAdmission, index: usize) -> (TpStatus, String) {
    let mut needed = 0usize;
    // SAFETY: A null buffer with capacity 0 measures.
    let status = unsafe {
        tp_admission_finding_describe(admission, index, ptr::null_mut(), 0, &raw mut needed)
    };
    if status != TP_STATUS_BUFFER_TOO_SMALL {
        assert_eq!(needed, 0, "no length without words");
        return (status, String::new());
    }
    let mut words = vec![0u8; needed];
    let mut len = 0usize;
    // SAFETY: As above, with a buffer of the measured length.
    let status = unsafe {
        tp_admission_finding_describe(
            admission,
            index,
            words.as_mut_ptr(),
            words.len(),
            &raw mut len,
        )
    };
    assert_eq!((status, len), (TP_STATUS_OK, needed));
    (status, String::from_utf8(words).unwrap_or_default())
}

/// How many findings `admission` kept.
fn finding_count(admission: *const TpAdmission) -> (TpStatus, usize) {
    let mut count = 99usize;
    // SAFETY: `count` is a local slot.
    let status = unsafe { tp_admission_finding_count(admission, &raw mut count) };
    (status, count)
}

/// Every description of a refusal of UTF-8 `input` under `policy`, made after the input is
/// overwritten and freed, so nothing can come from it.
fn descriptions(policy: *const TpPolicy, input: &str) -> Vec<String> {
    let mut held = input.as_bytes().to_vec();
    let (status, admission) =
        admit_bytes(policy, TP_ENCODING_UTF8, &held, &options_for(4096), false);
    assert_eq!(status, TP_STATUS_OK);
    held.fill(b'x');
    drop(held);
    let (status, count) = finding_count(admission);
    assert_eq!(status, TP_STATUS_OK);
    let words = (0..count)
        .map(|index| {
            let (status, words) = describe(admission, index);
            assert_eq!(status, TP_STATUS_OK, "finding {index} of {count}");
            words
        })
        .collect();
    assert_eq!(
        describe(admission, count).0,
        TP_STATUS_INVALID_ARGUMENT,
        "at the count"
    );
    // SAFETY: Freed once.
    unsafe { tp_admission_free(admission) };
    words
}

/// The catalogue's phrase completing "Your name ..." for a rule or reason ID.
fn found(id: &str) -> &'static str {
    text_policy::catalogue::explain(id).map_or("", |entry| entry.found)
}

#[test]
fn a_saved_finding_describes_itself_without_its_input() {
    let policy = build(&[
        Set::Preset("label@1"),
        Set::Action("paste-debris@1", TP_ACTION_REJECT),
        Set::Pack("latin-text@1"),
        Set::Limit(TP_UNIT_GRAPHEMES, Some(3), Some(40)),
    ]);
    let invisible = found("invisibles@1");
    // The character and its name, from the refusal alone, wherever the character is.
    for input in ["Jo\u{200B}hn", "\u{200B}John"] {
        assert_eq!(
            descriptions(policy, input),
            [format!("{invisible} (U+200B ZERO WIDTH SPACE)")]
        );
    }
    // A length limit gives its numbers in the catalogue's unit.
    assert_eq!(
        descriptions(policy, "ab"),
        [format!("{} (2 graphemes, at least 3)", found("limit:min"))]
    );
    assert_eq!(descriptions(policy, "a\u{200B}b\u{200B}c").len(), 2);
    // A malformed input: the phrase alone.
    let (_, malformed) = admit_bytes(
        policy,
        TP_ENCODING_UTF8,
        b"ab\xFFc",
        &options_for(64),
        false,
    );
    assert_eq!(finding_count(malformed), (TP_STATUS_OK, 1));
    assert_eq!(
        describe(malformed, 0),
        (
            TP_STATUS_OK,
            found("invalid_encoding:invalid_utf8").to_owned()
        )
    );
    assert_eq!(
        describe(malformed, 1).0,
        TP_STATUS_INVALID_ARGUMENT,
        "past the last finding"
    );
    // SAFETY: Freed once.
    unsafe { tp_admission_free(malformed) };
    let (_, pass) = admit_bytes(policy, TP_ENCODING_UTF8, b"alice", &options_for(64), false);
    assert_eq!(describe(pass, 0).0, TP_STATUS_UNSUPPORTED);
    assert_eq!(finding_count(pass), (TP_STATUS_UNSUPPORTED, 0));
    // SAFETY: A null count slot is refused before anything is read.
    unsafe {
        assert_eq!(
            tp_admission_finding_count(pass, ptr::null_mut()),
            TP_STATUS_INVALID_ARGUMENT
        );
        tp_admission_free(pass);
        tp_policy_free(policy);
    }
}

/// The JSON of a one-call check of `input` under `policy`.
fn check_record(policy: *const TpPolicy, input: Text<'_>) -> String {
    let options = options_for(4096);
    read_sized_json(|buf, cap, len| {
        // SAFETY: Every pointer is to a local that outlives the call, with its length.
        unsafe {
            match input {
                Text::Bytes(encoding, bytes) => tp_check_bytes(
                    policy,
                    encoding,
                    bytes.as_ptr(),
                    bytes.len(),
                    &options,
                    buf,
                    cap,
                    len,
                ),
                Text::Units(units) => {
                    tp_check_utf16(policy, units.as_ptr(), units.len(), &options, buf, cap, len)
                }
            }
        }
    })
    .unwrap_or_default()
}

/// The words of each message of a one-call check of `input` under `policy`.
fn check_messages(policy: *const TpPolicy, input: Text<'_>) -> Vec<String> {
    let json = check_record(policy, input);
    let record = parse_json(&json).unwrap_or(JcsValue::Null);
    record
        .as_object()
        .and_then(|record| record.get("messages"))
        .and_then(JcsValue::as_array)
        .map(|messages| {
            messages
                .iter()
                .filter_map(|message| {
                    message
                        .as_object()?
                        .get("text")?
                        .as_str()
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_one_call_check_quotes_the_text_before_each_finding() {
    let policy = build(&[
        Set::Preset("label@1"),
        Set::Action("paste-debris@1", TP_ACTION_REJECT),
        Set::Pack("latin-text@1"),
        Set::Limit(TP_UNIT_GRAPHEMES, Some(3), Some(40)),
    ]);
    let invisible = found("invisibles@1");
    let utf8 = |text: &'static str| Text::Bytes(TP_ENCODING_UTF8, text.as_bytes());
    assert_eq!(
        check_messages(policy, utf8("Jo\u{200B}hn")),
        [format!("{invisible} (U+200B ZERO WIDTH SPACE) after 'Jo'")]
    );
    assert_eq!(
        check_messages(policy, utf8("\u{200B}John")),
        [format!(
            "{invisible} (U+200B ZERO WIDTH SPACE) at the start"
        )]
    );
    // An earlier invisible character in the quoted text is shown by its code point.
    assert_eq!(
        check_messages(policy, utf8("a\u{200B}b\u{200B}c")).get(1),
        Some(&format!(
            "{invisible} (U+200B ZERO WIDTH SPACE) after 'a<U+200B>b'"
        ))
    );
    // At most 12 graphemes, cut at a grapheme boundary: neither the flag nor the accented letter
    // is split.
    let flags = "\u{1F1EB}\u{1F1EE}";
    let long = format!("ab{flags}e\u{301}cdefghijkl\u{200B}");
    assert_eq!(
        check_messages(policy, Text::Bytes(TP_ENCODING_UTF8, long.as_bytes())).last(),
        Some(&format!(
            "{invisible} (U+200B ZERO WIDTH SPACE) after '...{flags}e\u{301}cdefghijkl'"
        ))
    );
    // A malformed input is quoted up to the first malformed byte.
    assert_eq!(
        check_messages(policy, Text::Bytes(TP_ENCODING_UTF8, b"ab\xFFc")),
        [format!(
            "{} after 'ab'",
            found("invalid_encoding:invalid_utf8")
        )]
    );
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };

    // Native UTF-16 and UTF-16LE bytes, with the line number after the first line.
    let policy = build(&[Set::Preset("prose@1"), Set::Any]);
    let text = "first line\nsecond \u{202E}line";
    let units: Vec<u16> = text.encode_utf16().collect();
    let expected = format!(
        "{} (U+202E RIGHT-TO-LEFT OVERRIDE) after 'second ' on line 2",
        found("bidi-controls@1")
    );
    assert_eq!(
        check_messages(policy, Text::Units(&units)),
        std::slice::from_ref(&expected)
    );
    let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    assert_eq!(
        check_messages(policy, Text::Bytes(TP_ENCODING_UTF16_LE, &bytes)),
        [expected]
    );
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

#[test]
fn the_one_call_check_writes_every_hidden_character_of_its_quote_as_a_code_point() {
    let policy = build(&[Set::Preset("prose@1"), Set::Any]);
    let utf8 = |text: &str| -> Vec<String> {
        check_messages(policy, Text::Bytes(TP_ENCODING_UTF8, text.as_bytes()))
    };
    // A message spelled in supplementary variation selectors, a joiner, a variation selector
    // inside an emoji and a tag character: none of them stays raw in the words.
    let hidden: String = ('\u{E0100}'..='\u{E011B}').collect();
    let words = utf8(&format!(
        "Thanks{hidden}ab\u{200D}c\u{1F600}\u{FE0F}\u{E0041}\u{202E}"
    ));
    let last = words.last().cloned().unwrap_or_default();
    assert!(last.contains("<U+E0100><U+E0101>"), "{last}");
    assert!(
        last.contains("ab<U+200D>c\u{1F600}<U+FE0F><U+E0041>"),
        "{last}"
    );
    for message in &words {
        assert!(
            message
                .chars()
                .all(|c| c == ' ' || c == '\u{1F600}' || c.is_ascii_graphic() || c.is_alphabetic()),
            "{message}"
        );
    }
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

#[test]
fn the_one_call_check_names_every_length_limit_that_failed() {
    let policy = build(&[
        Set::Preset("label@1"),
        Set::Any,
        Set::Limit(TP_UNIT_GRAPHEMES, Some(3), Some(5)),
        Set::Limit(TP_UNIT_UTF16, None, Some(6)),
    ]);
    let utf8 = |text: &str| -> Vec<String> {
        check_messages(policy, Text::Bytes(TP_ENCODING_UTF8, text.as_bytes()))
    };
    let both = utf8("abcdefgh");
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(
        both.iter()
            .any(|m| m.contains("(8 UTF-16 units, at most 6)")),
        "{both:?}"
    );
    assert!(
        both.iter().any(|m| m.contains("(8 graphemes, at most 5)")),
        "{both:?}"
    );
    // One failed limit is one message.
    assert_eq!(utf8("abcdef").len(), 1);
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

#[test]
fn a_check_record_never_carries_a_raw_safety_set_character() {
    let policy = build(&[Set::Preset("prose@1"), Set::Any]);
    let text = "a\u{200B}b\u{0007}\u{E0041}\u{FE0F}\u{00A0}\u{202E}\u{1F600}\u{E9}";
    for record in [
        check_record(policy, Text::Bytes(TP_ENCODING_UTF8, text.as_bytes())),
        check_record(
            policy,
            Text::Bytes(TP_ENCODING_UTF8, "x\u{200B}y\u{00A0}z".as_bytes()),
        ),
    ] {
        assert!(!record.is_empty());
        for c in record.chars() {
            let hidden = c.is_control()
                || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{00A0}' | '\u{FE0F}')
                || ('\u{E0000}'..='\u{E0FFF}').contains(&c);
            assert!(!hidden, "raw U+{:04X} in {record}", u32::from(c));
        }
    }
    // The pass of a text whose zero width space was repaired writes the removed text escaped.
    let pass = check_record(
        policy,
        Text::Bytes(TP_ENCODING_UTF8, "x\u{200B}y".as_bytes()),
    );
    assert!(pass.contains("\"removed\":\"\\u200b\""), "{pass}");
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

#[test]
fn the_admission_record_writes_the_safety_set_as_escapes() {
    let policy = build(&[
        Set::Preset("prose@1"),
        Set::Any,
        Set::Action("bidi-controls@1", TP_ACTION_REJECT),
    ]);
    let (outcome, json) = admit_text(policy, "ok\u{200D}a\u{202E}\u{1F600}", true);
    assert_eq!(outcome, TP_OUTCOME_REFUSE);
    // The refused text is the diagnostic, with its direction control and joiner as escapes and its
    // emoji, which is no hidden character, as itself.
    assert!(
        json.contains("\"text\":\"ok\\u200da\\u202e\u{1F600}\""),
        "{json}"
    );
    assert!(
        json.chars()
            .all(|c| c.is_ascii_graphic() || c == ' ' || c == '\u{1F600}'),
        "{json}"
    );
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

#[test]
fn repertoire_scalar_ranges_preserve_packs_round_trip_and_report_ineligible() {
    // Call scalar_range before pack, verifying neither clears the other.
    let builder = new_builder(EDITION);
    unsafe {
        assert_eq!(
            tp_policy_builder_repertoire_scalar_range(builder, 0x2212, 0x2212),
            TP_STATUS_OK
        );
        assert_eq!(
            tp_policy_builder_repertoire_scalar_range(builder, 0x00B2, 0x00B3),
            TP_STATUS_OK
        );
        let pack = "latin-text@1";
        assert_eq!(
            tp_policy_builder_repertoire_pack(builder, pack.as_ptr(), pack.len()),
            TP_STATUS_OK
        );
        // Gate 4 rejection leaves builder unchanged.
        assert_eq!(
            tp_policy_builder_repertoire_scalar_range(builder, 0x0009, 0x0009),
            TP_STATUS_POLICY_ERROR
        );
        // Surrogate / reversed range rejected.
        assert_eq!(
            tp_policy_builder_repertoire_scalar_range(builder, 0x2213, 0x2212),
            TP_STATUS_POLICY_ERROR
        );
        assert_eq!(
            tp_policy_builder_repertoire_scalar_range(builder, 0xD800, 0xD800),
            TP_STATUS_POLICY_ERROR
        );
    }
    let (status, policy) = build_from(builder);
    assert_eq!(status, TP_STATUS_OK);
    let pin = pinned(policy);
    assert!(pin.contains(":latin-text@1+u00b2..u00b3+u2212:"), "{pin}");

    // tp_policy_settings_json lists packs then scalar spans.
    let mut len = 0usize;
    unsafe {
        assert_eq!(
            tp_policy_settings_json(policy, ptr::null_mut(), 0, &raw mut len),
            TP_STATUS_BUFFER_TOO_SMALL
        );
        let mut buf = vec![0u8; len];
        assert_eq!(
            tp_policy_settings_json(policy, buf.as_mut_ptr(), buf.len(), &raw mut len),
            TP_STATUS_OK
        );
        let json = std::str::from_utf8(buf.get(..len).unwrap_or_default()).unwrap_or_default();
        assert!(
            json.contains("\"repertoire\":[\"latin-text@1\",\"u00b2..u00b3\",\"u2212\"]"),
            "{json}"
        );
        tp_policy_free(policy);
        tp_policy_builder_free(builder);
    }

    // Parsing an ineligible scalar yields TP_POLICY_ERROR_INVALID_REPERTOIRE_SCALAR.
    let (pstatus, ppol, _msg, perr) =
        parse("tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+u0009:95ed0308097cd673");
    assert_eq!(pstatus, TP_STATUS_POLICY_ERROR);
    assert!(ppol.is_null());
    assert_eq!(perr.kind, TP_POLICY_ERROR_INVALID_REPERTOIRE_SCALAR);
    assert_eq!(tp_policy_error_is_unavailable(perr.kind), 0);
}

/// What one admission gives a caller: its status and, for a handle, the outcome, the record, the
/// accepted text and a refusal's findings with the checks left unrun.
type View = (
    TpStatus,
    Option<(TpOutcome, String, Option<Vec<u8>>, String)>,
);

/// The view of an admission's status and handle. Frees the handle.
fn admission_view(status: TpStatus, admission: *mut TpAdmission) -> View {
    if status != TP_STATUS_OK {
        assert!(admission.is_null(), "a failed admission leaves no handle");
        return (status, None);
    }
    // SAFETY: `admission` is live until freed below.
    let outcome = unsafe { tp_admission_outcome(admission) };
    let findings = read_sized_json(|b, c, l| {
        // SAFETY: As above; the buffer arguments follow the probe protocol.
        unsafe { tp_admission_findings_json(admission, b, c, l) }
    })
    .unwrap_or_default();
    let view = (
        outcome,
        admission_json(admission),
        accepted(admission),
        findings,
    );
    // SAFETY: Freed once.
    unsafe { tp_admission_free(admission) };
    (status, Some(view))
}

/// Admit `inputs` in one batch: the call's status and each input's status and view.
fn admit_batch(
    policy: *const TpPolicy,
    inputs: &[tp_input_t],
    options: &tp_options_t,
    keep_refused_text: bool,
) -> (TpStatus, Vec<View>) {
    let mut admissions = vec![ptr::dangling_mut::<TpAdmission>(); inputs.len()];
    let mut statuses = vec![u32::MAX; inputs.len()];
    // SAFETY: Every array has `inputs.len()` entries and outlives the call, and each entry
    // names memory that outlives it.
    let status = unsafe {
        tp_admit_many(
            policy,
            inputs.as_ptr(),
            inputs.len(),
            options,
            u8::from(keep_refused_text),
            admissions.as_mut_ptr(),
            statuses.as_mut_ptr(),
        )
    };
    let views = statuses
        .into_iter()
        .zip(admissions)
        .map(|(status, admission)| admission_view(status, admission))
        .collect();
    (status, views)
}

/// A batch entry for `text`.
fn entry(text: Text<'_>) -> tp_input_t {
    match text {
        Text::Bytes(encoding, bytes) => tp_input_t {
            encoding,
            ptr: bytes.as_ptr().cast(),
            len: bytes.len(),
        },
        Text::Units(units) => tp_input_t {
            encoding: TP_ENCODING_UTF16_NATIVE,
            ptr: units.as_ptr().cast(),
            len: units.len(),
        },
    }
}

#[test]
fn a_batch_admits_each_input_as_one_call_admits_it() {
    let policy = build(&[
        Set::Preset("prose@1"),
        Set::Limit(TP_UNIT_GRAPHEMES, None, Some(12)),
    ]);
    let units: Vec<u16> = "Hyvää päivää".encode_utf16().collect();
    let le: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let be: Vec<u8> = units.iter().flat_map(|unit| unit.to_be_bytes()).collect();
    let lone_surrogate = [0x61u16, 0xD800, 0x62];
    let over_cap = "a".repeat(65);
    // Units at an odd address: a misaligned pointer.
    let odd = [0u8; 8];
    let misaligned = tp_input_t {
        encoding: TP_ENCODING_UTF16_NATIVE,
        ptr: odd
            .as_ptr()
            .wrapping_add(usize::from(odd.as_ptr().align_offset(2) == 0))
            .cast(),
        len: 2,
    };
    let utf8 = |text: &'static str| entry(Text::Bytes(TP_ENCODING_UTF8, text.as_bytes()));
    let inputs = [
        utf8("Hyvää päivää"),
        utf8("a\r\nb"),
        utf8("e\u{301}"),
        utf8("a \u{301}"),
        utf8("a\u{202E}b"),
        utf8("kolmetoista merkkiä"),
        entry(Text::Bytes(TP_ENCODING_UTF8, b"ab\xffc")),
        entry(Text::Units(&lone_surrogate)),
        utf8(""),
        entry(Text::Bytes(TP_ENCODING_UTF8, over_cap.as_bytes())),
        entry(Text::Units(&units)),
        entry(Text::Bytes(TP_ENCODING_UTF16_LE, &le)),
        entry(Text::Bytes(TP_ENCODING_UTF16_BE, &be)),
        entry(Text::Bytes(TP_ENCODING_UTF16_LE, b"a\x00b")),
        // An empty input may have a null pointer, a nonempty one may not.
        tp_input_t {
            encoding: TP_ENCODING_UTF16_NATIVE,
            ptr: ptr::null(),
            len: 0,
        },
        tp_input_t {
            encoding: TP_ENCODING_UTF8,
            ptr: ptr::null(),
            len: 3,
        },
        entry(Text::Bytes(99, b"abc")),
        misaligned,
    ];
    let options = options_for(64);
    for keep in [false, true] {
        // Each input alone, through the call for its form.
        let alone: Vec<_> = inputs
            .iter()
            .map(|input| {
                let mut admission: *mut TpAdmission = ptr::dangling_mut();
                // SAFETY: Each entry names memory that outlives the call, or is null or
                // misaligned on purpose.
                let status = unsafe {
                    if input.encoding == TP_ENCODING_UTF16_NATIVE {
                        tp_admit_utf16(
                            policy,
                            input.ptr.cast(),
                            input.len,
                            &options,
                            u8::from(keep),
                            &raw mut admission,
                        )
                    } else {
                        tp_admit_bytes(
                            policy,
                            input.encoding,
                            input.ptr.cast(),
                            input.len,
                            &options,
                            u8::from(keep),
                            &raw mut admission,
                        )
                    }
                };
                admission_view(status, admission)
            })
            .collect();
        let (status, batch) = admit_batch(policy, &inputs, &options, keep);
        assert_eq!(status, TP_STATUS_OK);
        assert_eq!(batch, alone, "keep_refused_text {keep}");
        let statuses: Vec<TpStatus> = batch.iter().map(|(status, _)| *status).collect();
        assert_eq!(
            statuses.get(9..),
            Some(
                [
                    TP_STATUS_INPUT_TOO_LARGE,
                    TP_STATUS_OK,
                    TP_STATUS_OK,
                    TP_STATUS_OK,
                    TP_STATUS_OK,
                    TP_STATUS_OK,
                    TP_STATUS_INVALID_ARGUMENT,
                    TP_STATUS_INVALID_ARGUMENT,
                    TP_STATUS_INVALID_ARGUMENT,
                ]
                .as_slice()
            )
        );
        // A pass with and without repairs, and a refusal at every stage.
        let records: Vec<&str> = batch
            .iter()
            .filter_map(|(_, view)| view.as_ref().map(|(_, json, _, _)| json.as_str()))
            .collect();
        for stage in ["ingress", "repair", "candidate", "output"] {
            let at = format!("\"stage\":\"{stage}\"}},\"counts\"");
            assert!(records.iter().any(|json| json.contains(&at)), "{stage}");
        }
        assert!(records.iter().any(|json| json.contains("\"repairs\":[]")));
        assert!(records.iter().any(|json| json.contains("\"repairs\":[{")));
        if keep {
            assert!(records.iter().any(|json| json.contains("\"diagnostic\":{")));
        }
    }
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

#[test]
fn a_batch_fails_closed_on_what_its_inputs_share() {
    let policy = build(&[Set::Preset("prose@1")]);
    let options = options_for(64);
    let inputs = [
        entry(Text::Bytes(TP_ENCODING_UTF8, b"ok")),
        entry(Text::Bytes(TP_ENCODING_UTF8, b"fine")),
    ];
    let zeroed = tp_options_t { size: 0, ..options };
    // A shared argument that fails is every input's status, with no handle.
    let shared: [(
        *const TpPolicy,
        *const tp_input_t,
        *const tp_options_t,
        TpStatus,
    ); 4] = [
        (
            ptr::null(),
            inputs.as_ptr(),
            &options,
            TP_STATUS_INVALID_ARGUMENT,
        ),
        (policy, ptr::null(), &options, TP_STATUS_INVALID_ARGUMENT),
        (
            policy,
            inputs.as_ptr(),
            ptr::null(),
            TP_STATUS_INVALID_ARGUMENT,
        ),
        (policy, inputs.as_ptr(), &zeroed, TP_STATUS_INVALID_ARGUMENT),
    ];
    for (policy, inputs, options, want) in shared {
        let mut admissions = [ptr::dangling_mut::<TpAdmission>(); 2];
        let mut statuses = [u32::MAX; 2];
        // SAFETY: The arrays have two entries each; the null arguments are refused unread.
        let status = unsafe {
            tp_admit_many(
                policy,
                inputs,
                2,
                options,
                0,
                admissions.as_mut_ptr(),
                statuses.as_mut_ptr(),
            )
        };
        assert_eq!(status, want);
        assert_eq!(statuses, [want; 2]);
        assert_eq!(admissions, [ptr::null_mut(); 2]);
    }
    // An output array it cannot write: nothing written.
    let mut admissions = [ptr::dangling_mut::<TpAdmission>(); 2];
    let mut statuses = [u32::MAX; 3];
    let misaligned = statuses
        .as_mut_ptr()
        .cast::<u8>()
        .wrapping_add(1)
        .cast::<TpStatus>();
    for out_statuses in [ptr::null_mut(), misaligned] {
        // SAFETY: The handle array has two entries; the status array is refused unread.
        let status = unsafe {
            tp_admit_many(
                policy,
                inputs.as_ptr(),
                2,
                &options,
                0,
                admissions.as_mut_ptr(),
                out_statuses,
            )
        };
        assert_eq!(status, TP_STATUS_INVALID_ARGUMENT);
        assert_eq!(admissions, [ptr::dangling_mut::<TpAdmission>(); 2]);
    }
    assert_eq!(statuses, [u32::MAX; 3]);
    // An empty batch needs no arrays.
    // SAFETY: Nothing is read or written for a count of 0.
    let status = unsafe {
        tp_admit_many(
            policy,
            ptr::null(),
            0,
            &options,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    assert_eq!(status, TP_STATUS_OK);
    assert_eq!(
        admit_batch(policy, &[], &options, false),
        (TP_STATUS_OK, vec![])
    );
    // SAFETY: Freed once.
    unsafe { tp_policy_free(policy) };
}

#[cfg(feature = "experimental")]
#[test]
fn ffi_known_quadratic_review_locations_kept() {
    let options = options_for(1 << 20);
    let n_small = 2_000usize;
    let n_large = n_small * 8;
    for (label, pat) in [
        ("zwsp", "a\u{200B}b\n"),
        ("zwsp_mixed", "a\u{200B}\u{0430}\n"),
    ] {
        let small = pat.repeat(n_small);
        let large = pat.repeat(n_large);
        let run = |text: &str| {
            let mut best = std::time::Duration::MAX;
            for _ in 0..3 {
                let t0 = std::time::Instant::now();
                let (status, handle) = review_raw(
                    Some(TP_ENCODING_UTF8),
                    text.as_bytes(),
                    TP_MEDIUM_FILE,
                    100_000,
                    &options,
                );
                assert_eq!(status, TP_STATUS_OK);
                assert!(!handle.is_null());
                // SAFETY: `handle` came from `review_raw` with `TP_STATUS_OK`.
                unsafe { tp_review_free(handle) };
                let elapsed = t0.elapsed();
                if elapsed < best {
                    best = elapsed;
                }
            }
            best.as_secs_f64()
        };
        let t_small = run(&small);
        let t_large = run(&large);
        let ratio = t_large / t_small.max(1e-6);
        assert!(
            ratio < 16.0,
            "{label}: 8x kept locations via FFI took {ratio:.2}x ({t_small:.4}s -> {t_large:.4}s)"
        );
    }
}
