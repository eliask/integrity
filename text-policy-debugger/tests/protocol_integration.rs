#![allow(clippy::panic, clippy::unwrap_used, clippy::indexing_slicing)]

#[allow(dead_code)]
#[path = "../../text-policy/src/json.rs"]
mod json;
use json::JcsValue;

use text_policy::{Edition, Options, Policy, PresetId, RuleId};
use text_policy_debugger::{
    DemoEngine, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, MAX_SPECIMEN_BYTES, MAX_SPECIMEN_UTF16_UNITS,
    demo_catalogue_json, wasm_abi,
};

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
        "{{\"schema\":{{\"family\":\"text-policy-debugger\",\"major\":0,\"minor\":5}},\"request\":\"{req_id}\",\"worker_epoch\":\"{epoch}\",\"operation\":{op_json}}}"
    )
}

fn try_register_bytes(
    engine: &mut DemoEngine,
    spec_id: &str,
    rev: &str,
    epoch: &str,
    bytes: &[u8],
) -> JcsValue {
    let len = bytes.len();
    let req = envelope(
        &format!("reg-{spec_id}"),
        epoch,
        &format!(
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"{spec_id}\",\"revision\":\"{rev}\",\"kind\":\"bytes\",\"length\":{len}}}}}"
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
    let ulen = units.len();
    let req = envelope(
        &format!("reg-{spec_id}"),
        epoch,
        &format!(
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"{spec_id}\",\"revision\":\"{rev}\",\"kind\":\"utf16-units\",\"length\":{ulen}}}}}"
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

fn core_options_json(options: Options) -> String {
    format!(
        "{{\"input_bytes\":\"{}\",\"output_bytes\":\"{}\",\"storage_bytes\":\"{}\"}}",
        options.input_bytes(),
        options.output_bytes(),
        options.storage_bytes(),
    )
}

fn default_core_options_json(max_input: u64) -> String {
    core_options_json(Options::for_max_input(max_input))
}

#[test]
fn protocol_envelope_validation_and_fail_closed_errors() {
    let mut engine = DemoEngine::new();

    // 1. The previous minor version, 0.2, is refused.
    let bad_ver = "{\"schema\":{\"family\":\"text-policy-debugger\",\"major\":0,\"minor\":2},\"request\":\"r1\",\"worker_epoch\":\"1\",\"operation\":{\"op\":\"capabilities\"}}";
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
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"s-big\",\"revision\":\"1\",\"kind\":\"bytes\",\"length\":{over_bytes}}}}}"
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
    let req_over_u = envelope(
        "r5",
        "1",
        &format!(
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"s-big-u\",\"revision\":\"1\",\"kind\":\"utf16-units\",\"length\":{over_u16}}}}}"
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
            "{{\"op\":\"read-value\",\"run\":\"run-x\",\"value\":\"v\",\"range\":{{\"value\":\"v\",\"space\":\"s\",\"start\":0,\"end\":1}},\"budget\":{{\"retained_bytes\":\"100\",\"serialized_bytes\":\"1000\",\"page_items\":{}}}}}",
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
    assert_eq!(
        members,
        [
            "checks",
            "packs",
            "presets",
            "reasons",
            "review_reasons",
            "rules"
        ]
    );
    assert_eq!(
        cat_obj.get("packs").unwrap().as_array().unwrap().len(),
        text_policy::PackId::ALL.len()
    );
    // Each preset lists the rules it sets, as the library expands it.
    let presets = cat_obj.get("presets").unwrap().as_array().unwrap();
    assert_eq!(presets.len(), PresetId::ALL.len());
    for (entry, preset) in presets.iter().zip(PresetId::ALL) {
        let expected_bom = match preset.bom() {
            text_policy::BomMode::Text => "text",
            text_policy::BomMode::StripEncodedSignature => "strip",
            _ => "unknown",
        };
        assert_eq!(at(entry, &["bom"]).as_str(), Some(expected_bom));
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
                "next_step",
                "summary",
                "supports_repair",
                "title"
            ]
        );
    }

    // Every other refusal reason, with the library's explanation and next step.
    let reasons = cat_obj.get("reasons").unwrap().as_array().unwrap();
    let limit_max = reasons
        .iter()
        .find(|r| at(r, &["id"]).as_str() == Some("limit:max"))
        .unwrap();
    assert_eq!(
        at(limit_max, &["next_step"]).as_str(),
        Some(
            text_policy::catalogue::explain("limit:max")
                .unwrap()
                .next_step
        )
    );

    // Every review@1 reason, with the library's explanation and next step.
    let review_reasons = cat_obj.get("review_reasons").unwrap().as_array().unwrap();
    assert_eq!(
        review_reasons.len(),
        text_policy::inspection::review::Reason::ALL.len()
    );
    for (entry, reason) in review_reasons
        .iter()
        .zip(text_policy::inspection::review::Reason::ALL)
    {
        let text = text_policy::catalogue::review_reason(*reason);
        assert_eq!(at(entry, &["id"]).as_str(), Some(text.id));
        assert_eq!(at(entry, &["explanation"]).as_str(), Some(text.explanation));
        assert_eq!(at(entry, &["next_step"]).as_str(), Some(text.next_step));
    }

    // The caps every evaluation passes back, which text-policy gives the largest specimen.
    let core_options = caps.get("core_options").unwrap();
    assert_eq!(
        core_options.to_canonical_string(),
        default_core_options_json(MAX_SPECIMEN_BYTES as u64)
    );
}

#[test]
fn inspect_anatomy_covers_hostile_multilingual_malformed_surrogates_and_10k_marks() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::U18_0_2026;

    // 1. Tiny hostile: Control 0x03 + invalid UTF-8 0xFF 0xFE (F07)
    let _ = register_bytes(&mut engine, "f07", "1", "1", b"\x03\xff\xfe");
    let op_f07 = |edition: &str, run: &str| {
        format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"{edition}\",\"key\":{{\"run\":\"{run}\",\"specimen\":{{\"id\":\"f07\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-f07-r1-orig\",\"space\":\"space-f07-r1-orig\",\"start\":0,\"end\":3}},\"budget\":{{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":64}}}}"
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
    // 2. Unpaired UTF-16 surrogate: [0x0041, 0xD800, 0x0042] (F04)
    let _ = register_u16(&mut engine, "f04", "1", "1", &[0x0041, 0xD800, 0x0042]);
    let insp_f04 = envelope(
        "anat-f04",
        "1",
        "{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{\"run\":\"run-f04\",\"specimen\":{\"id\":\"f04\",\"revision\":\"1\"},\"interpretation\":{\"kind\":\"native-utf16\"},\"analysis_options\":{}},\"range\":{\"value\":\"val-f04-r1-orig\",\"space\":\"space-f04-r1-orig\",\"start\":0,\"end\":3},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":64}}",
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
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-ae\",\"specimen\":{{\"id\":\"ae\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-ae-r1-orig\",\"space\":\"space-ae-r1-orig\",\"start\":0,\"end\":{ae_len}}},\"budget\":{{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":64}}}}"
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

    // 4. 10,000 combining marks: one bounded page (<= 256 items, <= 256 KiB)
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
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-10k\",\"specimen\":{{\"id\":\"marks10k\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-10k\",\"space\":\"space-10k\",\"start\":0,\"end\":{marks_len}}},\"budget\":{{\"retained_bytes\":\"4194304\",\"serialized_bytes\":\"262144\",\"page_items\":256}}}}"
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
    assert_eq!(p1_items.len(), MAX_PAGE_ITEMS);
    let p1_json = frame_10k.get("anatomy").unwrap().to_canonical_string();
    assert!(p1_json.len() <= MAX_PAGE_BYTES);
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
    // 5. A tight retained-bytes budget stops inspect-range on 10k combining marks cleanly, with
    // a partial result and an unexamined tail
    let insp_10k_tight = envelope(
        "anat-10k-tight",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"run-10k-tight\",\"specimen\":{{\"id\":\"marks10k\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-10k-t\",\"space\":\"space-10k-t\",\"start\":0,\"end\":{marks_len}}},\"budget\":{{\"retained_bytes\":\"256\",\"serialized_bytes\":\"262144\",\"page_items\":256}}}}"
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
    let short = "label@1:greek-text@1+latin-text@1:graphemes=..80";
    let res = compile_policy_string(&mut engine, short);
    assert_eq!(at(&res, &["kind"]).as_str(), Some("compiled"));
    let pinned = pinned_of(&res).to_owned();
    assert_eq!(pinned, Policy::parse_or_expand(short, ed).unwrap().as_str());
    assert!(pinned.starts_with(&format!("tp1:{}:greek-text@1+latin-text@1:", ed.id())));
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
    // A length limit changes the preset, as text-inspect labels it.
    assert_eq!(label_of(&res), "label@1, modified");
    assert_eq!(
        at(policy, &["repertoire"]).to_canonical_string(),
        r#"{"mode":"packs","packs":["greek-text@1","latin-text@1"]}"#
    );
    assert_eq!(
        at(policy, &["limits"]).to_canonical_string(),
        r#"{"graphemes":{"max":80}}"#
    );
    assert_eq!(at(policy, &["edition"]).as_str(), Some(ed.id()));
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
            "tp1:u19.0.0-e19.0-cldr50-r1:any:c6815be1306675fc",
            "unsupported-edition",
            4,
            27,
        ),
        (
            "label@1:latin-text@1+latin-text@1:graphemes=..80",
            "duplicate",
            21,
            33,
        ),
        (
            "prose@1:any:line-end-whitespace@1=repair",
            "redundant-setting",
            12,
            40,
        ),
        (
            "prose@1:greek-text@1 latin-text@1",
            "invalid-syntax",
            20,
            21,
        ),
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
        r#"{"preset":"prose@1","repertoire":{"mode":"packs","packs":["latin-text@1"]}}"#,
    );
    assert_eq!(label_of(&prose), "prose@1");
    let short = compile_policy_string(&mut engine, "prose@1:latin-text@1");
    assert_eq!(pinned_of(&prose), pinned_of(&short));

    // A few edits away from the preset are that preset, modified; an edit back to its exact
    // expansion is the preset.
    let edited = compile_policy_draft(
        &mut engine,
        r#"{"preset":"prose@1","repertoire":{"mode":"packs","packs":["latin-text@1"]},"rules":{"line-end-whitespace@1":"reject"}}"#,
    );
    assert_eq!(label_of(&edited), "prose@1, modified");
    let short = compile_policy_string(
        &mut engine,
        "prose@1:latin-text@1:line-end-whitespace@1=reject",
    );
    assert_eq!(pinned_of(&edited), pinned_of(&short));
    let back = compile_policy_draft(
        &mut engine,
        r#"{"preset":"prose@1","repertoire":{"mode":"packs","packs":["latin-text@1"]},"rules":{"line-end-whitespace@1":"repair"}}"#,
    );
    assert_eq!(back, prose);
    let removed = compile_policy_draft(
        &mut engine,
        r#"{"preset":"prose@1","repertoire":{"mode":"packs","packs":["latin-text@1"]},"rules":{"cr@1":"permit"}}"#,
    );
    assert_eq!(label_of(&removed), "prose@1, modified");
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
            r#"{{"repertoire":{{"mode":"packs","packs":["latin-text@1"]}},"rules":{{{}}}}}"#,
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
    assert_eq!(
        label_of(&limited),
        "Length only (at most 80 graphemes, at least 0 bytes)"
    );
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

    // A policy that matches no preset says what it checks.
    for (draft, label) in [
        (
            r#"{"repertoire":{"mode":"unrestricted"}}"#,
            "No field restrictions",
        ),
        (
            r#"{"limits":{"graphemes":{"max":40,"min":1}},"repertoire":{"mode":"unrestricted"}}"#,
            "Length only (1 to 40 graphemes)",
        ),
        (
            r#"{"repertoire":{"mode":"packs","packs":["latin-text@1"]}}"#,
            "Writing systems only (latin-text@1)",
        ),
        (
            r#"{"repertoire":{"mode":"packs","packs":["latin-text@1"]},"rules":{"bidi-controls@1":"reject","invisibles@1":"reject"}}"#,
            "Selected checks (2 rules, latin-text@1)",
        ),
    ] {
        assert_eq!(
            label_of(&compile_policy_draft(&mut engine, draft)),
            label,
            "{draft}"
        );
    }

    for (draft, code) in [
        (
            r#"{"repertoire":{"mode":"packs","packs":[]}}"#,
            "empty-packs",
        ),
        (
            r#"{"repertoire":{"mode":"unrestricted"},"rules":{"bidi-controls@1":"repair"}}"#,
            "no-repair",
        ),
        (r#"{"repertoire":{"packs":[]}}"#, "invalid-value"),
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
fn compile_policy_supports_scalar_additions_and_warnings() {
    let mut engine = DemoEngine::new();
    let res = compile_policy_string(&mut engine, "prose@1:latin-text@1+u0430+u2160..u216f");
    assert_eq!(at(&res, &["kind"]).as_str(), Some("compiled"));
    let rep = at(&res, &["policy", "repertoire"]);
    assert_eq!(at(rep, &["mode"]).as_str(), Some("packs"));
    let scalars = at(rep, &["scalars"]).as_array().unwrap();
    assert_eq!(scalars.len(), 2);
    assert_eq!(scalars[0].as_str(), Some("u0430"));
    assert_eq!(scalars[1].as_str(), Some("u2160..u216f"));
    let warnings = at(&res, &["policy", "repertoireWarnings"])
        .as_array()
        .unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| at(w, &["kind"]).as_str() == Some("foreign-script-letter"))
    );
    assert!(
        warnings
            .iter()
            .any(|w| at(w, &["kind"]).as_str() == Some("compatibility-decomposition"))
    );
    assert_eq!(
        compile_policy_draft(
            &mut engine,
            r#"{"preset":"prose@1","repertoire":{"mode":"packs","packs":["latin-text@1"],"scalars":["u0430","u2160..u216f"]}}"#
        ),
        res
    );
    let bare = compile_policy_draft(
        &mut engine,
        r#"{"repertoire":{"mode":"scalars","scalars":["u0030..u0039"]}}"#,
    );
    assert_eq!(at(&bare, &["kind"]).as_str(), Some("compiled"));
    assert_eq!(
        at(&bare, &["policy", "repertoire", "mode"]).as_str(),
        Some("scalars")
    );
    let bad = compile_policy_string(&mut engine, "latin-text@1+u037e");
    assert_eq!(at(&bad, &["kind"]).as_str(), Some("invalid"));
    assert_eq!(
        at(&bad, &["code"]).as_str(),
        Some("invalid-repertoire-scalar")
    );
}

#[test]
fn a_run_names_its_policy_by_the_pinned_string() {
    let mut engine = DemoEngine::new();
    let ed = Edition::U18_0_2026;
    let cb = default_core_options_json(4096);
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
                "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-named\",\"specimen\":{{\"id\":\"named\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy},\"core_options\":{cb},\"report_options\":{{}}}}}}"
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
fn evaluate_pass_refuse_capacity_stop_and_report_options_isolation() {
    let mut engine = DemoEngine::new();

    let policy_ident = run_key_policy(&mut engine, "prose@1:latin-text@1");

    // 1. Pass with repairs: "a\r\ne\u{0301}" -> "a\n\u{00e9}" (CRLF -> LF, many-to-one e + U+0301 -> U+00E9)
    let pass_input = b"a\r\ne\xcc\x81"; // bytes: 0..1 'a', 1..3 "\r\n", 3..6 "e\u{0301}"
    let _ = register_bytes(&mut engine, "pass-1", "1", "1", pass_input);
    let cb = default_core_options_json(65_536);

    let eval_req = envelope(
        "eval-pass",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-pass\",\"specimen\":{{\"id\":\"pass-1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{cb},\"report_options\":{{\"characters\":16}}}}}}"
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

    // The frame carries only what the evaluation produced.
    for slot in [
        "anatomy",
        "comparisons",
        "counterfactuals",
        "diagnostic_bindings",
        "glyphs",
        "normalization",
        "relations",
        "specimens",
        "stages",
    ] {
        assert!(frame.get(slot).is_none(), "{slot}");
    }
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

    // The pass carries the accepted text's counts, and its ledger page the two repairs (cr@1 and
    // non-nfc@1) in the shared repair record form, in repair order.
    let core_counts = at(&eval_json, &["operation", "frame", "evaluations"])
        .as_array()
        .unwrap()[0]
        .clone();
    assert_eq!(
        at(&core_counts, &["core", "value", "counts"]).to_canonical_string(),
        "{\"bytes\":4,\"graphemes\":3,\"scalars\":3,\"utf16_units\":3}"
    );
    let ledger = &frame.get("ledgers").unwrap().as_array().unwrap()[0];
    let items: Vec<String> = at(ledger, &["items"])
        .as_array()
        .unwrap()
        .iter()
        .map(JcsValue::to_canonical_string)
        .collect();
    assert_eq!(
        items,
        [
            "{\"before\":[1,3],\"replacement\":\"\\n\",\"rule\":\"cr@1\",\"source\":{\"kind\":\"exact\",\"span\":[1,3]},\"surviving\":[1,2]}",
            "{\"before\":[2,5],\"replacement\":\"\u{e9}\",\"rule\":\"non-nfc@1\",\"source\":{\"kind\":\"exact\",\"span\":[3,6]},\"surviving\":[2,4]}",
        ]
    );

    // 2. The accepted bytes do not depend on the detail asked for.
    let eval_min_req = envelope(
        "eval-min",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-min\",\"specimen\":{{\"id\":\"pass-1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{cb},\"report_options\":{{}}}}}}"
        ),
    );
    let min_reply = engine.handle_json(&eval_min_req, None);
    assert_eq!(
        min_reply
            .buffers
            .iter()
            .find(|b| b.id == "buf-run-min-accepted")
            .unwrap()
            .bytes,
        acc_buf.bytes
    );

    // The characters come from inspecting the original: plain spaces and line feeds are left out
    // on request, and the special characters stay.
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
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-obs-filtered\",\"specimen\":{{\"id\":\"obs-prose\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{cb},\"report_options\":{{\"characters\":64,\"skip_plain_whitespace\":true}}}}}}"
        ),
    );
    let obs_json = parse_json(&engine.handle_json(&obs_req, None).json);
    let characters = at(
        &obs_json,
        &["operation", "frame", "metadata", "inspection", "characters"],
    );
    assert_eq!(at(characters, &["total"]).as_u64(), Some(2));
    assert_eq!(at(characters, &["truncated"]), &JcsValue::Bool(false));
    let obs_scalars: Vec<Option<u64>> = at(characters, &["items"])
        .as_array()
        .unwrap()
        .iter()
        .map(|o| at(o, &["scalar"]).as_u64())
        .collect();
    assert_eq!(obs_scalars, vec![Some(0x200b), Some(0x00a0)]);

    // 3. A refusal lists every violation at the stage that failed, first by location and then in
    // catalogue order: the unclosed RLO (F01) is refused by both rules and the Latin pack at bytes
    // 0..3.
    let _ = register_bytes(&mut engine, "f01", "1", "1", "\u{202e}txt.exe".as_bytes());
    let ref_req = envelope(
        "eval-refuse",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-refuse\",\"specimen\":{{\"id\":\"f01\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{cb},\"report_options\":{{}}}}}}"
        ),
    );
    let ref_json = parse_json(&engine.handle_json(&ref_req, None).json);
    let ref_core = at(&ref_json, &["operation", "frame", "evaluations"])
        .as_array()
        .unwrap()[0]
        .clone();
    let ref_core = at(&ref_core, &["core", "value"]);
    assert_eq!(at(ref_core, &["kind"]).as_str(), Some("refuse"));
    let refusal = at(ref_core, &["refusal"]);
    assert_eq!(at(refusal, &["at", "stage"]).as_str(), Some("candidate"));
    let violations: Vec<(String, String)> = at(refusal, &["violations", "items"])
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                at(v, &["reason"])
                    .as_object()
                    .unwrap()
                    .get("rule")
                    .map_or("repertoire", |r| r.as_str().unwrap())
                    .to_owned(),
                at(v, &["location"]).to_canonical_string(),
            )
        })
        .collect();
    let rlo = "{\"kind\":\"exact\",\"span\":[0,3]}".to_owned();
    assert_eq!(
        violations,
        [
            ("bidi-controls@1".to_owned(), rlo.clone()),
            ("invisibles@1".to_owned(), rlo)
        ]
    );
    assert_eq!(at(refusal, &["violations", "total"]).as_u64(), Some(2));

    // 4. An evaluation past a cap stops with an error naming the resource and its cap, and keeps
    // no run.
    for (run, caps, needle) in [
        (
            "run-cap-input",
            "{\"input_bytes\":\"2\",\"output_bytes\":\"65536\",\"storage_bytes\":\"65536\"}",
            "Not checked: this text is 6 bytes long; the debugger checks at most 2.",
        ),
        (
            "run-cap-output",
            "{\"input_bytes\":\"65536\",\"output_bytes\":\"1\",\"storage_bytes\":\"65536\"}",
            "needs more output than the 1-byte output cap",
        ),
        (
            "run-cap-storage",
            "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"storage_bytes\":\"64\"}",
            "needs more storage than the 64-byte storage cap",
        ),
    ] {
        let cap_req = envelope(
            &format!("eval-{run}"),
            "1",
            &format!(
                "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"{run}\",\"specimen\":{{\"id\":\"pass-1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{caps},\"report_options\":{{}}}}}}"
            ),
        );
        let cap_reply = engine.handle_json(&cap_req, None);
        assert!(
            cap_reply.buffers.is_empty(),
            "{run}: a stopped run sends no buffers"
        );
        let cap_res = parse_json(&cap_reply.json);
        assert_eq!(at(&cap_res, &["status"]).as_str(), Some("error"), "{run}");
        assert_eq!(
            at(&cap_res, &["error", "code"]).as_str(),
            Some("resource-limit"),
            "{run}"
        );
        let message = at(&cap_res, &["error", "message"]).as_str().unwrap();
        assert!(message.contains(needle), "{run}: {message}");
        let read_stopped = envelope(
            &format!("rv-{run}"),
            "1",
            &format!(
                "{{\"op\":\"read-value\",\"run\":\"{run}\",\"value\":\"val-{run}-orig\",\"range\":{{\"value\":\"val-{run}-orig\",\"space\":\"space-{run}-orig\",\"start\":0,\"end\":1}},\"budget\":{{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":64}}}}"
            ),
        );
        let read_res = parse_json(&engine.handle_json_only(&read_stopped));
        assert_eq!(
            at(&read_res, &["error", "code"]).as_str(),
            Some("released-run"),
            "{run}: a stopped run is not retained"
        );
    }

    // 6. read-value on run-min
    let read_req = envelope(
        "rv-1",
        "1",
        "{\"op\":\"read-value\",\"run\":\"run-min\",\"value\":\"val-run-min-accepted\",\"range\":{\"value\":\"val-run-min-accepted\",\"space\":\"space-run-min-accepted\",\"start\":0,\"end\":4},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":64}}",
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

    let policy_ident = run_key_policy(&mut engine, "prose@1:latin-text@1");

    let big_len = 300_000usize;
    let big_bytes = vec![b'a'; big_len];
    let _ = register_bytes(&mut engine, "big", "1", "1", &big_bytes);
    let cb =
        "{\"input_bytes\":\"1048576\",\"output_bytes\":\"1048576\",\"storage_bytes\":\"1048576\"}";
    let eval_req = envelope(
        "eval-big",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-big\",\"specimen\":{{\"id\":\"big\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{cb},\"report_options\":{{}}}}}}"
        ),
    );
    let ev_res = parse_json(&engine.handle_json_only(&eval_req));
    assert_eq!(
        ev_res.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );

    // 1. read-value on a >= 262,144-byte value returns at most one page, and where it ended
    let rv1_req = envelope(
        "rv-big-1",
        "1",
        &format!(
            "{{\"op\":\"read-value\",\"run\":\"run-big\",\"value\":\"val-run-big-accepted\",\"range\":{{\"value\":\"val-run-big-accepted\",\"space\":\"space-run-big-accepted\",\"start\":0,\"end\":{big_len}}},\"budget\":{{\"retained_bytes\":\"1048576\",\"serialized_bytes\":\"262144\",\"page_items\":64}}}}"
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
    assert!(rv1_page.to_canonical_string().len() <= MAX_PAGE_BYTES);
    assert_eq!(
        at(
            &rv1_page_obj.get("items").unwrap().as_array().unwrap()[0],
            &["range", "end"]
        )
        .as_u64(),
        Some(MAX_PAGE_BYTES as u64)
    );
    let rv1_ref = rv1_page_obj.get("reference").unwrap().as_object().unwrap();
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
            "{{\"op\":\"read-value\",\"run\":\"run-big\",\"value\":\"val-run-big-accepted\",\"range\":{{\"value\":\"val-run-big-accepted\",\"space\":\"space-run-big-accepted\",\"start\":{MAX_PAGE_BYTES},\"end\":{big_len}}},\"budget\":{{\"retained_bytes\":\"1048576\",\"serialized_bytes\":\"262144\",\"page_items\":64}}}}"
        ),
    );
    let rv2_reply = engine.handle_json(&rv2_req, None);
    let rv2_json = parse_json(&rv2_reply.json);
    let rv2_items = at(&rv2_json, &["operation", "page", "value", "items"])
        .as_array()
        .unwrap();
    assert_eq!(
        at(&rv2_items[0], &["range", "end"]).as_u64(),
        Some(big_len as u64)
    );
    assert_eq!(rv2_reply.buffers[0].bytes.len(), big_len - MAX_PAGE_BYTES);

    // 2. Tiny serialized_bytes rejected cleanly on read-value
    let rv_tiny = envelope(
        "rv-tiny",
        "1",
        "{\"op\":\"read-value\",\"run\":\"run-big\",\"value\":\"val-run-big-accepted\",\"range\":{\"value\":\"val-run-big-accepted\",\"space\":\"space-run-big-accepted\",\"start\":0,\"end\":10},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"64\",\"page_items\":64}}",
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
}

#[test]
fn immutable_specimen_id_revision_rejects_conflict_and_preserves_the_original() {
    let mut engine = DemoEngine::new();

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

    // Each conflicting registration under the same (id, revision) reaches the conflict check.
    let conflict = "specimen imm-1@1 already registered with different kind, length, or content (specimen-conflict)";
    let assert_conflict = |reply: &JcsValue, case: &str| {
        assert_eq!(at(reply, &["status"]).as_str(), Some("error"), "{case}");
        assert_eq!(
            at(reply, &["error", "code"]).as_str(),
            Some("invalid-request"),
            "{case}"
        );
        assert_eq!(
            at(reply, &["error", "message"]).as_str(),
            Some(conflict),
            "{case}"
        );
    };

    // 3. Other bytes of the same length
    assert_conflict(
        &try_register_bytes(&mut engine, "imm-1", "1", "1", b"beta!"),
        "same length, other bytes",
    );
    // 4. Another length
    assert_conflict(
        &try_register_bytes(&mut engine, "imm-1", "1", "1", b"alph"),
        "another length",
    );
    // 5. Another kind
    let u16_bytes = b"a\0b\0";
    let conflict_kind_req = envelope(
        "reg-u16-conflict",
        "1",
        "{\"op\":\"register-specimen\",\"specimen\":{\"id\":\"imm-1\",\"revision\":\"1\",\"kind\":\"utf16-units\",\"length\":2}}",
    );
    assert_conflict(
        &parse_json(&engine.handle_json(&conflict_kind_req, Some(u16_bytes)).json),
        "another kind",
    );

    // 6. ("imm-1", "1") still holds the original b"alpha", as an evaluation of it shows
    let policy_ident = run_key_policy(&mut engine, "prose@1:latin-text@1");
    let cb = "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"storage_bytes\":\"65536\"}";

    let eval_imm = envelope(
        "eval-imm",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-imm\",\"specimen\":{{\"id\":\"imm-1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{cb},\"report_options\":{{}}}}}}"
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
fn policy_cache_cap_and_refusal_record() {
    let mut engine = DemoEngine::new();
    let _ = register_bytes(&mut engine, "p-spec", "1", "1", b"hello");

    // 1. Exercise resolve_policy_for_run across 70 distinct policies (> MAX_RETAINED_POLICIES=64)
    // Compile in a separate engine so `engine.resolve_policy_for_run` experiences cache misses & eviction.
    let mut compiler_engine = DemoEngine::new();
    let cb = "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"storage_bytes\":\"65536\"}";
    for i in 0..70u64 {
        let max_bytes = 100 + i;
        let pol_ident = run_key_policy(&mut compiler_engine, &format!("any:bytes=..{max_bytes}"));
        let eval_req = envelope(
            &format!("eval-pol-{i}"),
            "1",
            &format!(
                "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-pol-{i}\",\"specimen\":{{\"id\":\"p-spec\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{pol_ident},\"core_options\":{cb},\"report_options\":{{}}}}}}"
            ),
        );
        let res = parse_json(&engine.handle_json_only(&eval_req));
        assert_eq!(
            res.as_object().unwrap().get("status").unwrap().as_str(),
            Some("ok")
        );
    }

    // 2. A refusal frame carries the refusal record: the stage that failed, the exact count per
    // subject, and the violations in order with their total. It carries no refused text.
    let pol0_ident = run_key_policy(&mut engine, "any:bidi-controls@1=reject");
    let _ = register_bytes(
        &mut engine,
        "f01-opt",
        "1",
        "1",
        "\u{202e}txt.exe".as_bytes(),
    );
    let opt_cb = default_core_options_json(65_536);
    let refuse_req = |report_options: &str| {
        envelope(
            "eval-zero-opt",
            "1",
            &format!(
                "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-zero-opt\",\"specimen\":{{\"id\":\"f01-opt\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{pol0_ident},\"core_options\":{opt_cb},\"report_options\":{report_options}}}}}"
            ),
        )
    };
    let opt_json = parse_json(&engine.handle_json_only(&refuse_req("{}")));
    let frame = at(&opt_json, &["operation", "frame"]);
    let core = &at(frame, &["evaluations"]).as_array().unwrap()[0];
    let value = at(core, &["core", "value"]);
    assert_eq!(at(value, &["kind"]).as_str(), Some("refuse"));
    assert!(value.as_object().unwrap().get("candidate").is_none());
    let refusal = at(value, &["refusal"]);
    assert_eq!(
        refusal.to_canonical_string(),
        "{\"at\":{\"stage\":\"candidate\"},\"counts\":[{\"count\":1,\"subject\":{\"kind\":\"rule\",\"rule\":\"bidi-controls@1\"}}],\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\"},\"violations\":{\"items\":[{\"at\":{\"stage\":\"candidate\"},\"location\":{\"kind\":\"exact\",\"span\":[0,3]},\"reason\":{\"kind\":\"rule\",\"match\":{\"classes\":[\"Cf\",\"Bidi_Control\",\"Default_Ignorable_Code_Point\"],\"kind\":\"scalar\",\"name\":\"RIGHT-TO-LEFT OVERRIDE\",\"scalar\":8238},\"rule\":\"bidi-controls@1\"}}],\"total\":1,\"truncated\":false}}"
    );
    let roles: Vec<&str> = at(frame, &["values"])
        .as_array()
        .unwrap()
        .iter()
        .map(|v| at(v, &["role"]).as_str().unwrap())
        .collect();
    assert_eq!(roles, ["original"]);

    // The report options of the previous protocol are refused by name.
    let old = parse_json(&engine.handle_json_only(&refuse_req("{\"refused_candidate\":true}")));
    assert_eq!(
        at(&old, &["error", "code"]).as_str(),
        Some("invalid-request")
    );
    assert_eq!(
        at(&old, &["error", "message"]).as_str(),
        Some("unknown report_options field: refused_candidate")
    );
}

#[test]
fn inspect_range_keeps_nothing_and_read_value_refreshes_lru() {
    let mut engine = DemoEngine::new();
    register_bytes(&mut engine, "spec-lru", "1", "1", b"Cafe\xcc\x81");
    let pol_ident = run_key_policy(&mut engine, "prose@1:any");
    let cb = default_core_options_json(4096);

    let eval_req = |run_id: &str| {
        envelope(
            run_id,
            "1",
            &format!(
                "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"{run_id}\",\"specimen\":{{\"id\":\"spec-lru\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{pol_ident},\"core_options\":{cb},\"report_options\":{{\"characters\":16}}}}}}"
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

    // 40 inspect-range requests (> MAX_RETAINED_RUNS=32) keep nothing, so run-1-1 stays
    for i in 1..=40 {
        let req = envelope(
            &format!("anat-req-{i}"),
            "1",
            &format!(
                "{{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{{\"run\":\"anat-1-{i}\",\"specimen\":{{\"id\":\"spec-lru\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-spec-lru-1-orig\",\"space\":\"space-spec-lru-1-orig-utf8-raw\",\"start\":0,\"end\":6}},\"budget\":{{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":32}}}}"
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
                "{{\"op\":\"read-value\",\"run\":\"{run_id}\",\"value\":\"val-{run_id}-accepted\",\"range\":{{\"value\":\"val-{run_id}-accepted\",\"space\":\"space-{run_id}-accepted\",\"start\":0,\"end\":1}},\"budget\":{{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":32}}}}"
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

    // 1. UTF-8 multi-malformation: `61 FF 62 C3 28` => a[FF]b[C3](
    let payload = b"\x61\xff\x62\xc3\x28";
    let _ = register_bytes(&mut engine, "mal-e1", "1", "1", payload);
    let insp_req = envelope(
        "anat-mal-e1",
        "1",
        "{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{\"run\":\"run-mal-e1\",\"specimen\":{\"id\":\"mal-e1\",\"revision\":\"1\"},\"interpretation\":{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"},\"analysis_options\":{\"display_scan\":\"resume-malformed\"}},\"range\":{\"value\":\"val-mal-e1-r1-orig\",\"space\":\"space-mal-e1-r1-orig\",\"start\":0,\"end\":5},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":64}}",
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
    let cb = default_core_options_json(65536);
    let eval_req = envelope(
        "eval-mal-e1",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-eval-mal\",\"specimen\":{{\"id\":\"mal-e1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{pol_ident},\"core_options\":{cb},\"report_options\":{{\"characters\":64}}}}}}"
        ),
    );
    let eval_res = parse_json(&engine.handle_json_only(&eval_req));
    let frame = at(&eval_res, &["operation", "frame"]);
    let ref_core = at(
        &at(frame, &["evaluations"]).as_array().unwrap()[0],
        &["core", "value"],
    );
    assert_eq!(at(ref_core, &["kind"]).as_str(), Some("refuse"));
    assert_eq!(
        at(ref_core, &["refusal"]).to_canonical_string(),
        "{\"at\":{\"stage\":\"ingress\"},\"counts\":[{\"count\":1,\"subject\":{\"kind\":\"encoding\"}}],\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\"},\"violations\":{\"items\":[{\"at\":{\"stage\":\"ingress\"},\"location\":{\"kind\":\"exact\",\"span\":[1,2]},\"reason\":{\"error\":\"invalid_utf8\",\"kind\":\"invalid_encoding\"}}],\"total\":1,\"truncated\":false}}"
    );
    // A text that does not decode has no characters to inspect.
    assert_eq!(at(frame, &["metadata", "inspection"]), &JcsValue::Null);

    // 2. UTF-16LE bytes with two unpaired surrogates + valid tail + tiny retained-bytes budget
    // yielding unexamined
    let utf16_mal: Vec<u8> = [0x41u16, 0xD800u16, 0x42u16, 0xDC00u16, 0x43u16]
        .iter()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let _ = register_bytes(&mut engine, "mal-u16", "1", "1", &utf16_mal);
    let insp_u16 = envelope(
        "anat-u16",
        "1",
        "{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{\"run\":\"run-u16-mal\",\"specimen\":{\"id\":\"mal-u16\",\"revision\":\"1\"},\"interpretation\":{\"kind\":\"raw-bytes\",\"encoding\":\"utf-16le\"},\"analysis_options\":{\"display_scan\":\"resume-malformed\"}},\"range\":{\"value\":\"val-mal-u16-r1-orig\",\"space\":\"space-mal-u16-r1-orig\",\"start\":0,\"end\":10},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":64}}",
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
        "{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{\"run\":\"run-u16-tiny\",\"specimen\":{\"id\":\"mal-u16\",\"revision\":\"1\"},\"interpretation\":{\"kind\":\"raw-bytes\",\"encoding\":\"utf-16le\"},\"analysis_options\":{\"display_scan\":\"resume-malformed\"}},\"range\":{\"value\":\"val-mal-u16-r1-orig\",\"space\":\"space-mal-u16-r1-orig\",\"start\":0,\"end\":10},\"budget\":{\"retained_bytes\":\"100\",\"serialized_bytes\":\"65536\",\"page_items\":64}}",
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
        "{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{\"run\":\"run-win-32k\",\"specimen\":{\"id\":\"win-32k\",\"revision\":\"1\"},\"interpretation\":{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"},\"analysis_options\":{\"display_scan\":\"resume-malformed\"}},\"range\":{\"value\":\"val-win-32k-r1-orig\",\"space\":\"space-win-32k-r1-orig\",\"start\":23998,\"end\":24003},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":16}}",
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
        "{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{\"run\":\"run-bad-scan\",\"specimen\":{\"id\":\"mal-e1\",\"revision\":\"1\"},\"interpretation\":{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"},\"analysis_options\":{\"display_scan\":\"bogus\"}},\"range\":{\"value\":\"val-mal-e1-r1-orig\",\"space\":\"space-mal-e1-r1-orig\",\"start\":0,\"end\":5},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":64}}",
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
fn violations_and_characters_past_their_limits_keep_exact_totals() {
    let mut engine = DemoEngine::new();
    let policy_ident = run_key_policy(&mut engine, "prose@1:latin-text@1");
    let cb = default_core_options_json(65_536);

    // 300 right-to-left overrides, each refused by the direction-control rule, the
    // invisible-character rule and the Latin pack, and each a special character: more than the
    // 64 violations a refusal keeps and the 256 characters the page asks for.
    let text = "a\u{202e}".repeat(300);
    let _ = register_bytes(&mut engine, "many-rlo", "1", "1", text.as_bytes());
    let req = envelope(
        "eval-many-rlo",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-many-rlo\",\"specimen\":{{\"id\":\"many-rlo\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{cb},\"report_options\":{{\"characters\":256,\"skip_plain_whitespace\":true}}}}}}"
        ),
    );
    let res = parse_json(&engine.handle_json_only(&req));
    let frame = at(&res, &["operation", "frame"]);
    let refusal = at(
        &at(frame, &["evaluations"]).as_array().unwrap()[0],
        &["core", "value", "refusal"],
    );
    let violations = at(refusal, &["violations"]);
    assert_eq!(at(violations, &["items"]).as_array().unwrap().len(), 64);
    assert_eq!(at(violations, &["total"]).as_u64(), Some(600));
    assert_eq!(at(violations, &["truncated"]), &JcsValue::Bool(true));
    // The counts per subject are exact, whatever was kept.
    assert_eq!(
        at(refusal, &["counts"]).to_canonical_string(),
        "[{\"count\":300,\"subject\":{\"kind\":\"rule\",\"rule\":\"bidi-controls@1\"}},{\"count\":300,\"subject\":{\"kind\":\"rule\",\"rule\":\"invisibles@1\"}}]"
    );

    let characters = at(frame, &["metadata", "inspection", "characters"]);
    assert_eq!(at(characters, &["items"]).as_array().unwrap().len(), 256);
    assert_eq!(at(characters, &["total"]).as_u64(), Some(300));
    assert_eq!(at(characters, &["truncated"]), &JcsValue::Bool(true));
}

/// The names of an object's members, sorted.
fn members(value: &JcsValue) -> Vec<&str> {
    let mut names: Vec<&str> = value
        .as_object()
        .unwrap()
        .entries()
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    names.sort_unstable();
    names
}

/// Each reply carries only what the page or the worker client reads, so a member nothing reads
/// cannot be added without changing this list.
#[test]
fn replies_carry_only_what_the_page_reads() {
    let mut engine = DemoEngine::new();
    let envelope_members = ["operation", "request", "schema", "status", "worker_epoch"];

    let caps =
        parse_json(&engine.handle_json_only(&envelope("c", "1", "{\"op\":\"capabilities\"}")));
    assert_eq!(members(&caps), envelope_members);
    let capabilities = at(&caps, &["operation", "capabilities"]);
    assert_eq!(
        members(capabilities),
        ["catalogue", "core_options", "provider"]
    );
    // The one provider identity: the build the client holds later workers to, and the editions.
    let provider = at(capabilities, &["provider"]);
    assert_eq!(members(provider), ["adapter", "editions"]);
    assert_eq!(
        members(at(provider, &["adapter"])),
        ["artifact_sha256", "build_id"]
    );

    let compiled = compile_policy_string(&mut engine, "prose@1:any");
    assert_eq!(
        members(at(&compiled, &["policy"])),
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
    assert_eq!(
        at(&compiled, &["policy", "edition"]).as_str(),
        Some(Edition::U18_0_2026.id())
    );
    let policy = run_key_policy(&mut engine, "prose@1:any");

    let registered = register_bytes(&mut engine, "s", "1", "1", "a\u{200B}b".as_bytes());
    assert_eq!(members(&registered), envelope_members);
    assert_eq!(members(at(&registered, &["operation"])), ["op", "specimen"]);
    assert_eq!(
        members(at(&registered, &["operation", "specimen"])),
        ["id", "revision"]
    );
    let cb = default_core_options_json(4096);
    let eval = parse_json(&engine.handle_json_only(&envelope(
        "e",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-m\",\"specimen\":{{\"id\":\"s\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy},\"core_options\":{cb},\"report_options\":{{\"characters\":8}}}}}}"
        ),
    )));
    assert_eq!(members(&eval), envelope_members);
    let frame = at(&eval, &["operation", "frame"]);
    assert_eq!(
        members(frame),
        ["evaluations", "ledgers", "metadata", "values"]
    );
    let evaluation = &at(frame, &["evaluations"]).as_array().unwrap()[0];
    assert_eq!(members(evaluation), ["core", "key"]);
    assert_eq!(members(at(evaluation, &["core"])), ["status", "value"]);
    // What the client checks the reply against: the run, specimen revision, policy and
    // interpretation it asked for.
    assert_eq!(
        members(at(evaluation, &["key"])),
        ["interpretation", "policy", "run", "specimen"]
    );
    assert_eq!(members(at(frame, &["metadata"])), ["inspection"]);
    let ledger = &at(frame, &["ledgers"]).as_array().unwrap()[0];
    assert_eq!(members(ledger), ["items", "reference"]);
    assert_eq!(
        members(at(ledger, &["reference"])),
        ["run", "specimen", "total"]
    );
    assert_eq!(
        members(at(ledger, &["reference", "total"])),
        ["status", "value"]
    );
    let accepted = &at(frame, &["values"]).as_array().unwrap()[1];
    let chunk = &at(accepted, &["content", "chunks"]).as_array().unwrap()[0];
    assert_eq!(members(chunk), ["buffer", "range", "serialization"]);
    assert_eq!(members(at(chunk, &["buffer"])), ["byte_length", "id"]);

    let read = parse_json(&engine.handle_json_only(&envelope(
        "r",
        "1",
        "{\"op\":\"read-value\",\"run\":\"run-m\",\"value\":\"val-run-m-accepted\",\"range\":{\"value\":\"val-run-m-accepted\",\"space\":\"space-run-m-accepted\",\"start\":0,\"end\":1},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":8}}",
    )));
    assert_eq!(members(&read), envelope_members);
    assert_eq!(
        members(at(&read, &["operation", "page"])),
        ["status", "value"]
    );
    assert_eq!(
        members(at(&read, &["operation", "page", "value"])),
        ["items", "reference"]
    );

    let anatomy = parse_json(&engine.handle_json_only(&envelope(
        "a",
        "1",
        "{\"op\":\"inspect-range\",\"edition\":\"u18.0.0-e18.0-cldr49-r1\",\"key\":{\"run\":\"anat-m\",\"specimen\":{\"id\":\"s\",\"revision\":\"1\"},\"interpretation\":{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"},\"analysis_options\":{}},\"range\":{\"value\":\"val-s-r1-orig\",\"space\":\"space-s-r1-orig\",\"start\":0,\"end\":5},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":8}}",
    )));
    assert_eq!(members(&anatomy), envelope_members);
    let frame = at(&anatomy, &["operation", "frame"]);
    assert_eq!(members(frame), ["anatomy", "relations"]);
    assert_eq!(members(at(frame, &["anatomy"])), ["status", "value"]);
    assert_eq!(
        members(at(frame, &["anatomy", "value"])),
        ["items", "reference"]
    );
    let relation = &at(frame, &["relations"]).as_array().unwrap()[0];
    assert_eq!(
        members(relation),
        ["id", "precision", "semantics", "sources", "targets"]
    );
    let token = &at(frame, &["anatomy", "value", "items"])
        .as_array()
        .unwrap()[0];
    for property in at(token, &["properties"]).as_array().unwrap() {
        assert_eq!(members(at(property, &["value"])), ["status", "value"]);
    }
    // Nothing of the anatomy is kept: reading from its run finds no run.
    let gone = parse_json(&engine.handle_json_only(&envelope(
        "g",
        "1",
        "{\"op\":\"read-value\",\"run\":\"anat-m\",\"value\":\"val-s-r1-orig\",\"range\":{\"value\":\"val-s-r1-orig\",\"space\":\"space-s-r1-orig\",\"start\":0,\"end\":1},\"budget\":{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":8}}",
    )));
    assert_eq!(at(&gone, &["error", "code"]).as_str(), Some("released-run"));

    let error =
        parse_json(&engine.handle_json_only(&envelope("x", "1", "{\"op\":\"read-value\"}")));
    assert_eq!(
        members(&error),
        ["error", "op", "request", "schema", "status", "worker_epoch"]
    );
    // The operations the page never sends are not served.
    for op in ["page", "release-run", "release-specimen"] {
        let reply = parse_json(&engine.handle_json_only(&envelope(
            "y",
            "1",
            &format!("{{\"op\":\"{op}\"}}"),
        )));
        assert_eq!(
            at(&reply, &["error", "message"]).as_str(),
            Some(format!("unknown operation: {op}").as_str())
        );
    }
}

/// A `review` reply: what was reviewed, and the review's JSON for the page.
fn review_reply(
    engine: &mut DemoEngine,
    spec: &str,
    interpretation: &str,
    medium: &str,
    shown: usize,
) -> JcsValue {
    let cb = default_core_options_json(MAX_SPECIMEN_BYTES as u64);
    let edition = Edition::U18_0_2026.id();
    parse_json(&engine.handle_json_only(&envelope(
        "r",
        "1",
        &format!(
            "{{\"op\":\"review\",\"key\":{{\"run\":\"run-r\",\"specimen\":{{\"id\":\"{spec}\",\"revision\":\"1\"}},\"interpretation\":{interpretation}}},\"edition\":\"{edition}\",\"medium\":\"{medium}\",\"core_options\":{cb},\"shown\":{shown}}}"
        ),
    )))
}

#[test]
fn review_answers_what_deserves_attention_with_no_policy() {
    let mut engine = DemoEngine::new();
    let text = "p\u{430}ypal\u{200B} \u{202E}fdp.exe";
    let units: Vec<u16> = text.encode_utf16().collect();
    register_u16(&mut engine, "u", "1", "1", &units);
    let native = r#"{"kind":"native-utf16"}"#;
    let reply = review_reply(&mut engine, "u", native, "string", 2);
    assert_eq!(at(&reply, &["status"]).as_str(), Some("ok"));
    let operation = at(&reply, &["operation"]);
    assert_eq!(members(operation), ["key", "op", "review"]);
    assert_eq!(at(operation, &["op"]).as_str(), Some("review"));
    // What the client checks the reply against.
    assert_eq!(
        members(at(operation, &["key"])),
        ["interpretation", "run", "specimen"]
    );
    assert_eq!(at(operation, &["key", "run"]).as_str(), Some("run-r"));
    let review = at(operation, &["review"]);
    assert_eq!(at(review, &["classification"]).as_str(), Some("review@1"));
    assert_eq!(
        at(review, &["format"]).as_str(),
        Some(text_policy::inspection::INSPECTION_FORMAT)
    );
    assert_eq!(at(review, &["medium"]).as_str(), Some("string"));
    assert_eq!(at(review, &["outcome"]).as_str(), Some("attention"));
    assert_eq!(at(review, &["warnings"]).as_u64(), Some(3));
    let locations = at(review, &["locations"]);
    assert_eq!(at(locations, &["total"]).as_u64(), Some(3));
    assert_eq!(at(locations, &["truncated"]), &JcsValue::Bool(true));
    let items = at(locations, &["items"]).as_array().unwrap();
    assert_eq!(items.len(), 2);
    // Ranked by class: the override first, in UTF-16 units of the specimen.
    assert_eq!(
        at(&items[0], &["reason"]).as_str(),
        Some("direction-override")
    );
    let rlo = text.encode_utf16().position(|u| u == 0x202E).unwrap() as u64;
    assert_eq!(
        at(&items[0], &["span"]).to_canonical_string(),
        format!("[{rlo},{}]", rlo + 1)
    );
    assert_eq!(
        at(&items[1], &["reason"]).as_str(),
        Some("zero-width-space")
    );

    // A file's leading byte-order mark is its signature; a copied string's is hidden spacing.
    register_bytes(&mut engine, "b", "1", "1", "\u{FEFF}ok".as_bytes());
    let utf8 = r#"{"kind":"raw-bytes","encoding":"utf-8"}"#;
    let file = review_reply(&mut engine, "b", utf8, "file", 8);
    assert_eq!(
        at(&file, &["operation", "review", "outcome"]).as_str(),
        Some("clear")
    );
    let copied = review_reply(&mut engine, "b", utf8, "string", 8);
    assert_eq!(
        at(&copied, &["operation", "review", "outcome"]).as_str(),
        Some("attention")
    );

    // Malformed input is a review verdict, not an engine error.
    register_bytes(&mut engine, "m", "1", "1", b"a\xFFb");
    let invalid = review_reply(&mut engine, "m", utf8, "string", 8);
    assert_eq!(at(&invalid, &["status"]).as_str(), Some("ok"));
    assert_eq!(
        at(&invalid, &["operation", "review", "outcome"]).as_str(),
        Some("invalid")
    );

    // The reply's list is bounded like every page.
    let over = review_reply(&mut engine, "u", native, "string", MAX_PAGE_ITEMS + 1);
    assert_eq!(at(&over, &["status"]).as_str(), Some("error"));
    assert_eq!(
        at(&over, &["error", "code"]).as_str(),
        Some("resource-limit")
    );
    let bad_medium = review_reply(&mut engine, "u", native, "paper", 8);
    assert_eq!(
        at(&bad_medium, &["error", "code"]).as_str(),
        Some("invalid-request")
    );
}

/// A `clean` request for a registered specimen under a policy string, with a recipe.
fn clean_reply(
    engine: &mut DemoEngine,
    spec: &str,
    interpretation: &str,
    policy: &str,
    steps: &str,
    core_options: &str,
) -> text_policy_debugger::EngineReply {
    let policy = run_key_policy(engine, policy);
    let edition = Edition::U18_0_2026.id();
    engine.handle_json(
        &envelope(
            "c",
            "1",
            &format!(
                "{{\"op\":\"clean\",\"key\":{{\"run\":\"run-c\",\"specimen\":{{\"id\":\"{spec}\",\"revision\":\"1\"}},\"interpretation\":{interpretation},\"policy\":{policy},\"recipe\":\"tx-experimental-1:{edition}:{steps}\"}},\"core_options\":{core_options},\"shown\":8}}"
            ),
        ),
        None,
    )
}

#[test]
fn clean_gives_accepted_or_proposed_text_with_its_changes() {
    let mut engine = DemoEngine::new();
    let native = r#"{"kind":"native-utf16"}"#;
    let cb = default_core_options_json(MAX_SPECIMEN_BYTES as u64);
    let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();

    // A control character the policy refuses goes, and the policy accepts the rest.
    register_u16(&mut engine, "etx", "1", "1", &units("echo hi\u{3} && rm"));
    let reply = clean_reply(
        &mut engine,
        "etx",
        native,
        "prose@1:any",
        "remove=controls-except-tab-line-endings",
        &cb,
    );
    let json = parse_json(&reply.json);
    assert_eq!(
        at(&json, &["status"]).as_str(),
        Some("ok"),
        "{}",
        reply.json
    );
    let operation = at(&json, &["operation"]);
    assert_eq!(members(operation), ["key", "op", "result"]);
    assert_eq!(
        members(at(operation, &["key"])),
        ["interpretation", "policy", "recipe", "run", "specimen"]
    );
    let result = at(operation, &["result"]);
    assert_eq!(
        members(result),
        ["changes", "consumed_signature", "kind", "names", "text"]
    );
    assert_eq!(at(result, &["kind"]).as_str(), Some("accepted"));
    let changes = at(result, &["changes", "items"]).as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        changes[0].to_canonical_string(),
        r#"{"may_stand_for_character":true,"operations":[0],"original":[7,8],"output":[7,7],"precision":"exact","removed":"\u0003","replacement":"","rules":[]}"#
    );
    assert_eq!(
        at(result, &["names"]).to_canonical_string(),
        r#"[{"name":"END OF TEXT","scalar":3}]"#
    );
    // The text travels in the buffer the result names, never in the JSON.
    let buffer = at(result, &["text", "buffer"]);
    assert_eq!(reply.buffers.len(), 1);
    assert_eq!(
        Some(reply.buffers[0].id.as_str()),
        at(buffer, &["id"]).as_str()
    );
    assert_eq!(reply.buffers[0].bytes, b"echo hi && rm");

    // A word the steps cannot fix is still refused: the text is only proposed, and the refusal
    // says what still fails and what it did not check, as the library lists it.
    register_u16(&mut engine, "cyr", "1", "1", &units("p\u{430}ypal\u{3}"));
    let reply = clean_reply(
        &mut engine,
        "cyr",
        native,
        "label@1:any",
        "remove=controls-except-tab-line-endings",
        &cb,
    );
    let result = at(&parse_json(&reply.json), &["operation", "result"]).clone();
    assert_eq!(at(&result, &["kind"]).as_str(), Some("refused"));
    assert_eq!(
        members(&result),
        [
            "changes",
            "checks_not_run",
            "consumed_signature",
            "described",
            "kind",
            "names",
            "refusal",
            "text"
        ]
    );
    let policy = Policy::parse_or_expand("label@1:any", Edition::U18_0_2026).unwrap();
    let Ok(text_policy::Admission::Refuse(refused)) = policy.admit(
        text_policy::Input::Str("p\u{430}ypal"),
        &Options::for_max_input(4096),
    ) else {
        panic!("label@1 refuses a mixed-script word");
    };
    let expected: Vec<&str> = refused
        .checks_not_run(&policy)
        .iter()
        .map(|c| c.id())
        .collect();
    let listed: Vec<&str> = at(&result, &["checks_not_run"])
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert_eq!(listed, expected);
    // Each finding in the library's own words, which name the odd letter, keyed by its place.
    let words: Vec<String> = refused
        .findings(Edition::U18_0_2026)
        .iter()
        .map(|finding| {
            finding
                .describe(Edition::U18_0_2026, text_policy::Input::Str("p\u{430}ypal"))
                .unwrap()
        })
        .collect();
    assert_eq!(
        words,
        [
            "contains a word that mixes writing systems (U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word) after 'p'"
        ]
    );
    let described: Vec<&str> = at(&result, &["described"])
        .as_array()
        .unwrap()
        .iter()
        .map(|d| at(d, &["words"]).as_str().unwrap())
        .collect();
    assert_eq!(described, words);
    assert_eq!(
        at(&result, &["refusal", "violations", "items"])
            .as_array()
            .unwrap()[0]
            .as_object()
            .unwrap()
            .get("reason")
            .and_then(|r| r.as_object().unwrap().get("rule"))
            .and_then(JcsValue::as_str),
        Some("mixed-script-words@1")
    );
    assert_eq!(reply.buffers[0].bytes, "p\u{430}ypal".as_bytes());

    // A cap the cleaning needs more than is an error naming it, in the page's units, with no text.
    let tiny = r#"{"input_bytes":"4","output_bytes":"65536","storage_bytes":"65536"}"#;
    let reply = clean_reply(
        &mut engine,
        "etx",
        native,
        "prose@1:any",
        "collapse-spaces",
        tiny,
    );
    assert!(reply.buffers.is_empty());
    let json = parse_json(&reply.json);
    assert_eq!(
        at(&json, &["error", "code"]).as_str(),
        Some("resource-limit")
    );
    assert_eq!(
        at(&json, &["error", "message"]).as_str(),
        Some("Not checked: this text is 14 UTF-16 units long; the debugger checks at most 2.")
    );

    // A recipe that does not parse is the request's fault.
    let reply = clean_reply(
        &mut engine,
        "etx",
        native,
        "prose@1:any",
        "remove=nothing",
        &cb,
    );
    assert_eq!(
        at(&parse_json(&reply.json), &["error", "code"]).as_str(),
        Some("invalid-request")
    );
}

/// A character the policy accepts elsewhere is a case of its own in the suggestion: the card
/// names it and the places to change by hand, and no selector is offered for it.
#[test]
fn a_suggestion_names_a_character_the_policy_accepts_elsewhere() {
    let mut engine = DemoEngine::new();
    let cb = default_core_options_json(4096);
    register_bytes(
        &mut engine,
        "page",
        "1",
        "1",
        "int a;\n\u{C}\nint b;\n\u{C}x\u{1B}\n".as_bytes(),
    );
    let policy_ident = run_key_policy(&mut engine, "source@1");
    let reply = parse_json(&engine.handle_json_only(&envelope(
        "e",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-e\",\"specimen\":{{\"id\":\"page\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{cb},\"report_options\":{{}}}}}}"
        ),
    )));
    let core = at(&reply, &["operation", "frame", "evaluations"])
        .as_array()
        .unwrap()[0]
        .clone();
    let manual = at(at(&core, &["core", "value"]), &["suggestion", "manual"])
        .as_array()
        .unwrap();
    assert_eq!(manual.len(), 1, "{manual:?}");
    assert_eq!(
        at(&manual[0], &["kind"]).as_str(),
        Some("accepted-elsewhere")
    );
    assert_eq!(at(&manual[0], &["scalar"]).as_u64(), Some(12));
    assert_eq!(at(&manual[0], &["name"]).as_str(), Some("FORM FEED (FF)"));
}

/// What a refusal left unchecked comes from the library, for the policy that refused, with the
/// catalogue's words for each check.
#[test]
fn a_refusal_lists_the_checks_it_did_not_run() {
    let mut engine = DemoEngine::new();
    let cb = default_core_options_json(4096);
    register_bytes(&mut engine, "rlo", "1", "1", "\u{202E}txt.exe".as_bytes());
    let policy_string = "label@1:any:graphemes=..64";
    let policy_ident = run_key_policy(&mut engine, policy_string);
    let reply = parse_json(&engine.handle_json_only(&envelope(
        "e",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-e\",\"specimen\":{{\"id\":\"rlo\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"policy\":{policy_ident},\"core_options\":{cb},\"report_options\":{{}}}}}}"
        ),
    )));
    let core = at(&reply, &["operation", "frame", "evaluations"])
        .as_array()
        .unwrap()[0]
        .clone();
    let core = at(&core, &["core", "value"]);
    assert_eq!(
        members(core),
        [
            "checks_not_run",
            "described",
            "ingress",
            "kind",
            "refusal",
            "suggestion"
        ]
    );
    // The library's suggestion for the refusal, which the cleaning card starts from.
    let steps: Vec<&str> = at(core, &["suggestion", "operations"])
        .as_array()
        .unwrap()
        .iter()
        .map(|operation| at(operation, &["step"]).as_str().unwrap())
        .collect();
    assert_eq!(steps, ["remove=direction-controls"]);
    assert_eq!(
        at(core, &["suggestion", "trial"]).as_str(),
        Some("accepted")
    );
    let listed: Vec<&str> = at(core, &["checks_not_run"])
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert!(listed.contains(&"limits"), "{listed:?}");
    let policy = Policy::parse_or_expand(policy_string, Edition::U18_0_2026).unwrap();
    let Ok(text_policy::Admission::Refuse(refused)) = policy.admit(
        text_policy::Input::Utf8Bytes("\u{202E}txt.exe".as_bytes()),
        &Options::for_max_input(4096),
    ) else {
        panic!("label@1 refuses an override");
    };
    let expected: Vec<&str> = refused
        .checks_not_run(&policy)
        .iter()
        .map(|c| c.id())
        .collect();
    assert_eq!(listed, expected);

    let catalogue = parse_json(&demo_catalogue_json().unwrap());
    let checks = at(&catalogue, &["checks"]).as_array().unwrap();
    assert_eq!(checks.len(), text_policy::Check::ALL.len());
    for (entry, check) in checks.iter().zip(text_policy::Check::ALL) {
        let text = text_policy::catalogue::check(check);
        assert_eq!(at(entry, &["id"]).as_str(), Some(check.id()));
        assert_eq!(at(entry, &["title"]).as_str(), Some(text.title));
        assert_eq!(at(entry, &["explanation"]).as_str(), Some(text.explanation));
    }
}
