//! External-API integration tests for the public adapter seam:
//! forward span projection across BOM/repairs, fail-closed adapter handling,
//! mandatory `AdmissionRequirements`, and shared `Execution` budget isolation.

use std::error::Error;
use std::fmt;
use std::ops::Range;

use bounded_unicode::{Edition, Meter};
use text_policy::{
    Accepted, AdmissionRequirements, Affinity, Anchor, Budget, DecidingRefusal, DecidingTarget,
    EditMap, Execution, ExecutionError, Exhaustion, IngressConfig, Input, Outcome, PackId,
    PolicyBuilder, Profile, ProjectedSpan, RefusalClass, RefusalReason, RepairLedger, Repertoire,
    ReportOptions, RuleId, SectionState, SourceId, Span, Workspace,
};

#[derive(Debug)]
struct TestErr(String);

impl fmt::Display for TestErr {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

impl Error for TestErr {}

fn err(msg: impl Into<String>) -> Box<dyn Error> {
    Box::new(TestErr(msg.into()))
}

fn bom_nfc_paste_profile() -> Result<Profile, Box<dyn Error>> {
    let resolved = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .allow(PackId::LATIN_V1)
        .ingress(IngressConfig::strip_encoded_signature())
        .repair(RuleId::PASTE_DEBRIS_V1)
        .repair(RuleId::NON_NFC_V1)
        .build()?;
    Ok(Profile::from_resolved_policy(resolved)?)
}

fn generous_budget() -> Budget {
    Budget::for_max_input(4096)
}

#[derive(Debug, PartialEq, Eq)]
enum AdapterVerdict {
    Admitted { text: String, facet: Range<usize> },
    Refused(&'static str),
    Incomplete(Exhaustion),
}

fn admit_field_with_facet(
    profile: &Profile,
    raw_bytes: &[u8],
    facet_original: Range<u64>,
    exec: &mut Execution<'_>,
    ws: &mut Workspace,
    options: &ReportOptions,
) -> Result<AdapterVerdict, Box<dyn Error>> {
    let handle = match exec.register_source(Input::utf8_bytes(raw_bytes)) {
        Ok(h) => h,
        Err(reg_err) => {
            return Ok(AdapterVerdict::Incomplete(match reg_err {
                text_policy::RegisterError::InputBytesExhausted => Exhaustion::InputBytes,
                text_policy::RegisterError::WorkingStorageExhausted => Exhaustion::WorkingStorage,
                text_policy::RegisterError::WorkExhausted => Exhaustion::Work,
                text_policy::RegisterError::Cancelled => Exhaustion::Cancelled,
                text_policy::RegisterError::AllocationFailed => Exhaustion::AllocationFailed,
                _ => Exhaustion::Internal,
            }));
        }
    };
    let orig_id = handle.id();
    let req = AdmissionRequirements::new().with_require_edit_map(true);
    let eval = profile.evaluate_into_with_requirements(handle, exec, ws, &req, options)?;

    let accepted: &Accepted<'_> = match eval.outcome() {
        Outcome::Pass(acc) => acc,
        Outcome::Refuse(_) => return Ok(AdapterVerdict::Refused("policy")),
        Outcome::Incomplete(ex) => return Ok(AdapterVerdict::Incomplete(*ex)),
    };

    let Some(edit_map) = accepted.edit_map() else {
        return Ok(AdapterVerdict::Incomplete(Exhaustion::Internal));
    };
    let Some(span) = Span::new(orig_id, facet_original.start, facet_original.end) else {
        return Ok(AdapterVerdict::Refused("invalid facet range"));
    };

    let projected = match edit_map.project_span(span, &mut exec.meter()) {
        Ok(proj) => proj,
        Err(ex) => return Ok(AdapterVerdict::Incomplete(ex)),
    };

    match projected {
        ProjectedSpan::Exact(out_span) => {
            let Some(range) = out_span.as_usize_range() else {
                return Ok(AdapterVerdict::Incomplete(Exhaustion::Internal));
            };
            if accepted.as_str().get(range.clone()).is_none() {
                return Ok(AdapterVerdict::Incomplete(Exhaustion::Internal));
            }
            Ok(AdapterVerdict::Admitted {
                text: accepted.as_str().to_owned(),
                facet: range,
            })
        }
        ProjectedSpan::Ambiguous { .. } => Ok(AdapterVerdict::Refused("ambiguous facet boundary")),
        ProjectedSpan::Deleted(_) => Ok(AdapterVerdict::Refused("deleted facet span")),
        ProjectedSpan::Unavailable => Ok(AdapterVerdict::Incomplete(Exhaustion::Work)),
        _ => Ok(AdapterVerdict::Incomplete(Exhaustion::Internal)),
    }
}

struct CountingMeter {
    remaining: u64,
}

impl Meter for CountingMeter {
    type Error = Exhaustion;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
        self.remaining = self.remaining.checked_sub(units).ok_or(Exhaustion::Work)?;
        Ok(())
    }
}

#[test]
fn utf8_bom_and_nfc_project_exact_ambiguous_deleted_and_unavailable() -> Result<(), Box<dyn Error>>
{
    let profile = bom_nfc_paste_profile()?;
    let opts = ReportOptions::new().edit_map(true);

    // Original UTF-8 bytes:
    //   [0, 3)  = EF BB BF (UTF-8 BOM)
    //   [3, 6)  = "e\u{0301}"
    //   [6, 7)  = " "
    //   [7, 12) = "@name"
    let mut raw = vec![0xEF, 0xBB, 0xBF];
    raw.extend_from_slice("e\u{0301} @name".as_bytes());

    let eval = profile.evaluate_with_options(Input::utf8_bytes(&raw), generous_budget(), &opts);
    let Outcome::Pass(acc) = eval.outcome() else {
        return Err(err("expected Pass for BOM + NFC input"));
    };
    assert_eq!(acc.as_str(), "é @name");

    let edit_map: &EditMap = acc
        .edit_map()
        .ok_or_else(|| err("expected EditMap when requested"))?;
    let orig_id = edit_map.original_source().id();
    let out_id = edit_map.output_source().id();
    assert_eq!(acc.consumed_signature(), Span::new(orig_id, 0, 3));

    let mut meter = CountingMeter { remaining: 64 };

    // 1. Exact facet projection: [7, 12) -> [3, 8) ("@name").
    let facet_span = Span::new(orig_id, 7, 12).ok_or_else(|| err("bad span"))?;
    let projected_facet = edit_map
        .project_span(facet_span, &mut meter)
        .map_err(|e| err(format!("unexpected meter failure: {e}")))?;
    assert_eq!(
        projected_facet,
        ProjectedSpan::Exact(Span::new(out_id, 3, 8).ok_or_else(|| err("bad span"))?)
    );
    assert_eq!(acc.as_str().get(3..8), Some("@name"));

    // 2. Boundary splitting inside "e\u{0301}" ([3, 6)) -> Ambiguous covering [0, 2).
    let split_span = Span::new(orig_id, 3, 4).ok_or_else(|| err("bad span"))?;
    let projected_split = edit_map
        .project_span(split_span, &mut meter)
        .map_err(|e| err(format!("unexpected meter failure: {e}")))?;
    assert_eq!(
        projected_split,
        ProjectedSpan::Ambiguous {
            covering: Span::new(out_id, 0, 2).ok_or_else(|| err("bad span"))?,
        }
    );

    // 3. Stripped BOM [0, 3) -> Deleted at output offset 0.
    let bom_span = Span::new(orig_id, 0, 3).ok_or_else(|| err("bad span"))?;
    let projected_bom = edit_map
        .project_span(bom_span, &mut meter)
        .map_err(|e| err(format!("unexpected meter failure: {e}")))?;
    assert_eq!(
        projected_bom,
        ProjectedSpan::Deleted(Anchor::new(out_id, 0, Affinity::Left))
    );

    // 4. Deleted ZWSP inside the body also maps to Deleted.
    let mut raw_zwsp = vec![0xEF, 0xBB, 0xBF];
    raw_zwsp.extend_from_slice("\u{200B}e\u{0301} @name".as_bytes());
    let eval_zwsp =
        profile.evaluate_with_options(Input::utf8_bytes(&raw_zwsp), generous_budget(), &opts);
    let Outcome::Pass(acc_zwsp) = eval_zwsp.outcome() else {
        return Err(err("expected Pass for BOM + ZWSP + NFC input"));
    };
    assert_eq!(acc_zwsp.as_str(), "é @name");
    let map_zwsp = acc_zwsp
        .edit_map()
        .ok_or_else(|| err("expected EditMap on zwsp case"))?;
    let zwsp_orig = map_zwsp.original_source().id();
    let zwsp_out = map_zwsp.output_source().id();
    // ZWSP spans [3, 6) after 3-byte BOM.
    let zwsp_span = Span::new(zwsp_orig, 3, 6).ok_or_else(|| err("bad span"))?;
    assert_eq!(
        map_zwsp
            .project_span(zwsp_span, &mut meter)
            .map_err(|e| err(format!("unexpected meter failure: {e}")))?,
        ProjectedSpan::Deleted(Anchor::new(zwsp_out, 0, Affinity::Left))
    );
    // Facet "@name" spans [10, 15) -> [3, 8).
    let zwsp_facet = Span::new(zwsp_orig, 10, 15).ok_or_else(|| err("bad span"))?;
    assert_eq!(
        map_zwsp
            .project_span(zwsp_facet, &mut meter)
            .map_err(|e| err(format!("unexpected meter failure: {e}")))?,
        ProjectedSpan::Exact(Span::new(zwsp_out, 3, 8).ok_or_else(|| err("bad span"))?)
    );

    // 5. Tight-work exhaustion during projection returns ProjectedSpan::Unavailable via try_project_span
    //    and Err(Exhaustion::Work) via project_span.
    let mut empty_meter = CountingMeter { remaining: 0 };
    assert_eq!(
        edit_map.project_span(facet_span, &mut empty_meter),
        Err(Exhaustion::Work)
    );
    assert_eq!(
        edit_map.try_project_span(facet_span, &mut empty_meter),
        ProjectedSpan::Unavailable
    );

    // Out-of-bounds span also returns ProjectedSpan::Unavailable without panicking.
    let oob_span = Span::new(orig_id, 0, 999).ok_or_else(|| err("bad span"))?;
    assert_eq!(
        edit_map
            .project_span(oob_span, &mut meter)
            .map_err(|e| err(format!("unexpected meter failure: {e}")))?,
        ProjectedSpan::Unavailable
    );

    Ok(())
}

#[test]
fn adapter_wrapper_refuses_ambiguous_or_deleted_and_returns_incomplete_on_unavailable()
-> Result<(), Box<dyn Error>> {
    let profile = bom_nfc_paste_profile()?;
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);

    let mut raw = vec![0xEF, 0xBB, 0xBF];
    raw.extend_from_slice("e\u{0301} @name".as_bytes());

    // Exact facet -> Admitted
    let mut exec = Execution::new(generous_budget());
    let mut ws = Workspace::new();
    let ok = admit_field_with_facet(&profile, &raw, 7..12, &mut exec, &mut ws, &opts)?;
    assert_eq!(
        ok,
        AdapterVerdict::Admitted {
            text: String::from("é @name"),
            facet: 3..8,
        }
    );
    drop(ok);
    ws.reset();

    // Ambiguous boundary inside "e\u{0301}" -> Refused (never silently accepted as covering range)
    let ambig = admit_field_with_facet(&profile, &raw, 3..4, &mut exec, &mut ws, &opts)?;
    assert_eq!(ambig, AdapterVerdict::Refused("ambiguous facet boundary"));
    ws.reset();

    // Deleted BOM [0, 3) -> Refused
    let deleted = admit_field_with_facet(&profile, &raw, 0..3, &mut exec, &mut ws, &opts)?;
    assert_eq!(deleted, AdapterVerdict::Refused("deleted facet span"));
    ws.reset();

    // Tight work exhaustion leaving zero work for `project_span` -> Incomplete(Work)
    let mut probe_exec = Execution::new(generous_budget());
    let probe_handle = probe_exec.register_source(Input::utf8_bytes(&raw))?;
    let probe_eval = profile.evaluate_into_with_requirements(
        probe_handle,
        &mut probe_exec,
        &mut ws,
        &AdmissionRequirements::new().with_require_edit_map(true),
        &opts,
    )?;
    assert!(matches!(probe_eval.outcome(), Outcome::Pass(_)));
    let exact_admission_work = probe_exec.usage().work();
    drop(probe_eval);
    ws.reset();

    let tight_work_budget = Budget::new()
        .with_input_bytes(4096)
        .with_output_bytes(4096)
        .with_working_storage_bytes(65_536)
        .with_work(exact_admission_work);
    let mut tight_exec = Execution::new(tight_work_budget);
    let incomplete =
        admit_field_with_facet(&profile, &raw, 7..12, &mut tight_exec, &mut ws, &opts)?;
    assert_eq!(incomplete, AdapterVerdict::Incomplete(Exhaustion::Work));

    // Mandatory EditMap requirement fails closed to Incomplete when storage cannot hold EditMap clones.
    let mut probe_no_req = Execution::new(generous_budget());
    let h_no_req = probe_no_req.register_source(Input::utf8_bytes(&raw))?;
    let ev_no_req = profile.evaluate_into_with_requirements(
        h_no_req,
        &mut probe_no_req,
        &mut ws,
        &AdmissionRequirements::new(),
        &opts,
    )?;
    assert!(matches!(ev_no_req.outcome(), Outcome::Pass(_)));
    let no_req_peak = probe_no_req.usage().peak_working_storage_bytes();
    drop(ev_no_req);
    ws.reset();

    let mut tight_storage_exec = Execution::new(
        Budget::new()
            .with_input_bytes(4096)
            .with_output_bytes(4096)
            .with_working_storage_bytes(no_req_peak)
            .with_work(10_000),
    );
    let req_fail = admit_field_with_facet(
        &profile,
        &raw,
        7..12,
        &mut tight_storage_exec,
        &mut ws,
        &opts,
    )?;
    assert_eq!(
        req_fail,
        AdapterVerdict::Incomplete(Exhaustion::WorkingStorage)
    );

    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum SecondFieldSnapshot {
    Pass {
        text: String,
        ledger: RepairLedger,
    },
    Refuse {
        deciding: DecidingRefusal,
        reason: RefusalReason,
    },
}

struct CompositeResult {
    facet: Range<usize>,
    second: SecondFieldSnapshot,
    obs_state_1: SectionState,
    work_used: u64,
    peak_storage: u64,
}

fn run_composite_admission(
    profile_f1: &Profile,
    profile_f2: &Profile,
    raw_f1: &[u8],
    f1_facet: Range<u64>,
    raw_f2: &str,
    side_input_bytes: u64,
    side_output_bytes: u64,
    adapter_scratch_bytes: u64,
    budget: Budget,
    opts_f1: &ReportOptions,
) -> Result<CompositeResult, Box<dyn Error>> {
    let mut exec = Execution::new(budget);
    let mut ws = Workspace::new();

    // Charge external side-input metadata (e.g. serialized facet table) & reserve adapter scratch.
    exec.charge_input_bytes(side_input_bytes)
        .map_err(|ex| err(format!("side input charge failed: {ex}")))?;
    let scratch_res = exec
        .reserve_working_storage(adapter_scratch_bytes)
        .map_err(|ex| err(format!("adapter storage reservation failed: {ex}")))?;

    let h1 = exec.register_source(Input::utf8_bytes(raw_f1))?;
    let h2 = exec.register_source(Input::str(raw_f2))?;
    let orig1_id = h1.id();

    let req1 = AdmissionRequirements::new().with_require_edit_map(true);
    let ev1 = profile_f1.evaluate_into_with_requirements(h1, &mut exec, &mut ws, &req1, opts_f1)?;
    let obs_state_1 = ev1.report().observations_state();

    let projected_facet = match ev1.outcome() {
        Outcome::Pass(acc) => {
            let map = acc
                .edit_map()
                .ok_or_else(|| err("require_edit_map(true) must deliver EditMap on Pass"))?;
            let span = Span::new(orig1_id, f1_facet.start, f1_facet.end)
                .ok_or_else(|| err("invalid facet span"))?;
            match map
                .project_span(span, &mut exec.meter())
                .map_err(|ex| err(format!("facet projection exhausted: {ex}")))?
            {
                ProjectedSpan::Exact(out) => out
                    .as_usize_range()
                    .ok_or_else(|| err("projected range overflow"))?,
                other => {
                    return Err(err(format!(
                        "expected Exact facet projection, got {other:?}"
                    )));
                }
            }
        }
        other => return Err(err(format!("expected field 1 Pass, got {other:?}"))),
    };
    drop(ev1);
    ws.reset();

    // Charge adapter-emitted output bytes (e.g. projected facet envelope) and release scratch.
    exec.charge_output_bytes(side_output_bytes)
        .map_err(|ex| err(format!("side output charge failed: {ex}")))?;
    exec.release_working_storage(scratch_res);

    // Evaluate field 2 on the same Execution & reused Workspace.
    let opts_f2 = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let ev2 = profile_f2.evaluate_into(h2, &mut exec, &mut ws, &opts_f2)?;
    let snap2 = match ev2.outcome() {
        Outcome::Pass(acc) => SecondFieldSnapshot::Pass {
            text: acc.as_str().to_owned(),
            ledger: acc.ledger().clone(),
        },
        Outcome::Refuse(refused) => SecondFieldSnapshot::Refuse {
            deciding: *refused.deciding_refusal(),
            reason: refused.reason().clone(),
        },
        Outcome::Incomplete(ex) => {
            return Err(err(format!(
                "expected field 2 decision, got Incomplete({ex})"
            )));
        }
    };
    drop(ev2);

    let usage = exec.usage();
    Ok(CompositeResult {
        facet: projected_facet,
        second: snap2,
        obs_state_1,
        work_used: usage.work(),
        peak_storage: usage.peak_working_storage_bytes(),
    })
}

#[test]
fn composite_multi_field_admission_isolates_report_options_at_tight_boundary()
-> Result<(), Box<dyn Error>> {
    let profile_f1 = bom_nfc_paste_profile()?;
    let profile_f2 = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .reject(RuleId::BIDI_CONTROLS_V1)
            .limit(text_policy::Unit::Scalars, 128)
            .build()?,
    )?;

    let mut raw_f1 = vec![0xEF, 0xBB, 0xBF];
    raw_f1.extend_from_slice("e\u{0301} @alice".as_bytes());
    let f1_facet = 7..13; // "@alice"
    let side_in = 16;
    let side_out = 12;
    let adapter_scratch = 256;

    let disabled = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false)
        .edit_map(false);
    let option_variants = [
        disabled.clone(),
        ReportOptions::new(),
        ReportOptions::new()
            .counts(true)
            .findings(128)
            .observations(128)
            .refused_candidate(true)
            .edit_map(true),
        ReportOptions::new()
            .counts(true)
            .findings(1)
            .observations(2)
            .refused_candidate(false)
            .edit_map(true),
    ];

    for (raw_f2, expect_pass) in [("ok\rline", true), ("bad\u{202E}txt", false)] {
        let probe_budget = Budget::new()
            .with_input_bytes(1024)
            .with_output_bytes(1024)
            .with_working_storage_bytes(65_536)
            .with_work(100_000);
        let base = run_composite_admission(
            &profile_f1,
            &profile_f2,
            &raw_f1,
            f1_facet.clone(),
            raw_f2,
            side_in,
            side_out,
            adapter_scratch,
            probe_budget,
            &disabled,
        )?;
        assert_eq!(base.facet, 3..9);
        assert_eq!(
            matches!(base.second, SecondFieldSnapshot::Pass { .. }),
            expect_pass
        );
        if !expect_pass && let SecondFieldSnapshot::Refuse { deciding, .. } = &base.second {
            assert_eq!(deciding.class(), RefusalClass::Rule);
            assert_eq!(
                deciding.target(),
                &DecidingTarget::Rule(RuleId::BIDI_CONTROLS_V1)
            );
        }

        // Exact mandatory tight budget sized to minimum work and peak storage.
        let exact_input = u64::try_from(raw_f1.len() + raw_f2.len())? + side_in;
        let exact_output = u64::try_from(raw_f1.len() + raw_f2.len())? + side_out + 64;
        let tight_mandatory = Budget::new()
            .with_input_bytes(exact_input)
            .with_output_bytes(exact_output)
            .with_working_storage_bytes(base.peak_storage)
            .with_work(base.work_used);

        for opts_1 in &option_variants {
            for opt_pool in [None, Some((2, 32)), Some((10_000, 16_384))] {
                let mut budget = tight_mandatory;
                if let Some((ow, os)) = opt_pool {
                    budget = budget
                        .with_optional_work(ow)
                        .with_optional_storage_bytes(os);
                }
                let run = run_composite_admission(
                    &profile_f1,
                    &profile_f2,
                    &raw_f1,
                    f1_facet.clone(),
                    raw_f2,
                    side_in,
                    side_out,
                    adapter_scratch,
                    budget,
                    opts_1,
                )?;
                assert_eq!(run.facet, base.facet);
                assert_eq!(run.second, base.second);
                if opt_pool.is_none() && Some(opts_1) == option_variants.get(2) {
                    assert!(matches!(run.obs_state_1, SectionState::Incomplete(_)));
                }
            }
        }
    }

    // Verify side charges and adapter storage accounting fail closed cleanly when exhausted.
    let mut exec_side = Execution::new(
        Budget::new()
            .with_input_bytes(10)
            .with_output_bytes(10)
            .with_working_storage_bytes(128)
            .with_work(100),
    );
    assert_eq!(
        exec_side.charge_input_bytes(11),
        Err(Exhaustion::InputBytes)
    );
    assert_eq!(
        exec_side.charge_output_bytes(11),
        Err(Exhaustion::OutputBytes)
    );
    let r1 = exec_side
        .reserve_working_storage(128)
        .map_err(|e| err(format!("{e}")))?;
    assert_eq!(exec_side.usage().live_working_storage_bytes(), 128);
    assert_eq!(
        exec_side.reserve_working_storage(1),
        Err(Exhaustion::WorkingStorage)
    );
    exec_side.release_working_storage(r1);
    assert_eq!(exec_side.usage().live_working_storage_bytes(), 0);
    assert_eq!(exec_side.usage().peak_working_storage_bytes(), 128);

    // Foreign handle error check via public ExecutionError.
    let mut foreign_exec = Execution::new(generous_budget());
    let foreign_handle = foreign_exec.register_source(Input::str("abc"))?;
    let mut ws = Workspace::new();
    let foreign_res = profile_f1.evaluate_into(foreign_handle, &mut exec_side, &mut ws, &disabled);
    assert_eq!(foreign_res, Err(ExecutionError::ForeignSource));

    Ok(())
}

#[test]
fn projection_across_deletion_and_normalization_preserves_unedited_annotations()
-> Result<(), Box<dyn Error>> {
    let profile = bom_nfc_paste_profile()?;
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);

    // Original UTF-8:
    //   [0, 3)   = BOM (EF BB BF)
    //   [3, 6)   = ZWSP (E2 80 8B) -> deleted by paste-debris@1
    //   [6, 9)   = "e\u{0301}"     -> NFC to "é" (2 bytes)
    //   [9, 14)  = " #sky"         -> unedited trailing annotation [10, 14) "#sky"
    // Output: "é #sky" -> "#sky" at [3, 7).
    let mut raw = vec![0xEF, 0xBB, 0xBF];
    raw.extend_from_slice("\u{200B}e\u{0301} #sky".as_bytes());

    let mut exec = Execution::new(generous_budget());
    let mut ws = Workspace::new();
    let verdict = admit_field_with_facet(&profile, &raw, 10..14, &mut exec, &mut ws, &opts)?;
    assert_eq!(
        verdict,
        AdapterVerdict::Admitted {
            text: String::from("é #sky"),
            facet: 3..7,
        }
    );
    Ok(())
}

#[test]
fn metadata_projection_rejects_invalid_or_ambiguous_ranges() -> Result<(), Box<dyn Error>> {
    let profile = bom_nfc_paste_profile()?;
    let opts = ReportOptions::new().edit_map(true);

    // Input: "e\u{0301} @name" (no BOM)
    //   [0, 3) = "e\u{0301}" -> "é" [0, 2)
    //   [3, 4) = " "         -> " " [2, 3)
    //   [4, 9) = "@name"     -> "@name" [3, 8)
    let raw = "e\u{0301} @name".as_bytes();
    let mut exec = Execution::new(generous_budget());
    let mut ws = Workspace::new();
    let handle = exec.register_source(Input::utf8_bytes(raw))?;
    let orig_id = handle.id();
    let req = AdmissionRequirements::new().with_require_edit_map(true);
    let ev = profile.evaluate_into_with_requirements(handle, &mut exec, &mut ws, &req, &opts)?;
    let Outcome::Pass(acc) = ev.outcome() else {
        return Err(err("expected Pass"));
    };
    let map = acc.edit_map().ok_or_else(|| err("expected EditMap"))?;

    // Out-of-order / reversed range -> Span::new returns None -> adapter refuses.
    assert!(Span::new(orig_id, 5, 3).is_none());

    // Out-of-bounds span -> ProjectedSpan::Unavailable -> fail closed.
    let oob = Span::new(orig_id, 4, 99).ok_or_else(|| err("bad span"))?;
    assert_eq!(
        map.project_span(oob, &mut exec.meter())
            .map_err(|ex| err(format!("{ex}")))?,
        ProjectedSpan::Unavailable
    );

    // Foreign SourceId span -> ProjectedSpan::Unavailable -> fail closed.
    let foreign_id = SourceId::new(999);
    let foreign_span = Span::new(foreign_id, 4, 9).ok_or_else(|| err("bad span"))?;
    assert_eq!(
        map.project_span(foreign_span, &mut exec.meter())
            .map_err(|ex| err(format!("{ex}")))?,
        ProjectedSpan::Unavailable
    );
    drop(ev);
    ws.reset();

    #[allow(clippy::reversed_empty_ranges)]
    let reversed = admit_field_with_facet(&profile, raw, 5..3, &mut exec, &mut ws, &opts)?;
    assert_eq!(reversed, AdapterVerdict::Refused("invalid facet range"));
    ws.reset();

    // Ambiguous split inside "e\u{0301}" ([0, 1)) -> adapter refuses rather than accepting covering span.
    let ambig = admit_field_with_facet(&profile, raw, 0..1, &mut exec, &mut ws, &opts)?;
    assert_eq!(ambig, AdapterVerdict::Refused("ambiguous facet boundary"));

    Ok(())
}

#[test]
fn repeated_metadata_traversals_consume_adapter_budget() -> Result<(), Box<dyn Error>> {
    let profile = bom_nfc_paste_profile()?;
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let raw = "e\u{0301} @name @tag".as_bytes();

    // Probe mandatory admission work + 1 projection.
    let mut probe_exec = Execution::new(generous_budget());
    let mut ws = Workspace::new();
    let h = probe_exec.register_source(Input::utf8_bytes(raw))?;
    let orig_id = h.id();
    let req = AdmissionRequirements::new().with_require_edit_map(true);
    let ev = profile.evaluate_into_with_requirements(h, &mut probe_exec, &mut ws, &req, &opts)?;
    let admission_work = probe_exec.usage().work();
    let Outcome::Pass(acc) = ev.outcome() else {
        return Err(err("expected Pass"));
    };
    let map = acc.edit_map().ok_or_else(|| err("expected EditMap"))?;
    let span1 = Span::new(orig_id, 4, 9).ok_or_else(|| err("bad span"))?;
    let _ = map
        .project_span(span1, &mut probe_exec.meter())
        .map_err(|ex| err(format!("{ex}")))?;
    let one_proj_total = probe_exec.usage().work();
    let per_proj_work = one_proj_total - admission_work;
    assert!(per_proj_work > 0);

    // Repeating N traversals consumes N * per_proj_work and eventually exhausts Execution budget.
    let mut bounded_exec = Execution::new(
        Budget::new()
            .with_input_bytes(4096)
            .with_output_bytes(4096)
            .with_working_storage_bytes(65_536)
            .with_work(admission_work + per_proj_work * 3),
    );
    ws.reset();
    let hb = bounded_exec.register_source(Input::utf8_bytes(raw))?;
    let bid = hb.id();
    let evb =
        profile.evaluate_into_with_requirements(hb, &mut bounded_exec, &mut ws, &req, &opts)?;
    let Outcome::Pass(accb) = evb.outcome() else {
        return Err(err("expected Pass"));
    };
    let mapb = accb.edit_map().ok_or_else(|| err("expected EditMap"))?;
    let bspan = Span::new(bid, 4, 9).ok_or_else(|| err("bad span"))?;

    for _ in 0..3 {
        assert!(matches!(
            mapb.project_span(bspan, &mut bounded_exec.meter())
                .map_err(|ex| err(format!("{ex}")))?,
            ProjectedSpan::Exact(_)
        ));
    }
    assert_eq!(
        mapb.project_span(bspan, &mut bounded_exec.meter()),
        Err(Exhaustion::Work)
    );

    Ok(())
}
