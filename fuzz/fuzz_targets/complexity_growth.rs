#![no_main]

use std::time::Duration;

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use text_policy::inspection::review::{Medium, ReviewRequest, ReviewStream};
use text_policy::stream::{AdmitStream, StreamEncoding, StreamOptions};
use text_policy::{Edition, Input, OperationError, Options, Policy};
use text_policy_fuzz::FuzzPolicy;

// All three sizes are strictly above the 1 KiB chunk size so a one-time chunk-boundary phase
// transition (e.g. entering mid-word on chunk 2) shows ~2.0x on the second doubling instead of
// triggering a false quadratic alarm.
const CHUNK_BYTES: usize = 1_024;
const N1: usize = 4_096;
const N2: usize = 8_192;
const N3: usize = 16_384;

#[derive(Debug, Arbitrary)]
struct Case {
    policy: FuzzPolicy,
    entry: u8,
    medium_file: bool,
    prefix: Vec<u8>,
    unit: Vec<u8>,
    suffix: Vec<u8>,
}

fn thread_cpu() -> Option<Duration> {
    std::thread::yield_now();
    let stat = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let nanos = stat.split_whitespace().next()?.parse().ok()?;
    Some(Duration::from_nanos(nanos))
}

fn make_input(prefix: &[u8], unit: &[u8], suffix: &[u8], target: usize) -> String {
    let p = String::from_utf8_lossy(prefix);
    let u = String::from_utf8_lossy(unit);
    let s = String::from_utf8_lossy(suffix);
    if u.is_empty() {
        return format!("{p}{s}");
    }
    let avail = target.saturating_sub(p.len() + s.len());
    let reps = (avail / u.len()).max(1);
    let mut out = String::with_capacity(p.len() + u.len() * reps + s.len());
    out.push_str(&p);
    for _ in 0..reps {
        out.push_str(&u);
    }
    out.push_str(&s);
    out
}

/// Bytes the engine's scanning loops examined running `entry` on `text`: deterministic, so a
/// restarting scan shows on every run, whatever the load.
fn examined_once(policy: &Policy, entry: u8, medium: Medium, text: &str) -> u64 {
    let _ = text_policy::scan_meter::take();
    let _ = run_once(policy, entry, medium, text);
    text_policy::scan_meter::take()
}

fn measure_once(policy: &Policy, entry: u8, medium: Medium, text: &str) -> Option<Duration> {
    let start = thread_cpu()?;
    if !run_once(policy, entry, medium, text) {
        return Some(Duration::ZERO);
    }
    let end = thread_cpu()?;
    Some(end.saturating_sub(start))
}

/// Run `entry` on `text`; false if the review request cannot be built.
fn run_once(policy: &Policy, entry: u8, medium: Medium, text: &str) -> bool {
    match entry % 3 {
        0 => {
            let opts = Options::for_max_input(text.len().max(1024) as u64);
            let _ = policy.admit(Input::Str(text), &opts);
        }
        1 => {
            let mut sink = |_: &str| -> Result<(), OperationError> { Ok(()) };
            let mut stream = AdmitStream::new(
                policy,
                StreamEncoding::Utf8,
                StreamOptions::new(),
                &mut sink,
            );
            for chunk in text.as_bytes().chunks(CHUNK_BYTES) {
                if stream.feed(chunk).is_err() {
                    break;
                }
            }
            let _ = stream.finish();
        }
        _ => {
            let Ok(req) = ReviewRequest::new(Edition::U18_0_2026, medium) else {
                return false;
            };
            let opts = Options::for_max_input(text.len().max(1024) as u64);
            let mut stream = ReviewStream::new(req, StreamEncoding::Utf8, opts);
            for chunk in text.as_bytes().chunks(CHUNK_BYTES) {
                if stream.feed(chunk).is_err() {
                    break;
                }
            }
            let _ = stream.finish();
        }
    }
    true
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(case) = Case::arbitrary(&mut u) else {
        return;
    };
    if case.unit.is_empty()
        || case.unit.len() > 32
        || case.prefix.len() > 32
        || case.suffix.len() > 32
    {
        return;
    }
    let policy = case.policy.build_unlimited();
    let medium = if case.medium_file {
        Medium::File
    } else {
        Medium::String
    };
    let s1 = make_input(&case.prefix, &case.unit, &case.suffix, N1);
    let s2 = make_input(&case.prefix, &case.unit, &case.suffix, N2);
    let s3 = make_input(&case.prefix, &case.unit, &case.suffix, N3);
    if s2.len() < s1.len() * 3 / 2 || s3.len() < s2.len() * 3 / 2 {
        return;
    }

    // Linear work grows about 2x per doubling of the input; a scan that restarts from an earlier
    // point grows about 4x.
    let (e1, e2, e3) = (
        examined_once(&policy, case.entry, medium, &s1),
        examined_once(&policy, case.entry, medium, &s2),
        examined_once(&policy, case.entry, medium, &s3),
    );
    let grows = |a: u64, b: u64| b as f64 / a.max(1) as f64;
    if e3 > 1 << 20 && grows(e1, e2) > 3.2 && grows(e2, e3) > 3.2 {
        panic!(
            "bytes examined grow super-linearly: entry={} e1={e1} e2={e2} e3={e3} len1={} len2={} len3={} policy={policy} prefix={:?} unit={:?} suffix={:?}",
            case.entry % 3,
            s1.len(),
            s2.len(),
            s3.len(),
            case.prefix,
            case.unit,
            case.suffix,
        );
    }

    let (Some(t1), Some(t2), Some(t3)) = (
        measure_once(&policy, case.entry, medium, &s1),
        measure_once(&policy, case.entry, medium, &s2),
        measure_once(&policy, case.entry, medium, &s3),
    ) else {
        return;
    };
    let floor = Duration::from_micros(50);
    let ratio = |a: Duration, b: Duration| b.as_secs_f64() / a.max(floor).as_secs_f64();
    if t3 > Duration::from_millis(5) && ratio(t1, t2) > 3.2 && ratio(t2, t3) > 3.2 {
        let (mut b1, mut b2, mut b3) = (t1, t2, t3);
        for _ in 0..2 {
            if let (Some(a), Some(b), Some(c)) = (
                measure_once(&policy, case.entry, medium, &s1),
                measure_once(&policy, case.entry, medium, &s2),
                measure_once(&policy, case.entry, medium, &s3),
            ) {
                b1 = b1.min(a);
                b2 = b2.min(b);
                b3 = b3.min(c);
            }
        }
        let r12 = ratio(b1, b2);
        let r23 = ratio(b2, b3);
        if b3 > Duration::from_millis(5) && r12 > 3.2 && r23 > 3.2 {
            panic!(
                "super-linear growth detected: entry={} r12={r12:.2}x r23={r23:.2}x t1={b1:?} t2={b2:?} t3={b3:?} len1={} len2={} len3={} policy={policy} prefix={:?} unit={:?} suffix={:?}",
                case.entry % 3,
                s1.len(),
                s2.len(),
                s3.len(),
                case.prefix,
                case.unit,
                case.suffix,
            );
        }
    }
});
