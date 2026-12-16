#![allow(clippy::panic, clippy::unwrap_used, clippy::indexing_slicing)]

#[allow(dead_code)]
#[path = "../../text-policy/src/json.rs"]
mod json;
use json::JcsValue;
#[allow(dead_code)]
#[path = "../../text-policy/src/sha256.rs"]
mod sha256;
use sha256::sha256_hex;

use text_policy::{Budget, Edition, Policy, PresetId, RuleId};
use text_policy_debugger::{
    DemoEngine, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, MAX_SPECIMEN_BYTES, MAX_SPECIMEN_UTF16_UNITS,
    demo_catalogue_json, wasm_abi,
};

const ZERO_SHA: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn parse_json(s: &str) -> JcsValue {
    // Use generous parse limits for large test responses
    JcsValue::parse_with_limits(
        s.as_bytes(),
        json::ParseLimits::new(8 * 1024 * 1024, 32, 65_536, 65_536),
    )
    .unwrap_or_else(|e| panic!("valid JSON response: {e:?}\nRAW={s}"))
}

fn envelope(req_id: &str, epoch: &str, op_json: &str) -> String {
    format!(
        "{{\"schema\":{{\"family\":\"text-policy-debugger\",\"major\":0,\"minor\":1,\"required_extensions\":[]}},\"request\":\"{req_id}\",\"worker_epoch\":\"{epoch}\",\"buffers\":[],\"operation\":{op_json}}}"
    )
}

fn try_register_bytes(
    engine: &mut DemoEngine,
    spec_id: &str,
    rev: &str,
    epoch: &str,
    bytes: &[u8],
) -> JcsValue {
    let digest = sha256_hex(bytes);
    let len = bytes.len();
    let req = envelope(
        &format!("reg-{spec_id}"),
        epoch,
        &format!(
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"{spec_id}\",\"revision\":\"{rev}\",\"kind\":\"bytes\",\"length\":{len},\"content_digest\":\"{digest}\",\"origin\":\"preset\",\"payload\":{{\"buffer\":{{\"id\":\"buf-{spec_id}\",\"byte_length\":{len},\"sha256\":\"{digest}\",\"residency\":\"host-copy\"}},\"serialization\":\"bytes\"}}}}}}"
        ),
    );
    let reply = engine.handle_json(&req, Some(bytes));
    parse_json(&reply.json)
}

fn register_bytes(
    engine: &mut DemoEngine,
    spec_id: &str,
    rev: &str,
    epoch: &str,
    bytes: &[u8],
) -> JcsValue {
    let v = try_register_bytes(engine, spec_id, rev, epoch, bytes);
    assert_eq!(
        v.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );
    v
}

fn register_u16(
    engine: &mut DemoEngine,
    spec_id: &str,
    rev: &str,
    epoch: &str,
    units: &[u16],
) -> JcsValue {
    let mut le_bytes = Vec::with_capacity(units.len() * 2);
    for &u in units {
        le_bytes.extend_from_slice(&u.to_le_bytes());
    }
    let digest = sha256_hex(&le_bytes);
    let ulen = units.len();
    let blen = le_bytes.len();
    let req = envelope(
        &format!("reg-{spec_id}"),
        epoch,
        &format!(
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"{spec_id}\",\"revision\":\"{rev}\",\"kind\":\"utf16-units\",\"length\":{ulen},\"content_digest\":\"{digest}\",\"origin\":\"preset\",\"payload\":{{\"buffer\":{{\"id\":\"buf-{spec_id}\",\"byte_length\":{blen},\"sha256\":\"{digest}\",\"residency\":\"host-copy\"}},\"serialization\":\"utf16-units-le\"}}}}}}"
        ),
    );
    let reply = engine.handle_json(&req, Some(&le_bytes));
    let v = parse_json(&reply.json);
    assert_eq!(
        v.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );
    v
}

/// The `result` object of a `compile-policy` reply.
fn compile_result(engine: &mut DemoEngine, operation: &str) -> JcsValue {
    let reply = parse_json(
        &engine
            .handle_json(&envelope("compile", "1", operation), None)
            .json,
    );
    assert_eq!(at(&reply, &["status"]).as_str(), Some("ok"), "{operation}");
    assert_eq!(
        at(&reply, &["operation", "op"]).as_str(),
        Some("compile-policy")
    );
    at(&reply, &["operation", "result"]).clone()
}

/// The `result` object of a `compile-policy` reply for a policy string.
fn compile_policy_string(engine: &mut DemoEngine, policy_string: &str) -> JcsValue {
    let input = JcsValue::String(policy_string.to_owned()).to_canonical_string();
    compile_result(
        engine,
        &format!("{{\"op\":\"compile-policy\",\"policy_string\":{input}}}"),
    )
}

/// The `result` object of a `compile-policy` reply for a draft.
fn compile_policy_draft(engine: &mut DemoEngine, draft: &str) -> JcsValue {
    compile_result(
        engine,
        &format!("{{\"op\":\"compile-policy\",\"draft\":{draft}}}"),
    )
}

/// The pinned string of a policy string, as the JSON string a run key names it by.
fn run_key_policy(engine: &mut DemoEngine, policy_string: &str) -> String {
    let res = compile_policy_string(engine, policy_string);
    let pinned = at(&res, &["policy", "pinned"]).as_str().unwrap();
    JcsValue::String(pinned.to_owned()).to_canonical_string()
}

fn provider_stub_json(edition_id: &str, edition_digest: &str) -> String {
    format!(
        "{{\"id\":\"text-policy-debugger\",\"adapter\":{{\"build_id\":\"{ZERO_SHA}\",\"artifact_sha256\":\"{ZERO_SHA}\"}},\"implementation\":{{\"name\":{{\"status\":\"known\",\"value\":\"text-policy-debugger\"}},\"version\":{{\"status\":\"known\",\"value\":\"0.1.0\"}},\"artifact_sha256\":{{\"status\":\"unknown\",\"reason\":\"test\"}}}},\"kind\":\"pinned-engine\",\"editions\":[{{\"id\":\"{edition_id}\",\"digest\":\"{edition_digest}\"}}],\"algorithms\":[]}}"
    )
}

fn default_core_budget_json(max_input: u64) -> String {
    let b = Budget::for_max_input(max_input);
    format!(
        "{{\"input_bytes\":\"{}\",\"output_bytes\":\"{}\",\"working_storage_bytes\":\"{}\",\"work\":\"{}\",\"optional_work\":\"{}\",\"optional_storage_bytes\":\"{}\"}}",
        b.input_bytes(),
        b.output_bytes(),
        b.working_storage_bytes(),
        b.work(),
        b.optional_work().unwrap(),
        b.optional_storage_bytes().unwrap(),
    )
}

#[test]
fn protocol_envelope_validation_and_fail_closed_errors() {
    let mut engine = DemoEngine::new();

    // 1. Bad minor version (!= 0.1)
    let bad_ver = "{\"schema\":{\"family\":\"text-policy-debugger\",\"major\":0,\"minor\":2,\"required_extensions\":[]},\"request\":\"r1\",\"worker_epoch\":\"1\",\"buffers\":[],\"operation\":{\"op\":\"capabilities\"}}";
    let res = parse_json(&engine.handle_json_only(bad_ver));
    let obj = res.as_object().unwrap();
    assert_eq!(obj.get("status").unwrap().as_str(), Some("error"));
    assert_eq!(
        obj.get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("unsupported-schema")
    );

    // 2. Unknown required_extensions
    let bad_ext = "{\"schema\":{\"family\":\"text-policy-debugger\",\"major\":0,\"minor\":1,\"required_extensions\":[\"future-shaper-v2\"]},\"request\":\"r2\",\"worker_epoch\":\"1\",\"buffers\":[],\"operation\":{\"op\":\"capabilities\"}}";
    let res = parse_json(&engine.handle_json_only(bad_ext));
    let obj = res.as_object().unwrap();
    assert_eq!(obj.get("status").unwrap().as_str(), Some("error"));
    assert_eq!(
        obj.get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("unsupported-capability")
    );

    // 3. Unknown operation / enum
    let bad_op = envelope("r3", "1", "{\"op\":\"invent-glyphs\"}");
    let res = parse_json(&engine.handle_json_only(&bad_op));
    assert_eq!(
        res.as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("invalid-request")
    );

    // 4. Oversized specimen (> 1 MiB bytes and > 524,288 u16 units)
    let over_bytes = MAX_SPECIMEN_BYTES + 1;
    let req_over_b = envelope(
        "r4",
        "1",
        &format!(
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"s-big\",\"revision\":\"1\",\"kind\":\"bytes\",\"length\":{over_bytes},\"origin\":\"file\",\"payload\":{{\"buffer\":{{\"id\":\"b1\",\"byte_length\":{over_bytes},\"residency\":\"host-copy\"}},\"serialization\":\"bytes\"}}}}}}"
        ),
    );
    let res = parse_json(&engine.handle_json_only(&req_over_b));
    assert_eq!(
        res.as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("resource-limit")
    );

    let over_u16 = MAX_SPECIMEN_UTF16_UNITS + 1;
    let over_u16_bytes = over_u16 * 2;
    let req_over_u = envelope(
        "r5",
        "1",
        &format!(
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"s-big-u\",\"revision\":\"1\",\"kind\":\"utf16-units\",\"length\":{over_u16},\"origin\":\"file\",\"payload\":{{\"buffer\":{{\"id\":\"b2\",\"byte_length\":{over_u16_bytes},\"residency\":\"host-copy\"}},\"serialization\":\"utf16-units-le\"}}}}}}"
        ),
    );
    let res = parse_json(&engine.handle_json_only(&req_over_u));
    assert_eq!(
        res.as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("resource-limit")
    );

    // 5. DebugBudget page_items > 256 rejected fail-closed
    let over_page = envelope(
        "r6",
        "1",
        &format!(
            "{{\"op\":\"read-value\",\"run\":{{\"run\":\"run-x\",\"worker_epoch\":\"1\"}},\"value\":\"v\",\"range\":{{\"value\":\"v\",\"space\":\"s\",\"start\":0,\"end\":1}},\"query\":\"q\",\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"100\",\"serialized_bytes\":\"1000\",\"events\":0,\"page_items\":{}}}}}",
            MAX_PAGE_ITEMS + 1
        ),
    );
    let res = parse_json(&engine.handle_json_only(&over_page));
    assert_eq!(
        res.as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("resource-limit")
    );

    // 6. Malformed JSON returns valid ResponseEnvelope error
    let res = parse_json(&engine.handle_json_only("{bad json"));
    assert_eq!(
        res.as_object().unwrap().get("status").unwrap().as_str(),
        Some("error")
    );
    assert_eq!(
        res.as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("invalid-request")
    );
}

#[test]
fn capabilities_and_dynamic_catalogue_match_text_policy() {
    let mut engine = DemoEngine::new();
    let req = envelope("cap-1", "1", "{\"op\":\"capabilities\"}");
    let res = parse_json(&engine.handle_json_only(&req));
    let op = res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap();
    let caps = op.get("capabilities").unwrap().as_object().unwrap();

    // Check catalogue matches standalone demo_catalogue_json()
    let cat_from_cap = caps.get("catalogue").unwrap();
    let cat_standalone = parse_json(&demo_catalogue_json().unwrap());
    assert_eq!(cat_from_cap, &cat_standalone);

    let cat_obj = cat_from_cap.as_object().unwrap();
    let members: Vec<&str> = cat_obj.entries().iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(members, ["packs", "presets", "rules"]);
    assert_eq!(
        cat_obj.get("packs").unwrap().as_array().unwrap().len(),
        text_policy::PackId::ALL.len()
    );
    // Each preset lists the rules it sets, as the library expands it.
    let presets = cat_obj.get("presets").unwrap().as_array().unwrap();
    assert_eq!(presets.len(), PresetId::ALL.len());
    for (entry, preset) in presets.iter().zip(PresetId::ALL) {
        assert_eq!(at(entry, &["id"]).as_str(), Some(preset.as_str()));
        let expansion = at(entry, &["expansion"]).as_object().unwrap();
        assert_eq!(expansion.len(), preset.expansion().len());
        for (rule, action) in preset.expansion() {
            assert_eq!(
                expansion.get(rule.as_str()).unwrap().as_str(),
                Some(action.as_str())
            );
        }
    }
    // Rules come in execution order, with no numeric priority.
    let rules = cat_obj.get("rules").unwrap().as_array().unwrap();
    let ids: Vec<&str> = rules
        .iter()
        .map(|r| at(r, &["id"]).as_str().unwrap())
        .collect();
    let execution_order: Vec<&str> = RuleId::ALL.iter().map(RuleId::as_str).collect();
    assert_eq!(ids, execution_order);
    for rule in rules {
        let members: Vec<&str> = rule
            .as_object()
            .unwrap()
            .entries()
            .iter()
            .map(|(k, _)| k.as_str())
            .filter(|k| *k != "repair_effect")
            .collect();
        assert_eq!(
            members,
            [
                "description",
                "doc_target",
                "examples",
                "id",
                "parameters",
                "summary",
                "supports_repair",
                "title"
            ]
        );
    }

    let cap_list = caps.get("capabilities").unwrap().as_array().unwrap();
    let find_cap = |id: &str| {
        cap_list
            .iter()
            .find(|c| c.as_object().unwrap().get("id").unwrap().as_str() == Some(id))
            .unwrap()
            .as_object()
            .unwrap()
    };

    assert_eq!(
        find_cap("anatomy").get("status").unwrap().as_str(),
        Some("available")
    );
    assert_eq!(
        find_cap("scalar-names").get("status").unwrap().as_str(),
        Some("available")
    );
    assert_eq!(
        find_cap("glyphs").get("status").unwrap().as_str(),
        Some("unavailable")
    );
    assert_eq!(
        find_cap("bidi").get("status").unwrap().as_str(),
        Some("unavailable")
    );
    assert_eq!(
        find_cap("nfkc").get("status").unwrap().as_str(),
        Some("unavailable")
    );
    assert_eq!(
        find_cap("stages").get("status").unwrap().as_str(),
        Some("available")
    );
    assert_eq!(
        find_cap("normalization").get("status").unwrap().as_str(),
        Some("available")
    );
    assert_eq!(
        find_cap("name-aliases").get("status").unwrap().as_str(),
        Some("unavailable")
    );
}

#[test]
fn inspect_anatomy_covers_hostile_multilingual_malformed_surrogates_and_10k_marks() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::U18_0_2026;
    let prov = provider_stub_json(ed.id(), ed.digest());

    // 1. Tiny hostile: Control 0x03 + invalid UTF-8 0xFF 0xFE (F07)
    let _ = register_bytes(&mut engine, "f07", "1", "1", b"\x03\xff\xfe");
    let op_f07 = |edition: &str, run: &str| {
        format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"{edition}\",\"key\":{{\"run\":\"{run}\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"f07\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-f07-r1-orig\",\"space\":\"space-f07-r1-orig\",\"start\":0,\"end\":3}},\"query\":\"q-f07\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        )
    };
    // An edition this build does not install is refused, never replaced by another.
    let refused = parse_json(&engine.handle_json_only(&envelope(
        "anat-absent",
        "1",
        &op_f07("u99.0.0-e99.0-cldr99-r1", "run-absent"),
    )));
    assert_eq!(at(&refused, &["status"]).as_str(), Some("error"));
    assert_eq!(
        at(&refused, &["error", "code"]).as_str(),
        Some("unsupported-capability")
    );
    assert_eq!(
        at(&refused, &["error", "message"]).as_str(),
        Some("edition u99.0.0-e99.0-cldr99-r1 is not installed in this build")
    );
    let insp_f07 = envelope("anat-f07", "1", &op_f07(ed.id(), "run-f07"));
    let res = parse_json(&engine.handle_json_only(&insp_f07));
    let frame = res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap();

    // Every evidence record names the edition whose data explains the range.
    for record in frame.get("evidence_records").unwrap().as_array().unwrap() {
        let references = at(record, &["references"]).as_array().unwrap();
        assert!(
            references.iter().any(|r| r.as_str() == Some(ed.id())),
            "{references:?}"
        );
    }

    let anat = frame.get("anatomy").unwrap().as_object().unwrap();
    assert_eq!(anat.get("status").unwrap().as_str(), Some("partial"));
    let items = anat
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("items")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(items.len(), 3);
    // Token 0: U+0003 control
    let t0 = items[0].as_object().unwrap();
    assert_eq!(
        t0.get("token")
            .unwrap()
            .as_object()
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("scalar")
    );
    let t0_props = t0.get("properties").unwrap().as_array().unwrap();
    let name_prop = t0_props
        .iter()
        .find(|p| p.as_object().unwrap().get("id").unwrap().as_str() == Some("name"))
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(
        name_prop.get("alias").unwrap().as_str(),
        Some("END OF TEXT")
    );
    // Token 1: invalid-unit [0xff]
    let t1 = items[1]
        .as_object()
        .unwrap()
        .get("token")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(t1.get("kind").unwrap().as_str(), Some("invalid-unit"));
    assert_eq!(
        t1.get("raw_units").unwrap().as_array().unwrap()[0].as_u64(),
        Some(0xff)
    );
    // Token 2: unexamined [2, 3)
    assert_eq!(
        items[2]
            .as_object()
            .unwrap()
            .get("token")
            .unwrap()
            .as_object()
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("unexamined")
    );
    // Grapheme space is partial-prefix
    let gspace = frame
        .get("spaces")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s.as_object().unwrap().get("unit").unwrap().as_str() == Some("grapheme"))
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(
        gspace
            .get("extent")
            .unwrap()
            .as_object()
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("partial-prefix")
    );

    // 2. Unpaired UTF-16 surrogate: [0x0041, 0xD800, 0x0042] (F04)
    let _ = register_u16(&mut engine, "f04", "1", "1", &[0x0041, 0xD800, 0x0042]);
    let insp_f04 = envelope(
        "anat-f04",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-f04\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"f04\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"native-utf16\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-f04-r1-orig\",\"space\":\"space-f04-r1-orig\",\"start\":0,\"end\":3}},\"query\":\"q-f04\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let res = parse_json(&engine.handle_json_only(&insp_f04));
    let items_f04 = res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("anatomy")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("items")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(items_f04.len(), 3);
    let tok1 = items_f04[1]
        .as_object()
        .unwrap()
        .get("token")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(tok1.get("kind").unwrap().as_str(), Some("invalid-unit"));
    assert_eq!(tok1.get("unit").unwrap().as_str(), Some("utf16-unit"));
    assert_eq!(
        tok1.get("raw_units").unwrap().as_array().unwrap()[0].as_u64(),
        Some(0xD800)
    );

    // 3. Arabic + ZWJ Emoji ("مَ👨‍👩‍👧")
    let arabic_emoji = "م\u{064e}\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    let _ = register_bytes(&mut engine, "ae", "1", "1", arabic_emoji.as_bytes());
    let ae_len = arabic_emoji.len();
    let insp_ae = envelope(
        "anat-ae",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-ae\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"ae\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-ae-r1-orig\",\"space\":\"space-ae-r1-orig\",\"start\":0,\"end\":{ae_len}}},\"query\":\"q-ae\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"10000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let res = parse_json(&engine.handle_json_only(&insp_ae));
    let frame_ae = res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(
        frame_ae
            .get("anatomy")
            .unwrap()
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("available")
    );
    // 2 grapheme clusters: "مَ" and "👨‍👩‍👧"
    assert_eq!(
        frame_ae.get("relations").unwrap().as_array().unwrap().len(),
        2
    );
    let first_props = frame_ae
        .get("anatomy")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("items")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_object()
        .unwrap()
        .get("properties")
        .unwrap()
        .as_array()
        .unwrap();
    let script_val = first_props
        .iter()
        .find(|p| p.as_object().unwrap().get("id").unwrap().as_str() == Some("script"))
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_str();
    assert_eq!(script_val, Some("Arab"));

    // 4. 10,000 combining marks: bounded paging (<= 256 items, <= 256 KiB) + op: "page"
    let mut marks = String::from("a");
    for _ in 0..10_000 {
        marks.push('\u{0301}');
    }
    let marks_len = marks.len();
    let _ = register_bytes(&mut engine, "marks10k", "1", "1", marks.as_bytes());
    let insp_10k = envelope(
        "anat-10k",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-10k\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"marks10k\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-10k\",\"space\":\"space-10k\",\"start\":0,\"end\":{marks_len}}},\"query\":\"q-10k\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"500000\",\"retained_bytes\":\"4194304\",\"serialized_bytes\":\"262144\",\"events\":0,\"page_items\":256}}}}"
        ),
    );
    let res = parse_json(&engine.handle_json_only(&insp_10k));
    let frame_10k = res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap();
    let page1 = frame_10k
        .get("anatomy")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap();
    let p1_items = page1.get("items").unwrap().as_array().unwrap();
    assert!(p1_items.len() <= MAX_PAGE_ITEMS);
    assert!(!p1_items.is_empty());
    let p1_bytes: usize = page1
        .get("serialized_bytes")
        .unwrap()
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(p1_bytes <= MAX_PAGE_BYTES);
    // All 10,001 scalars form 1 grapheme cluster!
    assert_eq!(
        frame_10k
            .get("relations")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // Fetch page 2 via op: "page"
    let p1_ref = page1.get("reference").unwrap();
    assert!(p1_ref.as_object().unwrap().get("next").is_some());
    let page2_req = envelope(
        "anat-10k-p2",
        "1",
        &format!(
            "{{\"op\":\"page\",\"run\":{{\"run\":\"run-10k\",\"worker_epoch\":\"1\"}},\"reference\":{},\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"262144\",\"events\":0,\"page_items\":256}}}}",
            p1_ref.to_canonical_string()
        ),
    );
    let res_p2 = parse_json(&engine.handle_json_only(&page2_req));
    let p2 = res_p2
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("page")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap();
    let p2_items = p2.get("items").unwrap().as_array().unwrap();
    assert!(p2_items.len() <= MAX_PAGE_ITEMS);
    assert!(!p2_items.is_empty());
    // Ensure page 2 starts strictly after page 1's last end
    let p1_last_end = p1_items
        .last()
        .unwrap()
        .as_object()
        .unwrap()
        .get("span")
        .unwrap()
        .as_object()
        .unwrap()
        .get("end")
        .unwrap()
        .as_u64()
        .unwrap();
    let p2_first_start = p2_items[0]
        .as_object()
        .unwrap()
        .get("span")
        .unwrap()
        .as_object()
        .unwrap()
        .get("start")
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(p2_first_start, p1_last_end);

    // 5. Tight-budget inspect-range on 10k combining marks stops cleanly with partial + unexamined tail
    let insp_10k_tight = envelope(
        "anat-10k-tight",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-10k-tight\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"marks10k\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-10k-t\",\"space\":\"space-10k-t\",\"start\":0,\"end\":{marks_len}}},\"query\":\"q-10k-t\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"10\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"262144\",\"events\":0,\"page_items\":256}}}}"
        ),
    );
    let tight_res = parse_json(&engine.handle_json_only(&insp_10k_tight));
    let tight_frame = tight_res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap();
    let tight_anat = tight_frame.get("anatomy").unwrap().as_object().unwrap();
    assert_eq!(tight_anat.get("status").unwrap().as_str(), Some("partial"));
    let tight_items = tight_anat
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("items")
        .unwrap()
        .as_array()
        .unwrap();
    let tight_last = tight_items.last().unwrap().as_object().unwrap();
    assert_eq!(
        tight_last
            .get("token")
            .unwrap()
            .as_object()
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("unexamined")
    );
    assert_eq!(
        tight_last
            .get("span")
            .unwrap()
            .as_object()
            .unwrap()
            .get("end")
            .unwrap()
            .as_u64(),
        u64::try_from(marks_len).ok()
    );
    let tight_spaces = tight_frame.get("spaces").unwrap().as_array().unwrap();
    assert_eq!(
        tight_spaces[1]
            .as_object()
            .unwrap()
            .get("extent")
            .unwrap()
            .as_object()
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("partial-prefix")
    );
}

fn pinned_of(result: &JcsValue) -> &str {
    at(result, &["policy", "pinned"]).as_str().unwrap()
}

fn label_of(result: &JcsValue) -> &str {
    at(result, &["policy", "label"]).as_str().unwrap()
}

#[test]
fn compile_policy_reads_policy_strings_and_reports_each_part() {
    let mut engine = DemoEngine::new();
    let ed = Edition::U18_0_2026;

    // A short form expands under the newest edition, and its pinned string reads back as itself.
    let short = "label@1:greek-limited@1+latin@1:graphemes=..80";
    let res = compile_policy_string(&mut engine, short);
    assert_eq!(at(&res, &["kind"]).as_str(), Some("compiled"));
    let pinned = pinned_of(&res).to_owned();
    assert_eq!(pinned, Policy::parse_or_expand(short, ed).unwrap().as_str());
    assert!(pinned.starts_with(&format!("tp1:{}:greek-limited@1+latin@1:", ed.id())));
    assert_eq!(compile_policy_string(&mut engine, &pinned), res);

    // The label, repertoire, limits, edition and BOM handling each have their own member.
    let policy = at(&res, &["policy"]);
    let members: Vec<&str> = policy
        .as_object()
        .unwrap()
        .entries()
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(
        members,
        [
            "bom",
            "edition",
            "label",
            "limits",
            "pinned",
            "repertoire",
            "rules"
        ]
    );
    assert_eq!(label_of(&res), "label@1");
    assert_eq!(
        at(policy, &["repertoire"]).to_canonical_string(),
        r#"{"mode":"packs","packs":["greek-limited@1","latin@1"]}"#
    );
    assert_eq!(
        at(policy, &["limits"]).to_canonical_string(),
        r#"{"graphemes":{"max":80}}"#
    );
    assert_eq!(at(policy, &["edition", "id"]).as_str(), Some(ed.id()));
    assert_eq!(
        at(policy, &["edition", "digest"]).as_str(),
        Some(ed.digest())
    );
    assert_eq!(at(policy, &["bom"]).as_str(), Some("text"));
    let rules = at(policy, &["rules"]).as_object().unwrap();
    assert_eq!(rules.len(), PresetId::LABEL_V1.expansion().len());

    // A refusal names the reader's error and the bytes that show it.
    let mut bad = pinned.clone();
    let last = if bad.ends_with('0') { "1" } else { "0" };
    bad.replace_range(bad.len() - 1.., last);
    let check_start = bad.len() - 16;
    let tp2 = pinned.replacen("tp1:", "tp2:", 1);
    let cases = [
        (bad.as_str(), "checksum-mismatch", check_start, bad.len()),
        (tp2.as_str(), "unsupported-version", 0, 3),
        (
            "tp1:u19.0.0-e19.0-cldr50-r1:any:0123456789abcdef",
            "unsupported-edition",
            4,
            27,
        ),
        (
            "label@1:latin@1+greek-limited@1:graphemes=..80",
            "noncanonical",
            16,
            31,
        ),
        (
            "prose@1:any:line-end-whitespace@1=repair",
            "redundant-setting",
            12,
            40,
        ),
        ("prose@1:greek-limited@1 latin@1", "invalid-syntax", 23, 24),
    ];
    for (input, code, start, end) in cases {
        let res = compile_policy_string(&mut engine, input);
        assert_eq!(at(&res, &["kind"]).as_str(), Some("invalid"), "{input}");
        assert_eq!(at(&res, &["code"]).as_str(), Some(code), "{input}");
        assert!(!at(&res, &["message"]).as_str().unwrap().is_empty());
        assert_eq!(at(&res, &["location", "unit"]).as_str(), Some("utf8-byte"));
        assert_eq!(
            at(&res, &["location", "start"]).as_u64(),
            Some(start as u64),
            "{input}"
        );
        assert_eq!(
            at(&res, &["location", "end"]).as_u64(),
            Some(end as u64),
            "{input}"
        );
    }

    // The operation takes a draft or a string, never both or neither.
    for op in [
        "{\"op\":\"compile-policy\"}".to_owned(),
        format!("{{\"op\":\"compile-policy\",\"draft\":{{}},\"policy_string\":\"{pinned}\"}}"),
    ] {
        let res = parse_json(&engine.handle_json_only(&envelope("both", "1", &op)));
        assert_eq!(at(&res, &["status"]).as_str(), Some("error"));
        assert_eq!(
            at(&res, &["error", "code"]).as_str(),
            Some("invalid-request")
        );
    }
}

#[test]
fn compile_policy_builds_drafts_and_labels_them_by_their_rules() {
    let mut engine = DemoEngine::new();
    let ed = Edition::U18_0_2026;

    // A preset with packs is the policy its short form spells.
    let prose = compile_policy_draft(
        &mut engine,
        r#"{"preset":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
    );
    assert_eq!(label_of(&prose), "prose@1");
    let short = compile_policy_string(&mut engine, "prose@1:latin@1");
    assert_eq!(pinned_of(&prose), pinned_of(&short));

    // An edit away from the preset is Custom; an edit back to its exact expansion is the preset.
    let edited = compile_policy_draft(
        &mut engine,
        r#"{"preset":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]},"rules":{"line-end-whitespace@1":"reject"}}"#,
    );
    assert_eq!(label_of(&edited), "Custom");
    let short = compile_policy_string(&mut engine, "prose@1:latin@1:line-end-whitespace@1=reject");
    assert_eq!(pinned_of(&edited), pinned_of(&short));
    let back = compile_policy_draft(
        &mut engine,
        r#"{"preset":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]},"rules":{"line-end-whitespace@1":"repair"}}"#,
    );
    assert_eq!(back, prose);
    let removed = compile_policy_draft(
        &mut engine,
        r#"{"preset":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]},"rules":{"cr@1":"permit"}}"#,
    );
    assert_eq!(label_of(&removed), "Custom");
    assert!(
        at(&removed, &["policy", "rules"])
            .as_object()
            .unwrap()
            .get("cr@1")
            .is_none()
    );

    // The same rules without a preset are the same policy.
    let rules: Vec<String> = PresetId::PROSE_V1
        .expansion()
        .iter()
        .map(|(rule, action)| format!("\"{rule}\":\"{action}\""))
        .collect();
    let spelled = compile_policy_draft(
        &mut engine,
        &format!(
            r#"{{"repertoire":{{"mode":"packs","packs":["latin@1"]}},"rules":{{{}}}}}"#,
            rules.join(",")
        ),
    );
    assert_eq!(spelled, prose);

    // Limits, BOM handling and the edition; an explicit zero bound stays, empty bounds go.
    let limited = compile_policy_draft(
        &mut engine,
        &format!(
            r#"{{"bom":"strip-encoded-signature","edition":"{}","limits":{{"bytes":{{"min":0}},"graphemes":{{"max":80}},"scalars":{{}}}},"repertoire":{{"mode":"unrestricted"}}}}"#,
            ed.id()
        ),
    );
    assert_eq!(label_of(&limited), "Custom");
    let policy = at(&limited, &["policy"]);
    assert_eq!(
        at(policy, &["limits"]).to_canonical_string(),
        r#"{"bytes":{"min":0},"graphemes":{"max":80}}"#
    );
    assert_eq!(
        at(policy, &["bom"]).as_str(),
        Some("strip-encoded-signature")
    );
    assert_eq!(
        at(policy, &["repertoire"]).to_canonical_string(),
        r#"{"mode":"unrestricted"}"#
    );
    let short = compile_policy_string(&mut engine, "any:bom=strip,bytes=0..,graphemes=..80");
    assert_eq!(pinned_of(&limited), pinned_of(&short));

    for (draft, code) in [
        (
            r#"{"repertoire":{"mode":"packs","packs":[]}}"#,
            "empty-packs",
        ),
        (
            r#"{"repertoire":{"mode":"unrestricted"},"rules":{"bidi-controls@1":"repair"}}"#,
            "no-repair",
        ),
        (r#"{"preset":"prose@1"}"#, "missing-repertoire"),
        (
            r#"{"limits":{"bytes":{"max":4,"min":5}},"repertoire":{"mode":"unrestricted"}}"#,
            "conflicting-limits",
        ),
        (
            r#"{"repertoire":{"mode":"unrestricted"},"rules":{"nothing@1":"reject"}}"#,
            "unknown-id",
        ),
        (
            r#"{"preset":"custom@1","repertoire":{"mode":"unrestricted"}}"#,
            "unknown-id",
        ),
        (
            r#"{"repertoire":{"mode":"unrestricted"},"rules":{"emoji@1":"off"}}"#,
            "invalid-value",
        ),
        (
            r#"{"edition":"u19.0.0-e19.0-cldr50-r1","repertoire":{"mode":"unrestricted"}}"#,
            "unsupported-edition",
        ),
        (
            r#"{"field":null,"repertoire":{"mode":"unrestricted"}}"#,
            "unknown-member",
        ),
        ("[]", "wrong-type"),
    ] {
        let res = compile_policy_draft(&mut engine, draft);
        assert_eq!(at(&res, &["kind"]).as_str(), Some("invalid"), "{draft}");
        assert_eq!(at(&res, &["code"]).as_str(), Some(code), "{draft}");
        assert!(!at(&res, &["message"]).as_str().unwrap().is_empty());
    }
}

#[test]
fn a_run_names_its_policy_by_the_pinned_string() {
    let mut engine = DemoEngine::new();
    let ed = Edition::U18_0_2026;
    let prov = provider_stub_json(ed.id(), ed.digest());
    let cb = default_core_budget_json(4096);
    register_bytes(
        &mut engine,
        "named",
        "1",
        "1",
        "note\u{200b}book".as_bytes(),
    );
    let mut evaluate = |policy: &str| {
        parse_json(&engine.handle_json_only(&envelope(
            "eval-named",
            "1",
            &format!(
                "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-named\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"named\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy},\"core_budget\":{cb},\"report_options\":{{}}}}}}"
            ),
        )))
    };

    // An engine that never compiled the policy reads it from the pinned string, and the frame
    // names the policy by the same string.
    let pinned = Policy::parse_or_expand("prose@1:any", ed).unwrap();
    let res = evaluate(&JcsValue::String(pinned.as_str().to_owned()).to_canonical_string());
    assert_eq!(at(&res, &["status"]).as_str(), Some("ok"));
    let evaluation = &at(&res, &["operation", "frame", "evaluations"])
        .as_array()
        .unwrap()[0];
    assert_eq!(
        at(evaluation, &["key", "policy"]).as_str(),
        Some(pinned.as_str())
    );

    // Only the pinned string names a policy: not a short form or a policy object.
    for policy in [
        "\"prose@1:any\"".to_owned(),
        format!("{{\"pinned\":\"{}\"}}", pinned.as_str()),
    ] {
        let res = evaluate(&policy);
        assert_eq!(at(&res, &["status"]).as_str(), Some("error"), "{policy}");
        assert_eq!(
            at(&res, &["error", "code"]).as_str(),
            Some("invalid-request")
        );
    }
}

#[test]
fn evaluate_pass_refuse_incomplete_and_report_options_isolation() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::U18_0_2026;
    let prov = provider_stub_json(ed.id(), ed.digest());

    let policy_ident = run_key_policy(&mut engine, "prose@1:latin@1");

    // 1. Pass with repairs: "a\r\ne\u{0301}" -> "a\n\u{00e9}" (CRLF -> LF, many-to-one e + U+0301 -> U+00E9)
    let pass_input = b"a\r\ne\xcc\x81"; // bytes: 0..1 'a', 1..3 "\r\n", 3..6 "e\u{0301}"
    let _ = register_bytes(&mut engine, "pass-1", "1", "1", pass_input);
    let cb = default_core_budget_json(65_536);

    let eval_req = envelope(
        "eval-pass",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-pass\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"pass-1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{\"counts\":true,\"findings\":64,\"observations\":16,\"refused_candidate\":true,\"edit_map\":true}}}}}}"
        ),
    );
    let eval_reply = engine.handle_json(&eval_req, None);
    let eval_json = parse_json(&eval_reply.json);
    let frame = eval_json
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap();

    // Explicit evaluate non-requested stages notice
    assert_eq!(
        frame
            .get("stages")
            .unwrap()
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("not-requested")
    );
    let ev_res = frame.get("evaluations").unwrap().as_array().unwrap()[0]
        .as_object()
        .unwrap();
    let core_pass = ev_res
        .get("core")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(core_pass.get("kind").unwrap().as_str(), Some("pass"));
    let _accepted_val_id = core_pass.get("accepted").unwrap().as_str().unwrap();
    // Outbound buffer carries exact accepted UTF-8 bytes "a\né"
    let acc_buf = eval_reply
        .buffers
        .iter()
        .find(|b| b.id == "buf-run-pass-accepted")
        .unwrap();
    assert_eq!(acc_buf.bytes, "a\n\u{00e9}".as_bytes());

    // Repair ledger has 2 records (cr@1 and non-nfc@1)
    let ledger = frame.get("ledgers").unwrap().as_array().unwrap()[0]
        .as_object()
        .unwrap();
    assert_eq!(ledger.get("items").unwrap().as_array().unwrap().len(), 2);

    // 2. ReportOptions isolation check: compare mandatory_work + ledger + accepted bytes
    let eval_min_req = envelope(
        "eval-min",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-min\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"pass-1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{\"counts\":false,\"findings\":0,\"observations\":0,\"refused_candidate\":false,\"edit_map\":false}}}}}}"
        ),
    );
    let min_reply = engine.handle_json(&eval_min_req, None);
    let min_json = parse_json(&min_reply.json);
    let min_ev = min_json
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("evaluations")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_object()
        .unwrap();
    let full_work = ev_res
        .get("usage")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("mandatory_work")
        .unwrap()
        .as_str();
    let min_work = min_ev
        .get("usage")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("mandatory_work")
        .unwrap()
        .as_str();
    assert_eq!(full_work, min_work);
    assert_eq!(
        min_reply
            .buffers
            .iter()
            .find(|b| b.id == "buf-run-min-accepted")
            .unwrap()
            .bytes,
        acc_buf.bytes
    );

    // Filtered observations omit plain ASCII space/LF while keeping engine-detected special scalars
    let _ = register_bytes(
        &mut engine,
        "obs-prose",
        "1",
        "1",
        format!("{}note\u{200b}book\u{00a0}end", "word \n".repeat(120)).as_bytes(),
    );
    let obs_req = envelope(
        "eval-obs-filtered",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-obs-filtered\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"obs-prose\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{\"counts\":true,\"findings\":64,\"observations\":64,\"exclude_plain_whitespace\":true,\"refused_candidate\":false,\"edit_map\":false}}}}}}"
        ),
    );
    let obs_reply = engine.handle_json(&obs_req, None);
    let obs_json = parse_json(&obs_reply.json);
    let obs_report = obs_json
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("metadata")
        .unwrap()
        .as_object()
        .unwrap()
        .get("report")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(
        obs_report
            .get("observations_state")
            .unwrap()
            .as_object()
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("complete")
    );
    assert_eq!(
        obs_report.get("omitted_observations").unwrap().as_u64(),
        Some(0)
    );
    let obs_scalars: Vec<Option<u64>> = obs_report
        .get("observations")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            o.as_object()
                .unwrap()
                .get("scalar")
                .and_then(|v| v.as_u64())
        })
        .collect();
    assert_eq!(obs_scalars, vec![Some(0x200b), Some(0x00a0)]);

    // 3. Refuse with candidate + attribution (unclosed RLO: F01)
    let _ = register_bytes(&mut engine, "f01", "1", "1", "\u{202e}txt.exe".as_bytes());
    let ref_req = envelope(
        "eval-refuse",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-refuse\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"f01\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{\"counts\":true,\"findings\":64,\"observations\":0,\"refused_candidate\":true,\"edit_map\":true}}}}}}"
        ),
    );
    let ref_reply = engine.handle_json(&ref_req, None);
    let ref_json = parse_json(&ref_reply.json);
    let ref_core = ref_json
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("evaluations")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_object()
        .unwrap()
        .get("core")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(ref_core.get("kind").unwrap().as_str(), Some("refuse"));
    assert_eq!(
        ref_core
            .get("refusal")
            .unwrap()
            .as_object()
            .unwrap()
            .get("target")
            .unwrap()
            .as_object()
            .unwrap()
            .get("id")
            .unwrap()
            .as_str(),
        Some("bidi-controls@1")
    );
    assert_eq!(
        ref_core
            .get("candidate")
            .unwrap()
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("available")
    );

    // 4. Tight budget -> Incomplete(Work)
    let tight_budget = "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"working_storage_bytes\":\"65536\",\"work\":\"1\",\"optional_work\":\"0\",\"optional_storage_bytes\":\"0\"}";
    let inc_req = envelope(
        "eval-inc",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-inc\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"pass-1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{tight_budget},\"report_options\":{{}}}}}}"
        ),
    );
    let inc_raw = engine.handle_json_only(&inc_req);
    let inc_res = parse_json(&inc_raw);
    let inc_core = inc_res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap_or_else(|| panic!("expected operation in inc_res, got: {inc_raw}"))
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("evaluations")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_object()
        .unwrap()
        .get("core")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(inc_core.get("kind").unwrap().as_str(), Some("incomplete"));
    assert_eq!(inc_core.get("exhaustion").unwrap().as_str(), Some("work"));

    // 5. Release run -> subsequent read-value returns released-run
    let rel_req = envelope(
        "rel-1",
        "1",
        "{\"op\":\"release-run\",\"run\":{\"run\":\"run-pass\",\"worker_epoch\":\"1\"}}",
    );
    let rel_res = parse_json(&engine.handle_json_only(&rel_req));
    assert_eq!(
        rel_res.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );
    let post_rel_req = envelope(
        "rv-rel",
        "1",
        "{\"op\":\"read-value\",\"run\":{\"run\":\"run-pass\",\"worker_epoch\":\"1\"},\"value\":\"val-run-pass-accepted\",\"range\":{\"value\":\"val-run-pass-accepted\",\"space\":\"space-run-pass-accepted\",\"start\":0,\"end\":1},\"query\":\"q-rv-rel\",\"budget\":{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}",
    );
    let post_rel = parse_json(&engine.handle_json_only(&post_rel_req));
    assert_eq!(
        post_rel
            .as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("released-run")
    );

    // 6. read-value on run-min
    let read_req = envelope(
        "rv-1",
        "1",
        "{\"op\":\"read-value\",\"run\":{\"run\":\"run-min\",\"worker_epoch\":\"1\"},\"value\":\"val-run-min-accepted\",\"range\":{\"value\":\"val-run-min-accepted\",\"space\":\"space-run-min-accepted\",\"start\":0,\"end\":4},\"query\":\"q-rv\",\"budget\":{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}",
    );
    let rv_reply = engine.handle_json(&read_req, None);
    let rv_json = parse_json(&rv_reply.json);
    assert_eq!(
        rv_json.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );
    assert_eq!(rv_reply.buffers.len(), 1);
    assert_eq!(rv_reply.buffers[0].bytes, "a\n\u{00e9}".as_bytes());
}

#[test]
#[allow(unsafe_code)]
fn native_c_abi_smoke() {
    // Verify C-ABI handle lifecycle & catalogue export without unsafe leaks
    unsafe {
        assert_eq!(wasm_abi::demo_abi_version(), 1);
        let mut needed = 0usize;
        let st = wasm_abi::demo_catalogue_json(std::ptr::null_mut(), 0, &mut needed);
        assert_eq!(st, wasm_abi::DEMO_STATUS_BUFFER_TOO_SMALL);
        assert!(needed > 100);
        let mut buf = vec![0u8; needed];
        let st2 = wasm_abi::demo_catalogue_json(buf.as_mut_ptr(), buf.len(), &mut needed);
        assert_eq!(st2, wasm_abi::DEMO_STATUS_OK);
        let cat_str = std::str::from_utf8(&buf[..needed]).unwrap();
        let _ = parse_json(cat_str);

        let handle = wasm_abi::demo_engine_new();
        assert!(!handle.is_null());
        let req = envelope("abi-cap", "1", "{\"op\":\"capabilities\"}");
        let st3 =
            wasm_abi::demo_handle_request(handle, req.as_ptr(), req.len(), std::ptr::null(), 0);
        assert_eq!(st3, wasm_abi::DEMO_STATUS_OK);
        let rptr = wasm_abi::demo_response_ptr(handle);
        let rlen = wasm_abi::demo_response_len(handle);
        assert!(!rptr.is_null() && rlen > 0);
        let rbytes = std::slice::from_raw_parts(rptr, rlen);
        let rjson = parse_json(std::str::from_utf8(rbytes).unwrap());
        assert_eq!(
            rjson.as_object().unwrap().get("status").unwrap().as_str(),
            Some("ok")
        );
        wasm_abi::demo_engine_free(handle);
    }
}

#[test]
fn read_value_large_specimen_exact_serialized_bytes_and_tiny_budget_rejection() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::U18_0_2026;
    let prov = provider_stub_json(ed.id(), ed.digest());

    let policy_ident = run_key_policy(&mut engine, "prose@1:latin@1");

    let big_len = 300_000usize;
    let big_bytes = vec![b'a'; big_len];
    let _ = register_bytes(&mut engine, "big", "1", "1", &big_bytes);
    let cb = "{\"input_bytes\":\"1048576\",\"output_bytes\":\"1048576\",\"working_storage_bytes\":\"1048576\",\"work\":\"2000000\",\"optional_work\":\"2000000\",\"optional_storage_bytes\":\"1048576\"}";
    let eval_req = envelope(
        "eval-big",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-big\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"big\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{}}}}}}"
        ),
    );
    let ev_res = parse_json(&engine.handle_json_only(&eval_req));
    assert_eq!(
        ev_res.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );

    // 1. read-value on >= 262_144-byte specimen stays <= MAX_PAGE_BYTES and serialized_bytes == page_json.len()
    let rv1_req = envelope(
        "rv-big-1",
        "1",
        &format!(
            "{{\"op\":\"read-value\",\"run\":{{\"run\":\"run-big\",\"worker_epoch\":\"1\"}},\"value\":\"val-run-big-accepted\",\"range\":{{\"value\":\"val-run-big-accepted\",\"space\":\"space-run-big-accepted\",\"start\":0,\"end\":{big_len}}},\"query\":\"q-big-1\",\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"1048576\",\"serialized_bytes\":\"262144\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let rv1_reply = engine.handle_json(&rv1_req, None);
    let rv1_json = parse_json(&rv1_reply.json);
    assert_eq!(
        rv1_json
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("ok")
    );
    let rv1_ev_records = rv1_json
        .as_object()
        .unwrap()
        .get("evidence_records")
        .unwrap()
        .as_array()
        .unwrap();
    assert!(rv1_ev_records.iter().any(
        |e| e.as_object().unwrap().get("id").and_then(|v| v.as_str()) == Some("ev-read-value-1")
    ));
    let rv1_page = rv1_json
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("page")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap();
    let rv1_page_obj = rv1_page.as_object().unwrap();
    let sbytes: usize = rv1_page_obj
        .get("serialized_bytes")
        .unwrap()
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(sbytes <= MAX_PAGE_BYTES);
    assert_eq!(sbytes, rv1_page.to_canonical_string().len());
    let rv1_ref = rv1_page_obj.get("reference").unwrap().as_object().unwrap();
    assert!(rv1_ref.get("next").is_some());
    assert_eq!(
        rv1_ref
            .get("total")
            .unwrap()
            .as_object()
            .unwrap()
            .get("value")
            .unwrap()
            .as_str(),
        Some("2")
    );
    assert_eq!(rv1_reply.buffers.len(), 1);
    assert_eq!(rv1_reply.buffers[0].bytes.len(), MAX_PAGE_BYTES);

    // Second chunk completes the range
    let rv2_req = envelope(
        "rv-big-2",
        "1",
        &format!(
            "{{\"op\":\"read-value\",\"run\":{{\"run\":\"run-big\",\"worker_epoch\":\"1\"}},\"value\":\"val-run-big-accepted\",\"range\":{{\"value\":\"val-run-big-accepted\",\"space\":\"space-run-big-accepted\",\"start\":{MAX_PAGE_BYTES},\"end\":{big_len}}},\"query\":\"q-big-2\",\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"1048576\",\"serialized_bytes\":\"262144\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let rv2_reply = engine.handle_json(&rv2_req, None);
    let rv2_json = parse_json(&rv2_reply.json);
    let rv2_ref = rv2_json
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("page")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("reference")
        .unwrap()
        .as_object()
        .unwrap();
    assert!(rv2_ref.get("next").is_none());
    assert_eq!(
        rv2_ref
            .get("total")
            .unwrap()
            .as_object()
            .unwrap()
            .get("value")
            .unwrap()
            .as_str(),
        Some("1")
    );
    assert_eq!(rv2_reply.buffers[0].bytes.len(), big_len - MAX_PAGE_BYTES);

    // 2. Tiny serialized_bytes rejected cleanly on read-value
    let rv_tiny = envelope(
        "rv-tiny",
        "1",
        "{\"op\":\"read-value\",\"run\":{\"run\":\"run-big\",\"worker_epoch\":\"1\"},\"value\":\"val-run-big-accepted\",\"range\":{\"value\":\"val-run-big-accepted\",\"space\":\"space-run-big-accepted\",\"start\":0,\"end\":10},\"query\":\"q-tiny\",\"budget\":{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"64\",\"events\":0,\"page_items\":64}}",
    );
    let rv_tiny_res = parse_json(&engine.handle_json_only(&rv_tiny));
    assert_eq!(
        rv_tiny_res
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("error")
    );
    assert_eq!(
        rv_tiny_res
            .as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("resource-limit")
    );

    // 3. op: "page" for repair-records and anatomy emit evidence_records & reject tiny serialized_bytes
    let _ = register_bytes(&mut engine, "rep-p", "1", "1", "a\r\ne\u{0301}".as_bytes());
    let eval_rep = envelope(
        "eval-rep-p",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-rep-p\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"rep-p\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{}}}}}}"
        ),
    );
    let eval_rep_res = parse_json(&engine.handle_json_only(&eval_rep));
    let ledger_ref = eval_rep_res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("ledgers")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_object()
        .unwrap()
        .get("reference")
        .unwrap()
        .to_canonical_string();

    let page_rep_ok = envelope(
        "pg-rep-ok",
        "1",
        &format!(
            "{{\"op\":\"page\",\"run\":{{\"run\":\"run-rep-p\",\"worker_epoch\":\"1\"}},\"reference\":{ledger_ref},\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let page_rep_json = parse_json(&engine.handle_json_only(&page_rep_ok));
    let rep_ev_recs = page_rep_json
        .as_object()
        .unwrap()
        .get("evidence_records")
        .unwrap()
        .as_array()
        .unwrap();
    assert!(rep_ev_recs.iter().any(
        |e| e.as_object().unwrap().get("id").and_then(|v| v.as_str()) == Some("ev-eval-core")
    ));
    let rep_page = page_rep_json
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("page")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap();
    let rep_sb: usize = rep_page
        .as_object()
        .unwrap()
        .get("serialized_bytes")
        .unwrap()
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(rep_sb, rep_page.to_canonical_string().len());

    let page_rep_tiny = envelope(
        "pg-rep-tiny",
        "1",
        &format!(
            "{{\"op\":\"page\",\"run\":{{\"run\":\"run-rep-p\",\"worker_epoch\":\"1\"}},\"reference\":{ledger_ref},\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"64\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let page_rep_tiny_json = parse_json(&engine.handle_json_only(&page_rep_tiny));
    assert_eq!(
        page_rep_tiny_json
            .as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("resource-limit")
    );

    // Anatomy page evidence_records check
    let insp_req = envelope(
        "anat-pg",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-anat-pg\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"rep-p\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-rep-p\",\"space\":\"space-rep-p\",\"start\":0,\"end\":5}},\"query\":\"q-anat-pg\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let insp_json = parse_json(&engine.handle_json_only(&insp_req));
    let anat_ref = insp_json
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("anatomy")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("reference")
        .unwrap()
        .to_canonical_string();
    let page_anat_ok = envelope(
        "pg-anat-ok",
        "1",
        &format!(
            "{{\"op\":\"page\",\"run\":{{\"run\":\"run-anat-pg\",\"worker_epoch\":\"1\"}},\"reference\":{anat_ref},\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let page_anat_json = parse_json(&engine.handle_json_only(&page_anat_ok));
    let anat_ev_recs = page_anat_json
        .as_object()
        .unwrap()
        .get("evidence_records")
        .unwrap()
        .as_array()
        .unwrap();
    assert!(anat_ev_recs.iter().any(
        |e| e.as_object().unwrap().get("id").and_then(|v| v.as_str()) == Some("ev-anatomy-1")
    ));
    assert!(
        anat_ev_recs
            .iter()
            .any(|e| e.as_object().unwrap().get("id").and_then(|v| v.as_str()) == Some("ev-nfc-1"))
    );
}

#[test]
fn immutable_specimen_id_revision_rejects_conflict_and_preserves_digest() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::U18_0_2026;
    let prov = provider_stub_json(ed.id(), ed.digest());

    // 1. Initial registration succeeds
    let first = register_bytes(&mut engine, "imm-1", "1", "1", b"alpha");
    assert_eq!(
        first.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );

    // 2. Identical re-registration is idempotent
    let idem = register_bytes(&mut engine, "imm-1", "1", "1", b"alpha");
    assert_eq!(
        idem.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );

    // 3. Conflicting bytes under same (id, revision) fail closed
    let conflict_bytes = try_register_bytes(&mut engine, "imm-1", "1", "1", b"beta!");
    assert_eq!(
        conflict_bytes
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("error")
    );
    assert_eq!(
        conflict_bytes
            .as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("invalid-request")
    );

    // 4. Conflicting kind under same (id, revision) fails closed
    let u16_bytes = b"a\0b\0";
    let u16_digest = sha256_hex(u16_bytes);
    let conflict_kind_req = envelope(
        "reg-u16-conflict",
        "1",
        &format!(
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"imm-1\",\"revision\":\"1\",\"kind\":\"utf16-units\",\"length\":2,\"content_digest\":\"{u16_digest}\",\"origin\":\"direct-entry\",\"payload\":{{\"buffer\":{{\"id\":\"buf-u16-c\",\"byte_length\":4,\"sha256\":\"{u16_digest}\",\"residency\":\"host-copy\"}},\"serialization\":\"utf16-units-le\"}}}}}}"
        ),
    );
    let conflict_kind = parse_json(&engine.handle_json(&conflict_kind_req, Some(u16_bytes)).json);
    assert_eq!(
        conflict_kind
            .as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("invalid-request")
    );

    // 5. Verify ("imm-1", "1") still contains original b"alpha" under an independent policy run
    let policy_ident = run_key_policy(&mut engine, "prose@1:latin@1");
    let cb = "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"working_storage_bytes\":\"65536\",\"work\":\"100000\",\"optional_work\":\"100000\",\"optional_storage_bytes\":\"65536\"}";

    let eval_imm = envelope(
        "eval-imm",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-imm\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"imm-1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{}}}}}}"
        ),
    );
    let imm_reply = engine.handle_json(&eval_imm, None);
    let acc = imm_reply
        .buffers
        .iter()
        .find(|b| b.id == "buf-run-imm-accepted")
        .unwrap();
    assert_eq!(acc.bytes, b"alpha");
}

#[test]
fn policy_cache_cap_and_optional_report_states() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::U18_0_2026;
    let prov = provider_stub_json(ed.id(), ed.digest());
    let _ = register_bytes(&mut engine, "p-spec", "1", "1", b"hello");

    // 1. Exercise resolve_policy_for_run across 70 distinct policies (> MAX_RETAINED_POLICIES=64)
    // Compile in a separate engine so `engine.resolve_policy_for_run` experiences cache misses & eviction.
    let mut compiler_engine = DemoEngine::new();
    let cb = "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"working_storage_bytes\":\"65536\",\"work\":\"100000\",\"optional_work\":\"100000\",\"optional_storage_bytes\":\"65536\"}";
    for i in 0..70u64 {
        let max_bytes = 100 + i;
        let pol_ident = run_key_policy(&mut compiler_engine, &format!("any:bytes=..{max_bytes}"));
        let eval_req = envelope(
            &format!("eval-pol-{i}"),
            "1",
            &format!(
                "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-pol-{i}\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"p-spec\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol_ident},\"core_budget\":{cb},\"report_options\":{{}}}}}}"
            ),
        );
        let res = parse_json(&engine.handle_json_only(&eval_req));
        assert_eq!(
            res.as_object().unwrap().get("status").unwrap().as_str(),
            Some("ok")
        );
    }

    // 2. Zero optional budget with refused_candidate=true reports incomplete candidate and non-established ev-eval-opt
    let pol0_ident = run_key_policy(&mut engine, "any:bidi-controls@1=reject");
    let _ = register_bytes(
        &mut engine,
        "f01-opt",
        "1",
        "1",
        "\u{202e}txt.exe".as_bytes(),
    );
    let zero_opt_cb = "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"working_storage_bytes\":\"65536\",\"work\":\"100000\",\"optional_work\":\"0\",\"optional_storage_bytes\":\"0\"}";
    let opt_req = envelope(
        "eval-zero-opt",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-zero-opt\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"f01-opt\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol0_ident},\"core_budget\":{zero_opt_cb},\"report_options\":{{\"counts\":true,\"findings\":64,\"observations\":0,\"refused_candidate\":true,\"edit_map\":true}}}}}}"
        ),
    );
    let opt_json = parse_json(&engine.handle_json_only(&opt_req));
    let opt_frame = opt_json
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap();
    let cand = opt_frame.get("evaluations").unwrap().as_array().unwrap()[0]
        .as_object()
        .unwrap()
        .get("core")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("candidate")
        .unwrap()
        .as_object()
        .unwrap();
    assert_ne!(cand.get("status").unwrap().as_str(), Some("not-requested"));
    if cand.get("status").unwrap().as_str() != Some("available") {
        let ev_opt = opt_frame
            .get("evidence_records")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                e.as_object().unwrap().get("id").and_then(|v| v.as_str()) == Some("ev-eval-opt")
            })
            .unwrap()
            .as_object()
            .unwrap();
        assert_ne!(
            ev_opt.get("claim_support").unwrap().as_str(),
            Some("established")
        );
    }
}

#[test]
fn inspect_range_flood_does_not_evict_retained_evaluation_run_and_read_value_refreshes_lru() {
    let mut engine = DemoEngine::new();
    let cats =
        parse_json(&engine.handle_json_only(&envelope("cats", "1", "{\"op\":\"capabilities\"}")));
    let ed = cats
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("capabilities")
        .unwrap()
        .as_object()
        .unwrap()
        .get("provider")
        .unwrap()
        .as_object()
        .unwrap()
        .get("editions")
        .unwrap()
        .as_array()
        .unwrap()
        .first()
        .unwrap()
        .as_object()
        .unwrap();
    let prov = provider_stub_json(
        ed.get("id").unwrap().as_str().unwrap(),
        ed.get("digest").unwrap().as_str().unwrap(),
    );

    register_bytes(&mut engine, "spec-lru", "1", "1", b"Cafe\xcc\x81");
    let pol_ident = run_key_policy(&mut engine, "prose@1:any");
    let cb = default_core_budget_json(4096);

    let eval_req = |run_id: &str| {
        envelope(
            run_id,
            "1",
            &format!(
                "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"{run_id}\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"spec-lru\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol_ident},\"core_budget\":{cb},\"report_options\":{{\"counts\":true,\"refused_candidate\":true,\"edit_map\":true,\"findings\":16,\"observations\":16}}}}}}"
            ),
        )
    };

    // Primary evaluate run-1-1
    let r1 = parse_json(&engine.handle_json_only(&eval_req("run-1-1")));
    assert_eq!(
        r1.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );
    let frame1 = r1
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap();
    let acc_val = frame1
        .get("values")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v.as_object().unwrap().get("role").unwrap().as_str() == Some("accepted"))
        .unwrap()
        .as_object()
        .unwrap();
    let acc_val_id = acc_val.get("id").unwrap().as_str().unwrap();
    let acc_space_id = acc_val.get("primary_space").unwrap().as_str().unwrap();

    // Flood 40 inspect-range runs (> MAX_RETAINED_RUNS=32): must NEVER evict run-1-1
    for i in 1..=40 {
        let req = envelope(
            &format!("anat-req-{i}"),
            "1",
            &format!(
                "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"anat-1-{i}\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"spec-lru\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-spec-lru-1-orig\",\"space\":\"space-spec-lru-1-orig-utf8-raw\",\"start\":0,\"end\":6}},\"query\":\"q-{i}\",\"lenses\":[\"scalars\",\"graphemes\"],\"budget\":{{\"work\":\"4096\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":32}}}}"
            ),
        );
        let anat_res = parse_json(&engine.handle_json_only(&req));
        assert_eq!(
            anat_res
                .as_object()
                .unwrap()
                .get("status")
                .unwrap()
                .as_str(),
            Some("ok")
        );
    }

    let rv_req = |qid: &str, run_id: &str| {
        envelope(
            qid,
            "1",
            &format!(
                "{{\"op\":\"read-value\",\"run\":{{\"run\":\"{run_id}\",\"worker_epoch\":\"1\"}},\"value\":\"val-{run_id}-accepted\",\"range\":{{\"value\":\"val-{run_id}-accepted\",\"space\":\"space-{run_id}-accepted\",\"start\":0,\"end\":1}},\"query\":\"q-{qid}\",\"budget\":{{\"work\":\"4096\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":32}}}}"
            ),
        )
    };
    let _ = (acc_val_id, acc_space_id);

    let p_after_anat = parse_json(&engine.handle_json_only(&rv_req("rv-anat", "run-1-1")));
    assert_eq!(
        p_after_anat
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("ok")
    );

    // Fill remaining 31 evaluation slots (run-1-2..=run-1-32), refresh run-1-1 via read-value, then add run-1-33
    for i in 2..=32 {
        let r = parse_json(&engine.handle_json_only(&eval_req(&format!("run-1-{i}"))));
        assert_eq!(
            r.as_object().unwrap().get("status").unwrap().as_str(),
            Some("ok")
        );
    }
    let p_refresh = parse_json(&engine.handle_json_only(&rv_req("rv-refresh", "run-1-1")));
    assert_eq!(
        p_refresh
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("ok")
    );
    let r33 = parse_json(&engine.handle_json_only(&eval_req("run-1-33")));
    assert_eq!(
        r33.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );

    // run-1-1 stayed alive (LRU refreshed), while untouched run-1-2 was evicted
    let p_kept = parse_json(&engine.handle_json_only(&rv_req("rv-kept", "run-1-1")));
    assert_eq!(
        p_kept.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );
    let r2_evicted = parse_json(&engine.handle_json_only(&rv_req("rv-r2", "run-1-2")));
    assert_eq!(
        r2_evicted
            .as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("released-run")
    );
}

#[test]
fn inspect_anatomy_resume_malformed_scans_past_errors_under_shared_bound_while_evaluation_stops_strictly()
 {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::U18_0_2026;
    let prov = provider_stub_json(ed.id(), ed.digest());

    // 1. UTF-8 multi-malformation: `61 FF 62 C3 28` => a[FF]b[C3](
    let payload = b"\x61\xff\x62\xc3\x28";
    let _ = register_bytes(&mut engine, "mal-e1", "1", "1", payload);
    let insp_req = envelope(
        "anat-mal-e1",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-mal-e1\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"mal-e1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{\"display_scan\":\"resume-malformed\"}}}},\"range\":{{\"value\":\"val-mal-e1-r1-orig\",\"space\":\"space-mal-e1-r1-orig\",\"start\":0,\"end\":5}},\"query\":\"q-mal-e1\",\"lenses\":[\"anatomy\",\"grapheme\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let res = parse_json(&engine.handle_json_only(&insp_req));
    let items = res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("anatomy")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("items")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(
        items.len(),
        5,
        "all 5 segments scanned: a, [FF], b, [C3], ("
    );
    let token_kinds: Vec<(&str, u64, u64)> = items
        .iter()
        .map(|it| {
            let obj = it.as_object().unwrap();
            let span = obj.get("span").unwrap().as_object().unwrap();
            let kind = obj
                .get("token")
                .unwrap()
                .as_object()
                .unwrap()
                .get("kind")
                .unwrap()
                .as_str()
                .unwrap();
            (
                kind,
                span.get("start").unwrap().as_u64().unwrap(),
                span.get("end").unwrap().as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        token_kinds,
        vec![
            ("scalar", 0, 1),
            ("invalid-unit", 1, 2),
            ("scalar", 2, 3),
            ("invalid-unit", 3, 4),
            ("scalar", 4, 5),
        ]
    );
    let lp_name = items[4]
        .as_object()
        .unwrap()
        .get("properties")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p.as_object().unwrap().get("id").unwrap().as_str() == Some("name"))
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("name")
        .unwrap()
        .as_str();
    assert_eq!(lp_name, Some("LEFT PARENTHESIS"));

    // Admission evaluation STILL stops strictly at first invalid byte [1, 2)
    let pol_ident = run_key_policy(&mut engine, "prose@1:any");
    let cb = default_core_budget_json(65536);
    let eval_req = envelope(
        "eval-mal-e1",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-eval-mal\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"mal-e1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol_ident},\"core_budget\":{cb},\"report_options\":{{\"counts\":true,\"findings\":16,\"observations\":64,\"refused_candidate\":false,\"edit_map\":false}}}}}}"
        ),
    );
    let eval_res = parse_json(&engine.handle_json_only(&eval_req));
    let ref_core = eval_res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("evaluations")
        .unwrap()
        .as_array()
        .unwrap()[0]
        .as_object()
        .unwrap()
        .get("core")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(ref_core.get("kind").unwrap().as_str(), Some("refuse"));
    let refusal = ref_core.get("refusal").unwrap().as_object().unwrap();
    assert_eq!(
        refusal.get("class").unwrap().as_str(),
        Some("invalid-encoding")
    );
    let ref_span = refusal
        .get("attribution")
        .unwrap()
        .as_object()
        .unwrap()
        .get("source")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(ref_span.get("start").unwrap().as_u64(), Some(1));
    assert_eq!(ref_span.get("end").unwrap().as_u64(), Some(2));

    // 2. UTF-16LE bytes with two unpaired surrogates + valid tail + tiny work budget yielding unexamined
    let utf16_mal: Vec<u8> = [0x41u16, 0xD800u16, 0x42u16, 0xDC00u16, 0x43u16]
        .iter()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let _ = register_bytes(&mut engine, "mal-u16", "1", "1", &utf16_mal);
    let insp_u16 = envelope(
        "anat-u16",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-u16-mal\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"mal-u16\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-16le\"}},\"provider\":{prov},\"analysis_options\":{{\"display_scan\":\"resume-malformed\"}}}},\"range\":{{\"value\":\"val-mal-u16-r1-orig\",\"space\":\"space-mal-u16-r1-orig\",\"start\":0,\"end\":10}},\"query\":\"q-u16\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let res_u16 = parse_json(&engine.handle_json_only(&insp_u16));
    let u16_items = res_u16
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("anatomy")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("items")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(u16_items.len(), 5);
    assert_eq!(
        u16_items[4]
            .as_object()
            .unwrap()
            .get("token")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code_point")
            .unwrap()
            .as_u64(),
        Some(0x43)
    );

    let insp_u16_tiny = envelope(
        "anat-u16-tiny",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-u16-tiny\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"mal-u16\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-16le\"}},\"provider\":{prov},\"analysis_options\":{{\"display_scan\":\"resume-malformed\"}}}},\"range\":{{\"value\":\"val-mal-u16-r1-orig\",\"space\":\"space-mal-u16-r1-orig\",\"start\":0,\"end\":10}},\"query\":\"q-u16-t\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"3\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let res_tiny = parse_json(&engine.handle_json_only(&insp_u16_tiny));
    let tiny_items = res_tiny
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("anatomy")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("items")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(
        tiny_items
            .last()
            .unwrap()
            .as_object()
            .unwrap()
            .get("token")
            .unwrap()
            .as_object()
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("unexamined")
    );

    // 4. Windowed resume-malformed slices directly at [start, end) on 32 KiB payload
    let mut big_buf = vec![b'a'; 32768];
    big_buf[24000] = 0x03;
    let _ = register_bytes(&mut engine, "win-32k", "1", "1", &big_buf);
    let win_req = envelope(
        "anat-win",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-win-32k\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"win-32k\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{\"display_scan\":\"resume-malformed\"}}}},\"range\":{{\"value\":\"val-win-32k-r1-orig\",\"space\":\"space-win-32k-r1-orig\",\"start\":23998,\"end\":24003}},\"query\":\"q-win\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":16}}}}"
        ),
    );
    let win_res = parse_json(&engine.handle_json_only(&win_req));
    let win_items = win_res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("frame")
        .unwrap()
        .as_object()
        .unwrap()
        .get("anatomy")
        .unwrap()
        .as_object()
        .unwrap()
        .get("value")
        .unwrap()
        .as_object()
        .unwrap()
        .get("items")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(win_items.len(), 5);
    assert_eq!(
        win_items[2]
            .as_object()
            .unwrap()
            .get("token")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code_point")
            .unwrap()
            .as_u64(),
        Some(0x03)
    );

    // 3. Invalid analysis_options.display_scan value fails closed
    let bad_scan = envelope(
        "anat-bad-scan",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-bad-scan\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"mal-e1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{\"display_scan\":\"bogus\"}}}},\"range\":{{\"value\":\"val-mal-e1-r1-orig\",\"space\":\"space-mal-e1-r1-orig\",\"start\":0,\"end\":5}},\"query\":\"q-bad\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let bad_res = parse_json(&engine.handle_json_only(&bad_scan));
    assert_eq!(
        bad_res
            .as_object()
            .unwrap()
            .get("error")
            .unwrap()
            .as_object()
            .unwrap()
            .get("code")
            .unwrap()
            .as_str(),
        Some("invalid-request")
    );
}

fn at<'a>(value: &'a JcsValue, path: &[&str]) -> &'a JcsValue {
    path.iter().fold(value, |v, key| {
        v.as_object()
            .and_then(|o| o.get(key))
            .unwrap_or_else(|| panic!("missing {key} in {path:?}"))
    })
}

#[test]
fn findings_and_observations_cut_at_their_caps_report_truncated() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::U18_0_2026;
    let prov = provider_stub_json(ed.id(), ed.digest());
    let policy_ident = run_key_policy(&mut engine, "prose@1:latin@1");
    let cb = default_core_budget_json(65_536);

    // 300 right-to-left overrides, each refused by the direction-control rule, the
    // invisible-character rule and the Latin pack, and each an observation: more than the
    // debugger's caps of 64 findings and 256 observations.
    let text = "a\u{202e}".repeat(300);
    let _ = register_bytes(&mut engine, "many-rlo", "1", "1", text.as_bytes());
    let req = envelope(
        "eval-many-rlo",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-many-rlo\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"many-rlo\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{\"counts\":true,\"findings\":64,\"observations\":256,\"exclude_plain_whitespace\":true,\"refused_candidate\":true,\"edit_map\":true}}}}}}"
        ),
    );
    let res = parse_json(&engine.handle_json_only(&req));
    let report = at(&res, &["operation", "frame", "metadata", "report"]);

    assert_eq!(
        at(report, &["findings_state", "kind"]).as_str(),
        Some("truncated")
    );
    let findings = at(report, &["findings"]).as_array().unwrap();
    assert_eq!(findings.len(), 64);
    assert_eq!(at(report, &["omitted_findings"]).as_u64(), Some(900 - 64));

    assert_eq!(
        at(report, &["observations_state", "kind"]).as_str(),
        Some("truncated")
    );
    assert_eq!(at(report, &["observations"]).as_array().unwrap().len(), 256);
    assert_eq!(
        at(report, &["omitted_observations"]).as_u64(),
        Some(300 - 256)
    );

    // A list cut at its cap cannot establish the optional report's claims.
    let records = at(&res, &["operation", "frame", "evidence_records"])
        .as_array()
        .unwrap();
    let optional = records
        .iter()
        .find(|r| at(r, &["id"]).as_str() == Some("ev-eval-opt"))
        .unwrap();
    assert_eq!(at(optional, &["claim_support"]).as_str(), Some("partial"));
}
