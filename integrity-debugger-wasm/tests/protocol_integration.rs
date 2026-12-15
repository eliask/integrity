#![allow(clippy::panic, clippy::unwrap_used, clippy::indexing_slicing)]

use integrity_debugger_wasm::{
    DemoEngine, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, MAX_SPECIMEN_BYTES, MAX_SPECIMEN_UTF16_UNITS,
    demo_catalogue_json, wasm_abi,
};
use text_policy::{Budget, JcsValue, PackId, PolicyBuilder, Profile, Repertoire, sha256_hex};

const ZERO_SHA: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn parse_json(s: &str) -> JcsValue {
    // Use generous parse limits for large test responses
    JcsValue::parse_with_limits(
        s.as_bytes(),
        text_policy::ParseLimits::new(8 * 1024 * 1024, 32, 65_536, 65_536),
    )
    .unwrap_or_else(|e| panic!("valid JSON response: {e:?}\nRAW={s}"))
}

fn envelope(req_id: &str, epoch: &str, op_json: &str) -> String {
    format!(
        "{{\"schema\":{{\"family\":\"integrity-debugger\",\"major\":0,\"minor\":1,\"required_extensions\":[]}},\"request\":\"{req_id}\",\"worker_epoch\":\"{epoch}\",\"buffers\":[],\"operation\":{op_json}}}"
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

fn compile_policy(engine: &mut DemoEngine, doc: &str) -> JcsValue {
    let doc_jcs = JcsValue::String(doc.to_owned()).to_canonical_string();
    let req = envelope(
        "compile-1",
        "1",
        &format!("{{\"op\":\"compile-policy\",\"document\":{doc_jcs},\"parse_limits\":{{}}}}"),
    );
    let reply = engine.handle_json(&req, None);
    let v = parse_json(&reply.json);
    assert_eq!(
        v.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );
    v
}

fn provider_stub_json(edition_id: &str, edition_digest: &str) -> String {
    format!(
        "{{\"id\":\"integrity-debugger-wasm\",\"adapter\":{{\"build_id\":\"{ZERO_SHA}\",\"artifact_sha256\":\"{ZERO_SHA}\"}},\"implementation\":{{\"name\":{{\"status\":\"known\",\"value\":\"integrity-debugger-wasm\"}},\"version\":{{\"status\":\"known\",\"value\":\"0.1.0\"}},\"artifact_sha256\":{{\"status\":\"unknown\",\"reason\":\"test\"}}}},\"kind\":\"pinned-engine\",\"edition\":{{\"id\":\"{edition_id}\",\"digest\":\"{edition_digest}\"}},\"algorithms\":[]}}"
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
    let bad_ver = "{\"schema\":{\"family\":\"integrity-debugger\",\"major\":0,\"minor\":2,\"required_extensions\":[]},\"request\":\"r1\",\"worker_epoch\":\"1\",\"buffers\":[],\"operation\":{\"op\":\"capabilities\"}}";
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
    let bad_ext = "{\"schema\":{\"family\":\"integrity-debugger\",\"major\":0,\"minor\":1,\"required_extensions\":[\"future-shaper-v2\"]},\"request\":\"r2\",\"worker_epoch\":\"1\",\"buffers\":[],\"operation\":{\"op\":\"capabilities\"}}";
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
            "{{\"op\":\"project\",\"run\":{{\"run\":\"run-x\",\"worker_epoch\":\"1\"}},\"range\":{{\"value\":\"v\",\"space\":\"s\",\"start\":0,\"end\":1}},\"target\":\"t\",\"direction\":\"forward\",\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"100\",\"serialized_bytes\":\"1000\",\"events\":0,\"page_items\":{}}}}}",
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
    assert_eq!(
        cat_obj.get("fields").unwrap().as_array().unwrap().len(),
        text_policy::FieldId::ALL.len()
    );
    assert_eq!(
        cat_obj.get("packs").unwrap().as_array().unwrap().len(),
        text_policy::PackId::ALL.len()
    );
    assert_eq!(
        cat_obj.get("rules").unwrap().as_array().unwrap().len(),
        text_policy::RuleId::ALL.len()
    );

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
        find_cap("diagnose").get("status").unwrap().as_str(),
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
    let ed = text_policy::Edition::latest().unwrap();
    let prov = provider_stub_json(ed.id(), ed.digest());

    // 1. Tiny hostile: Control 0x03 + invalid UTF-8 0xFF 0xFE (F07)
    let _ = register_bytes(&mut engine, "f07", "1", "1", b"\x03\xff\xfe");
    let insp_f07 = envelope(
        "anat-f07",
        "1",
        &format!(
            "{{\"op\":\"inspect-range\",\"key\":{{\"run\":\"run-f07\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"f07\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-f07-r1-orig\",\"space\":\"space-f07-r1-orig\",\"start\":0,\"end\":3}},\"query\":\"q-f07\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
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
            "{{\"op\":\"inspect-range\",\"key\":{{\"run\":\"run-f04\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"f04\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"native-utf16\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-f04-r1-orig\",\"space\":\"space-f04-r1-orig\",\"start\":0,\"end\":3}},\"query\":\"q-f04\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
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
            "{{\"op\":\"inspect-range\",\"key\":{{\"run\":\"run-ae\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"ae\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-ae-r1-orig\",\"space\":\"space-ae-r1-orig\",\"start\":0,\"end\":{ae_len}}},\"query\":\"q-ae\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"10000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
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
            "{{\"op\":\"inspect-range\",\"key\":{{\"run\":\"run-10k\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"marks10k\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-10k\",\"space\":\"space-10k\",\"start\":0,\"end\":{marks_len}}},\"query\":\"q-10k\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"500000\",\"retained_bytes\":\"4194304\",\"serialized_bytes\":\"262144\",\"events\":0,\"page_items\":256}}}}"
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
            "{{\"op\":\"inspect-range\",\"key\":{{\"run\":\"run-10k-tight\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"marks10k\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-10k-t\",\"space\":\"space-10k-t\",\"start\":0,\"end\":{marks_len}}},\"query\":\"q-10k-t\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"10\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"262144\",\"events\":0,\"page_items\":256}}}}"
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

#[test]
fn compile_policy_preserves_field_null_and_rejects_empty_pack_union() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::latest().unwrap();

    // 1. Named field prose@1 via schema-1 compact JSON
    let compact = format!(
        "{{\"schema\":1,\"edition\":\"{}\",\"field\":\"prose@1\",\"repertoire\":{{\"mode\":\"packs\",\"packs\":[\"latin@1\"]}}}}",
        ed.id()
    );
    let r1 = compile_policy(&mut engine, &compact);
    let res1 = r1
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(res1.get("kind").unwrap().as_str(), Some("compiled"));
    let pol1 = res1.get("policy").unwrap().as_object().unwrap();
    assert_eq!(pol1.get("field").unwrap().as_str(), Some("prose@1"));

    // 2. Debugger draft with field: null whose rules match prose@1 MUST NOT promote!
    let prose_rules =
        text_policy::ResolvedPolicy::field_definition_rules(text_policy::FieldId::PROSE_V1);
    let mut rules_obj = String::from("{");
    for (idx, entry) in prose_rules.iter().enumerate() {
        if idx > 0 {
            rules_obj.push(',');
        }
        rules_obj.push_str(&format!(
            "\"{}\":{{\"action\":\"{}\",\"parameters\":{{}}}}",
            entry.id.as_str(),
            entry.action.as_str()
        ));
    }
    rules_obj.push('}');
    let custom_draft = format!(
        "{{\"schema\":\"policy-document@1\",\"field\":null,\"derived_from\":\"prose@1\",\"repertoire\":{{\"mode\":\"pack-union\",\"packs\":[\"latin@1\"]}},\"rules\":{rules_obj},\"limits\":{{}}}}"
    );
    let r2 = compile_policy(&mut engine, &custom_draft);
    let res2 = r2
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(res2.get("kind").unwrap().as_str(), Some("compiled"));
    let pol2 = res2.get("policy").unwrap().as_object().unwrap();
    assert_eq!(pol2.get("field").unwrap(), &JcsValue::Null);
    // And digest differs from prose@1 because field is null vs "prose@1"!
    assert_ne!(pol2.get("digest"), pol1.get("digest"));

    // 3. Empty pack-union MUST fail closed (never becomes unrestricted!)
    let empty_packs = "{\"schema\":\"policy-document@1\",\"field\":null,\"repertoire\":{\"mode\":\"pack-union\",\"packs\":[]},\"rules\":{},\"limits\":{}}";
    let r3 = compile_policy(&mut engine, empty_packs);
    let res3 = r3
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(res3.get("kind").unwrap().as_str(), Some("invalid"));
    assert_eq!(res3.get("code").unwrap().as_str(), Some("empty-pack-union"));

    // 4. Non-repairable rule with action "repair" rejected
    let bad_repair = "{\"schema\":\"policy-document@1\",\"field\":null,\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":{\"bidi-controls@1\":{\"action\":\"repair\",\"parameters\":{}}},\"limits\":{}}";
    let r4 = compile_policy(&mut engine, bad_repair);
    let res4 = r4
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(res4.get("kind").unwrap().as_str(), Some("invalid"));
    assert_eq!(res4.get("code").unwrap().as_str(), Some("no-repair"));
}

#[test]
fn evaluate_project_pass_refuse_incomplete_and_report_options_isolation() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::latest().unwrap();
    let prov = provider_stub_json(ed.id(), ed.digest());

    let profile = Profile::field("prose@1", PackId::LATIN_V1).unwrap();
    let canon_doc = profile.resolved_policy().try_to_canonical_json().unwrap();
    let digest = profile.resolved_policy().policy_digest_hex();
    let policy_ident = format!(
        "{{\"canonical_document\":{},\"digest\":\"{digest}\",\"field\":\"prose@1\",\"core\":\"core@1\",\"schema\":\"policy-document@1\",\"edition\":{{\"id\":\"{}\",\"digest\":\"{}\"}}}}",
        JcsValue::String(canon_doc).to_canonical_string(),
        ed.id(),
        ed.digest()
    );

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

    // Explicit evaluate non-requested stages notice (diagnose records stages)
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
    let accepted_val_id = core_pass.get("accepted").unwrap().as_str().unwrap();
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

    // Forward project [3, 6) ("e\u{0301}") -> Exact [2, 4) ("é")
    let proj_fwd = envelope(
        "proj-fwd",
        "1",
        &format!(
            "{{\"op\":\"project\",\"run\":{{\"run\":\"run-pass\",\"worker_epoch\":\"1\"}},\"range\":{{\"value\":\"val-run-pass-orig\",\"space\":\"space-run-pass-orig\",\"start\":3,\"end\":6}},\"target\":\"{accepted_val_id}\",\"direction\":\"forward\",\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
        ),
    );
    let fwd_res = parse_json(&engine.handle_json_only(&proj_fwd));
    let fwd_proj = fwd_res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap()
        .get("projection")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(fwd_proj.get("kind").unwrap().as_str(), Some("exact"));
    let target_sp = fwd_proj.get("target").unwrap().as_object().unwrap();
    assert_eq!(target_sp.get("start").unwrap().as_u64(), Some(2));
    assert_eq!(target_sp.get("end").unwrap().as_u64(), Some(4));

    // Backward project [2, 4) ("é") -> Exact [3, 6) ("e\u{0301}")
    let proj_bwd = envelope(
        "proj-bwd",
        "1",
        "{\"op\":\"project\",\"run\":{\"run\":\"run-pass\",\"worker_epoch\":\"1\"},\"range\":{\"value\":\"val-run-pass-accepted\",\"space\":\"space-run-pass-accepted\",\"start\":2,\"end\":4},\"target\":\"val-run-pass-orig\",\"direction\":\"backward\",\"budget\":{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}",
    );
    let bwd_res = parse_json(&engine.handle_json_only(&proj_bwd));
    let bwd_attr = bwd_res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap()
        .get("attribution")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(bwd_attr.get("kind").unwrap().as_str(), Some("exact"));
    let src_sp = bwd_attr.get("source").unwrap().as_object().unwrap();
    assert_eq!(src_sp.get("start").unwrap().as_u64(), Some(3));
    assert_eq!(src_sp.get("end").unwrap().as_u64(), Some(6));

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
    // Project targeting refused-candidate returns Unavailable
    let proj_ref = envelope(
        "proj-ref",
        "1",
        "{\"op\":\"project\",\"run\":{\"run\":\"run-refuse\",\"worker_epoch\":\"1\"},\"range\":{\"value\":\"val-run-refuse-orig\",\"space\":\"space-run-refuse-orig\",\"start\":0,\"end\":3},\"target\":\"val-run-refuse-candidate\",\"direction\":\"forward\",\"budget\":{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}",
    );
    let proj_ref_res = parse_json(&engine.handle_json_only(&proj_ref));
    assert_eq!(
        proj_ref_res
            .as_object()
            .unwrap()
            .get("operation")
            .unwrap()
            .as_object()
            .unwrap()
            .get("result")
            .unwrap()
            .as_object()
            .unwrap()
            .get("projection")
            .unwrap()
            .as_object()
            .unwrap()
            .get("kind")
            .unwrap()
            .as_str(),
        Some("unavailable")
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

    // 5. Release run -> subsequent project returns released-run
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
    let post_rel = parse_json(&engine.handle_json_only(&proj_fwd));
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

    // 6. read-value + reenter-accepted-as-decoded-text on run-min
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

    let reenter_req = envelope(
        "reenter-1",
        "1",
        &format!(
            "{{\"op\":\"reenter-accepted-as-decoded-text\",\"key\":{{\"run\":\"run-reenter\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"pass-1-re\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"decoded-text\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{}}}},\"accepted_run\":{{\"run\":\"run-min\",\"worker_epoch\":\"1\"}}}}"
        ),
    );
    let re_reply = engine.handle_json(&reenter_req, None);
    let re_json = parse_json(&re_reply.json);
    assert_eq!(
        re_json.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );
    // Re-entering accepted prose@1 output produces zero repairs (idempotent)!
    let re_ledger = re_json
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
        .unwrap();
    assert_eq!(re_ledger.get("items").unwrap().as_array().unwrap().len(), 0);
}

#[test]
#[allow(unsafe_code)]
fn native_c_abi_smoke_and_custom_policy_roundtrip() {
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

    // Verify unused imports check: PolicyBuilder compiles custom policy
    let custom = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .compile()
        .unwrap();
    assert_eq!(custom.field_id(), None);
}

#[test]
fn read_value_large_specimen_exact_serialized_bytes_and_tiny_budget_rejection() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::latest().unwrap();
    let prov = provider_stub_json(ed.id(), ed.digest());

    let compact = format!(
        "{{\"schema\":1,\"edition\":\"{}\",\"field\":\"prose@1\",\"repertoire\":{{\"mode\":\"packs\",\"packs\":[\"latin@1\"]}}}}",
        ed.id()
    );
    let comp_res = compile_policy(&mut engine, &compact);
    let policy_ident = comp_res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap()
        .get("policy")
        .unwrap()
        .to_canonical_string();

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
            "{{\"op\":\"inspect-range\",\"key\":{{\"run\":\"run-anat-pg\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"rep-p\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-rep-p\",\"space\":\"space-rep-p\",\"start\":0,\"end\":5}},\"query\":\"q-anat-pg\",\"lenses\":[\"anatomy\"],\"budget\":{{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}}}"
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
    let ed = text_policy::Edition::latest().unwrap();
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

    // 5. Evaluate an independent run ("a\r\nb" -> "a\nb") and verify reenter into existing ("imm-1", "1") rejects conflict
    let compact = format!(
        "{{\"schema\":1,\"edition\":\"{}\",\"field\":\"prose@1\",\"repertoire\":{{\"mode\":\"packs\",\"packs\":[\"latin@1\"]}}}}",
        ed.id()
    );
    let comp_res = compile_policy(&mut engine, &compact);
    let policy_ident = comp_res
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap()
        .get("policy")
        .unwrap()
        .to_canonical_string();
    let cb = "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"working_storage_bytes\":\"65536\",\"work\":\"100000\",\"optional_work\":\"100000\",\"optional_storage_bytes\":\"65536\"}";

    let _ = register_bytes(&mut engine, "src-crlf", "1", "1", b"a\r\nb");
    let eval_src = envelope(
        "eval-crlf",
        "1",
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"run-crlf\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"src-crlf\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{}}}}}}"
        ),
    );
    let _ = parse_json(&engine.handle_json_only(&eval_src));

    let reenter_conflict = envelope(
        "reenter-conflict",
        "1",
        &format!(
            "{{\"op\":\"reenter-accepted-as-decoded-text\",\"key\":{{\"run\":\"run-re-c\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"imm-1\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"decoded-text\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{policy_ident},\"core_budget\":{cb},\"report_options\":{{}}}},\"accepted_run\":{{\"run\":\"run-crlf\",\"worker_epoch\":\"1\"}}}}"
        ),
    );
    let rc_json = parse_json(&engine.handle_json_only(&reenter_conflict));
    assert_eq!(
        rc_json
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

    // 6. Verify ("imm-1", "1") still contains original b"alpha"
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
fn policy_cache_cap_diagnose_validation_and_optional_report_states() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::latest().unwrap();
    let prov = provider_stub_json(ed.id(), ed.digest());
    let _ = register_bytes(&mut engine, "p-spec", "1", "1", b"hello");

    // 1. Exercise resolve_policy_for_run across 70 distinct policies (> MAX_RETAINED_POLICIES=64)
    // Compile in a separate engine so `engine.resolve_policy_for_run` experiences cache misses & eviction.
    let mut compiler_engine = DemoEngine::new();
    let cb = "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"working_storage_bytes\":\"65536\",\"work\":\"100000\",\"optional_work\":\"100000\",\"optional_storage_bytes\":\"65536\"}";
    for i in 0..70u64 {
        let max_bytes = 100 + i;
        let custom_doc = format!(
            "{{\"schema\":\"policy-document@1\",\"field\":null,\"repertoire\":{{\"mode\":\"unrestricted\"}},\"rules\":{{}},\"limits\":{{\"max_bytes\":{max_bytes}}}}}"
        );
        let comp = compile_policy(&mut compiler_engine, &custom_doc);
        let pol_ident = comp
            .as_object()
            .unwrap()
            .get("operation")
            .unwrap()
            .as_object()
            .unwrap()
            .get("result")
            .unwrap()
            .as_object()
            .unwrap()
            .get("policy")
            .unwrap()
            .to_canonical_string();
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

    // 2. "diagnose" validates fields before returning unsupported-capability
    let bad_diag = envelope("diag-bad", "1", "{\"op\":\"diagnose\",\"event_kinds\":[]}");
    let bad_diag_res = parse_json(&engine.handle_json_only(&bad_diag));
    assert_eq!(
        bad_diag_res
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

    let comp0 = compile_policy(
        &mut engine,
        "{\"schema\":\"policy-document@1\",\"field\":null,\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":{\"bidi-controls@1\":{\"action\":\"reject\",\"parameters\":{}}},\"limits\":{}}",
    );
    let pol0_ident = comp0
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap()
        .get("policy")
        .unwrap()
        .to_canonical_string();

    let empty_ek_diag = envelope(
        "diag-empty-ek",
        "1",
        &format!(
            "{{\"op\":\"diagnose\",\"key\":{{\"run\":\"run-diag\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"p-spec\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol0_ident},\"core_budget\":{cb},\"report_options\":{{}}}},\"primary_run\":{{\"run\":\"run-pol-69\",\"worker_epoch\":\"1\"}},\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":10,\"page_items\":64}},\"event_kinds\":[\"\"]}}"
        ),
    );
    let empty_ek_res = parse_json(&engine.handle_json_only(&empty_ek_diag));
    assert_eq!(
        empty_ek_res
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

    // Mismatched policy vs primary_run fails parity check cleanly while preserving primary_run
    let mismatched_diag = envelope(
        "diag-mismatched",
        "1",
        &format!(
            "{{\"op\":\"diagnose\",\"key\":{{\"run\":\"run-diag\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"p-spec\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol0_ident},\"core_budget\":{cb},\"report_options\":{{}}}},\"primary_run\":{{\"run\":\"run-pol-69\",\"worker_epoch\":\"1\"}},\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":10,\"page_items\":64}},\"event_kinds\":[\"rule-match\"]}}"
        ),
    );
    let mismatched_diag_res = parse_json(&engine.handle_json_only(&mismatched_diag));
    assert_eq!(
        mismatched_diag_res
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

    // 3. Zero optional budget with refused_candidate=true reports incomplete candidate and non-established ev-eval-opt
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
fn diagnose_produces_authoritative_stages_work_breakdown_snapshots_and_normalization_lens() {
    let mut engine = DemoEngine::new();
    let ed = text_policy::Edition::latest().unwrap();
    let prov = provider_stub_json(ed.id(), ed.digest());

    let prose_doc = format!(
        "{{\"schema\":1,\"edition\":\"{}\",\"field\":\"prose@1\",\"repertoire\":{{\"mode\":\"unrestricted\"}}}}",
        ed.id()
    );
    let comp = compile_policy(&mut engine, &prose_doc);
    let pol_ident = comp
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap()
        .get("policy")
        .unwrap()
        .to_canonical_string();
    let cb = "{\"input_bytes\":\"65536\",\"output_bytes\":\"65536\",\"working_storage_bytes\":\"65536\",\"work\":\"100000\",\"optional_work\":\"100000\",\"optional_storage_bytes\":\"65536\"}";

    // Test canonical normalization lens cases + stage trace + work breakdown
    let cases = [
        ("diag-e-acute", "e\u{0301}", false, false, true, false),
        ("diag-precomposed", "é", true, false, true, false),
        ("diag-cafe", "Cafe\u{0301}", false, false, true, false),
        ("diag-0344", "\u{0344}", true, false, false, false),
        (
            "diag-hangul",
            "\u{AC00}\u{1100}\u{1161}",
            true,
            false,
            true,
            false,
        ),
        (
            "diag-blocked",
            "e\u{030A}\u{0301}",
            false,
            false,
            false,
            true,
        ),
        (
            "diag-ccc-reorder",
            "e\u{0301}\u{0323}",
            false,
            true,
            true,
            false,
        ),
    ];

    for (idx, (spec_id, text, expect_decomp, expect_order, expect_comp, expect_blocked)) in
        cases.iter().enumerate()
    {
        let _ = register_bytes(&mut engine, spec_id, "1", "1", text.as_bytes());
        let prim_run = format!("prim-{idx}");
        let eval_req = envelope(
            &format!("eval-{idx}"),
            "1",
            &format!(
                "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"{prim_run}\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"{spec_id}\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol_ident},\"core_budget\":{cb},\"report_options\":{{\"counts\":true,\"findings\":64,\"observations\":0,\"refused_candidate\":true,\"edit_map\":true}}}}}}"
            ),
        );
        let eval_res = parse_json(&engine.handle_json_only(&eval_req));
        assert_eq!(
            eval_res
                .as_object()
                .unwrap()
                .get("status")
                .unwrap()
                .as_str(),
            Some("ok")
        );

        let diag_run = format!("diag-{idx}");
        let diag_req = envelope(
            &format!("diag-req-{idx}"),
            "1",
            &format!(
                "{{\"op\":\"diagnose\",\"key\":{{\"run\":\"{diag_run}\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"{spec_id}\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol_ident},\"core_budget\":{cb},\"report_options\":{{\"counts\":true,\"findings\":64,\"observations\":0,\"refused_candidate\":true,\"edit_map\":true}}}},\"primary_run\":{{\"run\":\"{prim_run}\",\"worker_epoch\":\"1\"}},\"budget\":{{\"work\":\"10000\",\"retained_bytes\":\"1048576\",\"serialized_bytes\":\"262144\",\"events\":4096,\"page_items\":256}},\"event_kinds\":[]}}"
            ),
        );
        let diag_res = parse_json(&engine.handle_json_only(&diag_req));
        let diag_obj = diag_res.as_object().unwrap();
        assert_eq!(diag_obj.get("status").unwrap().as_str(), Some("ok"));
        let frame = diag_obj
            .get("operation")
            .unwrap()
            .as_object()
            .unwrap()
            .get("frame")
            .unwrap()
            .as_object()
            .unwrap();

        // 1. Verified diagnostic binding
        let bindings = frame
            .get("diagnostic_bindings")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(bindings.len(), 1);
        assert_eq!(
            bindings[0]
                .as_object()
                .unwrap()
                .get("status")
                .unwrap()
                .as_str(),
            Some("verified-corresponding")
        );

        // 2. Stages available + work breakdown sum == mandatory_work_used
        let stages = frame.get("stages").unwrap().as_object().unwrap();
        assert_eq!(stages.get("status").unwrap().as_str(), Some("available"));
        let stage_items = stages.get("value").unwrap().as_array().unwrap();
        assert_eq!(stage_items.len(), 9);
        let stage_work_sum: u64 = stage_items
            .iter()
            .map(|st| {
                st.as_object()
                    .unwrap()
                    .get("exclusive_mandatory_work")
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .get("value")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap()
            })
            .sum();

        let meta = frame.get("metadata").unwrap().as_object().unwrap();
        let wb = meta.get("work_breakdown").unwrap().as_object().unwrap();
        let mandatory_work: u64 = wb
            .get("mandatory_work_used")
            .unwrap()
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let unattr: u64 = wb
            .get("unattributed_mandatory_work")
            .unwrap()
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(stage_work_sum + unattr, mandatory_work);
        assert_eq!(unattr, 0);

        // 3. Normalization lens
        let norm = frame.get("normalization").unwrap().as_object().unwrap();
        assert_eq!(norm.get("status").unwrap().as_str(), Some("available"));
        let norm_items = norm
            .get("value")
            .unwrap()
            .as_object()
            .unwrap()
            .get("items")
            .unwrap()
            .as_array()
            .unwrap();
        for item in norm_items {
            assert_eq!(
                item.as_object().unwrap().get("method").unwrap().as_str(),
                Some("canonical-construction")
            );
        }
        let has_kind = |k: &str| {
            norm_items
                .iter()
                .any(|it| it.as_object().unwrap().get("kind").unwrap().as_str() == Some(k))
        };
        assert_eq!(has_kind("decomposition"), *expect_decomp, "case {spec_id}");
        assert_eq!(
            has_kind("canonical-ordering"),
            *expect_order,
            "case {spec_id}"
        );
        assert_eq!(has_kind("composition"), *expect_comp, "case {spec_id}");
        assert_eq!(
            has_kind("blocked-composition"),
            *expect_blocked,
            "case {spec_id}"
        );

        let norm_lens = meta.get("normalization_lens").unwrap().as_object().unwrap();
        assert_eq!(
            norm_lens.get("kind").unwrap().as_str(),
            Some("explanatory-canonical-construction")
        );
        assert_eq!(
            norm_lens
                .get("nfkc")
                .unwrap()
                .as_object()
                .unwrap()
                .get("status")
                .unwrap()
                .as_str(),
            Some("unavailable")
        );
    }

    // 4. Forced trace-budget exhaustion (max_events: 1) returns partial trace and preserves primary run
    let exh_req = envelope(
        "diag-exhaust-1",
        "1",
        &format!(
            "{{\"op\":\"diagnose\",\"key\":{{\"run\":\"diag-exh-1\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"diag-cafe\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol_ident},\"core_budget\":{cb},\"report_options\":{{}}}},\"primary_run\":{{\"run\":\"prim-2\",\"worker_epoch\":\"1\"}},\"budget\":{{\"work\":\"10000\",\"retained_bytes\":\"1048576\",\"serialized_bytes\":\"262144\",\"events\":1,\"page_items\":64}},\"event_kinds\":[]}}"
        ),
    );
    let exh_res = parse_json(&engine.handle_json_only(&exh_req));
    let exh_frame = exh_res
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
    let exh_stages = exh_frame.get("stages").unwrap().as_object().unwrap();
    assert_eq!(exh_stages.get("status").unwrap().as_str(), Some("partial"));
    assert_eq!(
        exh_stages.get("value").unwrap().as_array().unwrap().len(),
        1
    );
    let exh_trace = exh_frame
        .get("metadata")
        .unwrap()
        .as_object()
        .unwrap()
        .get("trace")
        .unwrap()
        .as_object()
        .unwrap();
    assert_eq!(exh_trace.get("truncated"), Some(&JcsValue::Bool(true)));

    // Primary run prim-2 is still intact and readable via read-value!
    let read_prim = envelope(
        "read-prim-2",
        "1",
        "{\"op\":\"read-value\",\"run\":{\"run\":\"prim-2\",\"worker_epoch\":\"1\"},\"value\":\"val-prim-2-accepted\",\"range\":{\"value\":\"val-prim-2-accepted\",\"space\":\"space-prim-2-accepted\",\"start\":0,\"end\":5},\"query\":\"q-prim\",\"budget\":{\"work\":\"1000\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":64}}",
    );
    let read_res = parse_json(&engine.handle_json_only(&read_prim));
    assert_eq!(
        read_res
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("ok")
    );

    // 5. Malformed diagnose requests fail closed
    // 5a: unknown event_kind
    let bad_ek = envelope(
        "diag-bad-ek",
        "1",
        &format!(
            "{{\"op\":\"diagnose\",\"key\":{{\"run\":\"diag-bad-ek\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"diag-cafe\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol_ident},\"core_budget\":{cb},\"report_options\":{{}}}},\"primary_run\":{{\"run\":\"prim-2\",\"worker_epoch\":\"1\"}},\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":10,\"page_items\":64}},\"event_kinds\":[\"invented-kind\"]}}"
        ),
    );
    let bad_ek_res = parse_json(&engine.handle_json_only(&bad_ek));
    assert_eq!(
        bad_ek_res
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

    // 5b: key.run == primary_run.run
    let same_run = envelope(
        "diag-same-run",
        "1",
        &format!(
            "{{\"op\":\"diagnose\",\"key\":{{\"run\":\"prim-2\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"diag-cafe\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol_ident},\"core_budget\":{cb},\"report_options\":{{}}}},\"primary_run\":{{\"run\":\"prim-2\",\"worker_epoch\":\"1\"}},\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":10,\"page_items\":64}},\"event_kinds\":[]}}"
        ),
    );
    let same_run_res = parse_json(&engine.handle_json_only(&same_run));
    assert_eq!(
        same_run_res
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

    // 5c: released/unknown primary_run
    let missing_run = envelope(
        "diag-missing-run",
        "1",
        &format!(
            "{{\"op\":\"diagnose\",\"key\":{{\"run\":\"diag-missing\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"diag-cafe\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}},\"policy\":{pol_ident},\"core_budget\":{cb},\"report_options\":{{}}}},\"primary_run\":{{\"run\":\"no-such-run\",\"worker_epoch\":\"1\"}},\"budget\":{{\"work\":\"100\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":10,\"page_items\":64}},\"event_kinds\":[]}}"
        ),
    );
    let missing_run_res = parse_json(&engine.handle_json_only(&missing_run));
    assert_eq!(
        missing_run_res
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
fn inspect_range_flood_does_not_evict_retained_evaluation_run_and_project_refreshes_lru() {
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
        .get("edition")
        .unwrap()
        .as_object()
        .unwrap();
    let prov = provider_stub_json(
        ed.get("id").unwrap().as_str().unwrap(),
        ed.get("digest").unwrap().as_str().unwrap(),
    );

    register_bytes(&mut engine, "spec-lru", "1", "1", b"Cafe\xcc\x81");
    let comp = compile_policy(
        &mut engine,
        r#"{"schema":"policy-document@1","field":"prose@1","repertoire":{"mode":"unrestricted"}}"#,
    );
    let pol_ident = comp
        .as_object()
        .unwrap()
        .get("operation")
        .unwrap()
        .as_object()
        .unwrap()
        .get("result")
        .unwrap()
        .as_object()
        .unwrap()
        .get("policy")
        .unwrap()
        .to_canonical_string();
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
                "{{\"op\":\"inspect-range\",\"key\":{{\"run\":\"anat-1-{i}\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"spec-lru\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{prov},\"analysis_options\":{{}}}},\"range\":{{\"value\":\"val-spec-lru-1-orig\",\"space\":\"space-spec-lru-1-orig-utf8-raw\",\"start\":0,\"end\":6}},\"query\":\"q-{i}\",\"lenses\":[\"scalars\",\"graphemes\"],\"budget\":{{\"work\":\"4096\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":32}}}}"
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

    let proj_req = |qid: &str, run_id: &str| {
        envelope(
            qid,
            "1",
            &format!(
                "{{\"op\":\"project\",\"run\":{{\"run\":\"{run_id}\",\"worker_epoch\":\"1\"}},\"range\":{{\"value\":\"val-run-1-1-accepted\",\"space\":\"space-run-1-1-accepted\",\"start\":3,\"end\":5}},\"target\":\"val-run-1-1-orig\",\"direction\":\"backward\",\"budget\":{{\"work\":\"4096\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":32}}}}"
            ),
        )
    };
    let _ = (acc_val_id, acc_space_id);

    let p_after_anat = parse_json(&engine.handle_json_only(&proj_req("proj-anat", "run-1-1")));
    assert_eq!(
        p_after_anat
            .as_object()
            .unwrap()
            .get("status")
            .unwrap()
            .as_str(),
        Some("ok")
    );

    // Fill remaining 31 evaluation slots (run-1-2..=run-1-32), refresh run-1-1 via project, then add run-1-33
    for i in 2..=32 {
        let r = parse_json(&engine.handle_json_only(&eval_req(&format!("run-1-{i}"))));
        assert_eq!(
            r.as_object().unwrap().get("status").unwrap().as_str(),
            Some("ok")
        );
    }
    let p_refresh = parse_json(&engine.handle_json_only(&proj_req("proj-refresh", "run-1-1")));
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
    let p_kept = parse_json(&engine.handle_json_only(&proj_req("proj-kept", "run-1-1")));
    assert_eq!(
        p_kept.as_object().unwrap().get("status").unwrap().as_str(),
        Some("ok")
    );
    let r2_evicted = parse_json(&engine.handle_json_only(&envelope(
        "proj-r2",
        "1",
        "{\"op\":\"project\",\"run\":{\"run\":\"run-1-2\",\"worker_epoch\":\"1\"},\"range\":{\"value\":\"val-run-1-2-accepted\",\"space\":\"space-run-1-2-accepted\",\"start\":0,\"end\":1},\"target\":\"val-run-1-2-orig\",\"direction\":\"backward\",\"budget\":{\"work\":\"4096\",\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"events\":0,\"page_items\":32}}",
    )));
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
