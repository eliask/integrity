//! The debugger's ceiling on the bytes its retained runs hold.
#![allow(clippy::panic, clippy::unwrap_used, clippy::expect_used)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[allow(dead_code)]
#[path = "../../text-policy/src/json.rs"]
mod json;
use json::JcsValue;

use text_policy_debugger::{CORE_OPTIONS, DemoEngine, MAX_RETAINED_RUN_BYTES, MAX_SPECIMEN_BYTES};

/// Counts the bytes allocated and not yet freed, as requested of the allocator.
struct Live;

static LIVE: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards every call to `System` unchanged and only counts the sizes.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Live {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract for `alloc` holds for `System`.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract for `dealloc` holds for `System`.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller's contract for `realloc` holds for `System`.
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            LIVE.fetch_add(new_size, Ordering::Relaxed);
        }
        new
    }
}

#[global_allocator]
static ALLOCATOR: Live = Live;

/// The live-byte count is shared, so the tests here run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn parse_json(s: &str) -> JcsValue {
    JcsValue::parse_with_limits(
        s.as_bytes(),
        json::ParseLimits::new(16 * 1024 * 1024, 32, 65_536, 65_536),
    )
    .unwrap_or_else(|e| panic!("valid JSON response: {e:?}"))
}

fn at<'a>(value: &'a JcsValue, path: &[&str]) -> &'a JcsValue {
    path.iter().fold(value, |v, key| {
        v.as_object()
            .and_then(|o| o.get(key))
            .unwrap_or_else(|| panic!("missing {key} in {path:?}"))
    })
}

fn envelope(req_id: &str, op_json: &str) -> String {
    format!(
        "{{\"schema\":{{\"family\":\"text-policy-debugger\",\"major\":0,\"minor\":3}},\"request\":\"{req_id}\",\"worker_epoch\":\"1\",\"operation\":{op_json}}}"
    )
}

fn register(engine: &mut DemoEngine, spec_id: &str, bytes: &[u8]) {
    let len = bytes.len();
    let req = envelope(
        &format!("reg-{spec_id}"),
        &format!(
            "{{\"op\":\"register-specimen\",\"specimen\":{{\"id\":\"{spec_id}\",\"revision\":\"1\",\"kind\":\"bytes\",\"length\":{len},\"origin\":\"preset\",\"payload\":{{\"buffer\":{{\"id\":\"buf-{spec_id}\",\"byte_length\":{len},\"residency\":\"host-copy\"}},\"serialization\":\"bytes\"}}}}}}"
        ),
    );
    let reply = parse_json(&engine.handle_json(&req, Some(bytes)).json);
    assert_eq!(at(&reply, &["status"]).as_str(), Some("ok"));
}

/// The pinned string of `policy_string`, as the JSON string a run key names it by.
fn compile(engine: &mut DemoEngine, policy_string: &str) -> String {
    let input = JcsValue::String(policy_string.to_owned()).to_canonical_string();
    let reply = parse_json(
        &engine
            .handle_json(
                &envelope(
                    "compile",
                    &format!("{{\"op\":\"compile-policy\",\"policy_string\":{input}}}"),
                ),
                None,
            )
            .json,
    );
    let pinned = at(&reply, &["operation", "result", "policy", "pinned"])
        .as_str()
        .unwrap();
    JcsValue::String(pinned.to_owned()).to_canonical_string()
}

fn provider(engine: &mut DemoEngine) -> String {
    let reply =
        parse_json(&engine.handle_json_only(&envelope("caps", "{\"op\":\"capabilities\"}")));
    at(&reply, &["operation", "capabilities", "provider"]).to_canonical_string()
}

/// Evaluate `spec_id` as run `run` with the caps the debugger announces and the report options of
/// its page; the envelope status.
fn evaluate(
    engine: &mut DemoEngine,
    provider: &str,
    policy: &str,
    spec_id: &str,
    run: &str,
) -> String {
    let caps = format!(
        "{{\"input_bytes\":\"{}\",\"output_bytes\":\"{}\",\"storage_bytes\":\"{}\"}}",
        CORE_OPTIONS.input_bytes(),
        CORE_OPTIONS.output_bytes(),
        CORE_OPTIONS.storage_bytes()
    );
    let req = envelope(
        &format!("eval-{run}"),
        &format!(
            "{{\"op\":\"evaluate\",\"key\":{{\"run\":\"{run}\",\"worker_epoch\":\"1\",\"specimen\":{{\"id\":\"{spec_id}\",\"revision\":\"1\"}},\"interpretation\":{{\"kind\":\"raw-bytes\",\"encoding\":\"utf-8\"}},\"provider\":{provider},\"analysis_options\":{{}},\"policy\":{policy},\"core_options\":{caps},\"report_options\":{{\"characters\":256,\"skip_plain_whitespace\":true}}}}}}"
        ),
    );
    let reply = parse_json(&engine.handle_json(&req, None).json);
    at(&reply, &["status"]).as_str().unwrap().to_owned()
}

/// `unit` repeated to the largest specimen.
fn specimen(unit: &str) -> Vec<u8> {
    unit.repeat(MAX_SPECIMEN_BYTES / unit.len()).into_bytes()
}

/// `prose@1` with the space variants repair, which `prose@1` alone leaves out, so that no-break
/// spaces fill the ledger.
const POLICY: &str = "prose@1:latin@1:space-variants@1=repair";

/// Specimens at the largest size whose runs keep the most: repairs fill the ledger, and
/// characters the page marks fill the violations and the characters.
const CLASSES: [(&str, &str); 5] = [
    ("nbsp-repairs", "a\u{A0}"),
    ("crlf-lines", "a\r\n"),
    ("decomposed-e", "e\u{301} "),
    ("zwsp-every-char", "\u{200B}"),
    ("mixed-script-word", "a\u{430}"),
];

fn release(engine: &mut DemoEngine, run: &str) {
    let reply = parse_json(&engine.handle_json_only(&envelope(
        &format!("release-{run}"),
        &format!("{{\"op\":\"release-run\",\"run\":{{\"run\":\"{run}\",\"worker_epoch\":\"1\"}}}}"),
    )));
    assert_eq!(at(&reply, &["status"]).as_str(), Some("ok"));
}

/// The envelope status of reading the first byte of `run`'s accepted text.
fn read_accepted(engine: &mut DemoEngine, run: &str) -> String {
    let reply = parse_json(&engine.handle_json_only(&envelope(
        &format!("read-{run}"),
        &format!(
            "{{\"op\":\"read-value\",\"run\":{{\"run\":\"{run}\",\"worker_epoch\":\"1\"}},\"value\":\"val-{run}-accepted\",\"range\":{{\"value\":\"val-{run}-accepted\",\"space\":\"space-{run}-accepted\",\"start\":0,\"end\":1}},\"query\":\"q-{run}\",\"budget\":{{\"retained_bytes\":\"65536\",\"serialized_bytes\":\"65536\",\"page_items\":1}}}}"
        ),
    )));
    at(&reply, &["status"]).as_str().unwrap().to_owned()
}

#[test]
fn held_bytes_cover_what_a_run_keeps() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut engine = DemoEngine::new();
    let provider = provider(&mut engine);
    let policy = compile(&mut engine, POLICY);
    // The first evaluation also grows the engine's own state once; warm it so only the run counts.
    register(&mut engine, "warm", &specimen("a"));
    assert_eq!(
        evaluate(&mut engine, &provider, &policy, "warm", "run-warm"),
        "ok"
    );
    release(&mut engine, "run-warm");
    for (name, unit) in CLASSES {
        register(&mut engine, name, &specimen(unit));
        let run = format!("run-{name}");
        let live_before = LIVE.load(Ordering::Relaxed);
        let status = evaluate(&mut engine, &provider, &policy, name, &run);
        let live = LIVE.load(Ordering::Relaxed).saturating_sub(live_before);
        let held = engine.retained_run_bytes();
        println!("{name}: {status}, live {live}, held {held}");
        assert_eq!(status, "ok", "{name}");
        assert!(
            u64::try_from(live).unwrap() <= held,
            "{name}: the run keeps {live} bytes, more than the {held} it counts"
        );
        release(&mut engine, &run);
        assert_eq!(engine.retained_run_bytes(), 0);
    }
}

#[test]
fn runs_past_the_byte_ceiling_evict_the_oldest() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut engine = DemoEngine::new();
    let provider = provider(&mut engine);
    let policy = compile(&mut engine, POLICY);
    register(&mut engine, "nbsp", &specimen("a\u{A0}"));
    assert_eq!(
        evaluate(&mut engine, &provider, &policy, "nbsp", "run-0"),
        "ok"
    );
    let held = engine.retained_run_bytes();
    let fit = MAX_RETAINED_RUN_BYTES / held;
    println!("one run holds {held} bytes; {fit} fit under {MAX_RETAINED_RUN_BYTES}");
    assert!(
        fit >= 2,
        "the ceiling keeps two runs of the largest specimen"
    );
    assert!(
        fit < 32,
        "the byte ceiling evicts before the count ceiling does"
    );
    for i in 1..=fit {
        assert_eq!(
            evaluate(&mut engine, &provider, &policy, "nbsp", &format!("run-{i}")),
            "ok"
        );
        assert!(engine.retained_run_bytes() <= MAX_RETAINED_RUN_BYTES);
    }
    assert_eq!(
        read_accepted(&mut engine, "run-0"),
        "error",
        "the oldest run is evicted"
    );
    assert_eq!(read_accepted(&mut engine, &format!("run-{fit}")), "ok");
    assert_eq!(
        read_accepted(&mut engine, &format!("run-{}", fit - 1)),
        "ok"
    );
}
