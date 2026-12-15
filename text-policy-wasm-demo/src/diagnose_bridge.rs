#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use bounded_unicode::{
    CanonicalForm, CanonicalNormalizationExplanation, CanonicalStepKind, ExplainedScalar,
};
use text_policy::trace::{BoundedTraceRecorder, SnapshotKind};
use text_policy::{
    Edition, Evaluation, Meter, Outcome, PolicyMatcher, RefusalReason, SectionState, WorkBudget,
    sha256_hex,
};

use crate::anatomy_bridge::SpecimenPayload;
use crate::catalogue::{ProviderConfig, write_provider_identity};
use crate::codec::{
    BufferResidency, ByteEncoding, FallibleString, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, MAX_TRACE_BYTES,
    MAX_TRACE_EVENTS, ParsedBufferRef, ParsedDebugBudget, ParsedInterpretation, ParsedRequest,
    ParsedRunKey, RequestError, RetainedRunRef, RpcErrorCode, finalize_serialized_page_json,
    write_buffer_ref, write_schema, write_span, write_str,
};
use crate::ops::{
    EngineReply, OutboundBuffer, RetainedEval, build_ledger_page_json, exhaustion_str,
    refusal_class_str, write_backward_attribution_json, write_core_budget_json,
    write_deciding_target_json, write_eval_core_evidence_record, write_interpretation_json,
    write_ok_envelope_prefix, write_report_metadata_json, write_space_json,
    write_wasm_memory_available,
};
use crate::policy_bridge::{CompiledPolicy, write_policy_identity_json};

const MAX_NORM_LENS_SCALARS: usize = 512;
const MAX_RULE_EVENTS_IN_METADATA: usize = 256;

struct DiagNormMeter {
    budget: WorkBudget,
}

impl Meter for DiagNormMeter {
    type Error = text_policy::Exhaustion;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
        self.budget
            .charge(units)
            .map_err(|_| text_policy::Exhaustion::Work)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct DiagnoseSelection {
    pub(crate) stages: bool,
    pub(crate) rules: bool,
    pub(crate) snapshots: bool,
    pub(crate) normalization: bool,
}

pub(crate) fn parse_event_kinds(
    event_kinds: &[String],
    req: &ParsedRequest,
) -> Result<DiagnoseSelection, RequestError> {
    if event_kinds.is_empty() {
        return Ok(DiagnoseSelection {
            stages: true,
            rules: true,
            snapshots: true,
            normalization: true,
        });
    }
    let mut sel = DiagnoseSelection {
        stages: false,
        rules: false,
        snapshots: false,
        normalization: false,
    };
    for kind in event_kinds {
        match kind.as_str() {
            "all" => {
                sel.stages = true;
                sel.rules = true;
                sel.snapshots = true;
                sel.normalization = true;
            }
            "stage" | "stages" | "work" => sel.stages = true,
            "rule" | "rule-match" | "rules" => {
                sel.rules = true;
                sel.stages = true;
            }
            "snapshot" | "snapshots" => {
                sel.snapshots = true;
                sel.stages = true;
            }
            "normalization" | "nfd" | "nfc" => sel.normalization = true,
            other => {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InvalidRequest,
                    format!("unsupported event_kind: {other}"),
                ));
            }
        }
    }
    Ok(sel)
}

pub(crate) fn verify_primary_diagnostic_parity(
    primary: &Evaluation<'_>,
    diag: &Evaluation<'_>,
) -> Result<(), String> {
    if primary.policy() != diag.policy() {
        return Err("policy identity mismatch".to_owned());
    }
    let pu = primary.report().usage();
    let du = diag.report().usage();
    if pu.work() != du.work() {
        return Err(format!(
            "mandatory work mismatch (primary={}, diagnostic={})",
            pu.work(),
            du.work()
        ));
    }
    if pu.peak_working_storage_bytes() != du.peak_working_storage_bytes() {
        return Err(format!(
            "peak working storage mismatch (primary={}, diagnostic={})",
            pu.peak_working_storage_bytes(),
            du.peak_working_storage_bytes()
        ));
    }
    if pu.input_bytes() != du.input_bytes() {
        return Err(format!(
            "input bytes mismatch (primary={}, diagnostic={})",
            pu.input_bytes(),
            du.input_bytes()
        ));
    }
    if pu.output_bytes() != du.output_bytes() {
        return Err(format!(
            "output bytes mismatch (primary={}, diagnostic={})",
            pu.output_bytes(),
            du.output_bytes()
        ));
    }

    match (primary.outcome(), diag.outcome()) {
        (Outcome::Pass(pa), Outcome::Pass(pb)) => {
            if pa.as_str() != pb.as_str() {
                return Err("accepted output bytes disagree".to_owned());
            }
            if pa.consumed_signature() != pb.consumed_signature() {
                return Err("consumed signature span disagrees".to_owned());
            }
            if pa.ledger() != pb.ledger() {
                return Err(format!(
                    "repair ledger disagrees (primary={} records, diagnostic={} records)",
                    pa.ledger().records().len(),
                    pb.ledger().records().len()
                ));
            }
        }
        (Outcome::Refuse(ra), Outcome::Refuse(rb)) => {
            if ra.deciding_refusal() != rb.deciding_refusal() {
                return Err("deciding refusal tuple disagrees".to_owned());
            }
            if ra.reason() != rb.reason() {
                return Err("refusal reason disagrees".to_owned());
            }
            if ra.attribution() != rb.attribution() {
                return Err("refusal attribution disagrees".to_owned());
            }
            if ra.consumed_signature() != rb.consumed_signature() {
                return Err("consumed signature span disagrees".to_owned());
            }
        }
        (Outcome::Incomplete(ea), Outcome::Incomplete(eb)) => {
            if ea != eb {
                return Err(format!(
                    "incomplete exhaustion disagrees ({ea:?} vs {eb:?})"
                ));
            }
        }
        _ => return Err("outcome kind disagrees between primary and diagnostic runs".to_owned()),
    }
    Ok(())
}

fn matcher_id_str(matcher: PolicyMatcher) -> &'static str {
    match matcher {
        PolicyMatcher::Rule(id) => id.as_str(),
        PolicyMatcher::Repertoire => "repertoire@1",
        _ => "unknown",
    }
}

fn norm_step_kind_str(kind: CanonicalStepKind) -> &'static str {
    match kind {
        CanonicalStepKind::Decomposition => "decomposition",
        CanonicalStepKind::CanonicalOrdering => "canonical-ordering",
        CanonicalStepKind::Composition => "composition",
        CanonicalStepKind::BlockedComposition => "blocked-composition",
    }
}

fn norm_form_str(form: CanonicalForm) -> &'static str {
    match form {
        CanonicalForm::Nfd => "NFD",
        CanonicalForm::Nfc => "NFC",
    }
}

fn scalars_to_utf8_bytes(scalars: &[ExplainedScalar]) -> Result<Vec<u8>, ()> {
    let total_len = scalars.last().map_or(0, |s| s.byte_end);
    let mut out = Vec::new();
    out.try_reserve_exact(total_len).map_err(|_| ())?;
    let mut buf = [0u8; 4];
    for s in scalars {
        let encoded = s.scalar.encode_utf8(&mut buf);
        out.extend_from_slice(encoded.as_bytes());
    }
    Ok(out)
}

fn write_explained_scalar_array(
    scalars: &[ExplainedScalar],
    max_items: usize,
    out: &mut FallibleString,
) -> fmt::Result {
    out.write_char('[')?;
    for (idx, s) in scalars.iter().take(max_items).enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let cp = u32::from(s.scalar);
        write!(
            out,
            "{{\"byte_end\":{},\"byte_start\":{},\"ccc\":{},\"code_point\":{},\"hex\":\"U+{cp:04X}\"}}",
            s.byte_end, s.byte_start, s.ccc, cp
        )?;
    }
    out.write_char(']')
}

struct NormLensComputed {
    source_stage: &'static str,
    expl: CanonicalNormalizationExplanation,
    norm_work_used: u64,
    page_json: String,
    partial_reason: Option<String>,
    orig_val_id: String,
    orig_space_id: String,
    decomp_val_id: String,
    decomp_space_id: String,
    nfd_val_id: String,
    nfd_space_id: String,
    nfc_val_id: String,
    nfc_space_id: String,
}

enum NormLensOutcome {
    NotRequested,
    NotApplicable(&'static str),
    Incomplete(&'static str),
    Computed(Box<NormLensComputed>),
}

type NormBufArray = [Option<ParsedBufferRef>; 4];

#[allow(clippy::too_many_arguments)]
fn compute_normalization_lens(
    edition: Edition,
    provider_id: &str,
    diag: &RetainedEval,
    recorder: &BoundedTraceRecorder,
    budget: &ParsedDebugBudget,
    selection: DiagnoseSelection,
    ev_norm_id: &str,
) -> Result<NormLensOutcome, (RpcErrorCode, String)> {
    if !selection.normalization {
        return Ok(NormLensOutcome::NotRequested);
    }
    if matches!(
        diag.eval.outcome(),
        Outcome::Refuse(r) if matches!(r.reason(), RefusalReason::InvalidEncoding(_))
    ) {
        return Ok(NormLensOutcome::NotApplicable(
            "input failed strict ingress decoding before normalization",
        ));
    }
    if matches!(diag.eval.outcome(), Outcome::Incomplete(_)) && recorder.snapshots().is_empty() {
        return Ok(NormLensOutcome::NotApplicable(
            "evaluation stopped before reaching normalization",
        ));
    }

    let post_prelim = recorder
        .snapshots()
        .iter()
        .find(|s| s.kind == SnapshotKind::PostPrelim);
    let decoded = recorder
        .snapshots()
        .iter()
        .find(|s| s.kind == SnapshotKind::Decoded);
    let Some((source_stage, norm_input)) = post_prelim
        .map(|s| ("post-prelim", s.text.as_str()))
        .or_else(|| decoded.map(|s| ("decoded", s.text.as_str())))
    else {
        return Ok(NormLensOutcome::Incomplete(
            "diagnostic trace budget exhausted before capturing normalization input",
        ));
    };

    let mut meter = DiagNormMeter {
        budget: WorkBudget::new(budget.work),
    };
    let max_steps = budget.page_items.min(MAX_PAGE_ITEMS);
    let expl = match edition.explain_canonical_normalization(
        norm_input,
        MAX_NORM_LENS_SCALARS,
        max_steps.max(1),
        &mut meter,
    ) {
        Ok(expl) => expl,
        Err(_) => {
            return Ok(NormLensOutcome::Incomplete(
                "debug work budget exhausted during canonical normalization explanation",
            ));
        }
    };
    let norm_work_used = budget.work.saturating_sub(meter.budget.remaining());

    let orig_val_id = format!("val-{}-norm-orig", diag.run_id);
    let orig_space_id = format!("space-{}-norm-orig", diag.run_id);
    let decomp_val_id = format!("val-{}-norm-decomp", diag.run_id);
    let decomp_space_id = format!("space-{}-norm-decomp", diag.run_id);
    let nfd_val_id = format!("val-{}-norm-nfd", diag.run_id);
    let nfd_space_id = format!("space-{}-norm-nfd", diag.run_id);
    let nfc_val_id = format!("val-{}-norm-nfc", diag.run_id);
    let nfc_space_id = format!("space-{}-norm-nfc", diag.run_id);

    let max_items = budget.page_items.min(MAX_PAGE_ITEMS);
    let max_bytes = usize::try_from(budget.serialized_bytes)
        .unwrap_or(MAX_PAGE_BYTES)
        .min(MAX_PAGE_BYTES);

    let total_steps = expl.steps.len();
    let mut items_buf = FallibleString::new();
    let mut rendered_count = 0usize;
    let mut item_dropped_for_budget = false;

    for step in expl.steps.iter().take(max_items) {
        let (in_val, in_space, out_val, out_space) = match step.kind {
            CanonicalStepKind::Decomposition => (
                orig_val_id.as_str(),
                orig_space_id.as_str(),
                decomp_val_id.as_str(),
                decomp_space_id.as_str(),
            ),
            CanonicalStepKind::CanonicalOrdering => (
                decomp_val_id.as_str(),
                decomp_space_id.as_str(),
                nfd_val_id.as_str(),
                nfd_space_id.as_str(),
            ),
            CanonicalStepKind::Composition | CanonicalStepKind::BlockedComposition => (
                nfd_val_id.as_str(),
                nfd_space_id.as_str(),
                nfc_val_id.as_str(),
                nfc_space_id.as_str(),
            ),
        };
        let mut item_buf = FallibleString::new();
        let fmt_res = (|| -> fmt::Result {
            item_buf.write_str("{\"evidence\":")?;
            write_str(&mut item_buf, ev_norm_id)?;
            item_buf.write_str(",\"form\":")?;
            write_str(&mut item_buf, norm_form_str(step.form))?;
            item_buf.write_str(",\"inputs\":[")?;
            write_span(
                &mut item_buf,
                in_val,
                in_space,
                u64::try_from(step.input_byte_start).unwrap_or(u64::MAX),
                u64::try_from(step.input_byte_end).unwrap_or(u64::MAX),
            )?;
            item_buf.write_str("],\"kind\":")?;
            write_str(&mut item_buf, norm_step_kind_str(step.kind))?;
            item_buf.write_str(",\"method\":\"canonical-construction\",\"outputs\":[")?;
            write_span(
                &mut item_buf,
                out_val,
                out_space,
                u64::try_from(step.output_byte_start).unwrap_or(u64::MAX),
                u64::try_from(step.output_byte_end).unwrap_or(u64::MAX),
            )?;
            item_buf.write_str("],\"reason\":")?;
            write_str(&mut item_buf, &step.reason)?;
            item_buf.write_char('}')
        })();
        if fmt_res.is_err() {
            return Err((
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing normalization event".to_owned(),
            ));
        }

        let sep = usize::from(rendered_count > 0);
        if items_buf
            .len()
            .saturating_add(sep)
            .saturating_add(item_buf.len())
            .saturating_add(768)
            > max_bytes
        {
            item_dropped_for_budget = true;
            break;
        }
        if rendered_count > 0 && items_buf.try_push_str(",").is_err() {
            return Err((
                RpcErrorCode::ResourceLimit,
                "allocation failed growing normalization page".to_owned(),
            ));
        }
        if items_buf.try_push_str(item_buf.as_str()).is_err() {
            return Err((
                RpcErrorCode::ResourceLimit,
                "allocation failed growing normalization page".to_owned(),
            ));
        }
        rendered_count += 1;
    }

    if total_steps > rendered_count {
        item_dropped_for_budget = true;
    }

    let norm_page_id = format!("pg-norm-{}-0", diag.run_id);
    let mut ref_buf = FallibleString::new();
    let ref_res = (|| -> fmt::Result {
        ref_buf.write_str("{\"id\":")?;
        write_str(&mut ref_buf, &norm_page_id)?;
        ref_buf.write_str(",\"kind\":\"normalization\"")?;
        if item_dropped_for_budget {
            write!(ref_buf, ",\"next\":\"norm:{rendered_count}\"")?;
        }
        ref_buf.write_str(",\"provider\":")?;
        write_str(&mut ref_buf, provider_id)?;
        ref_buf.write_str(",\"query\":{\"id\":\"q-norm\",\"lens\":\"canonical-construction\",\"parameters\":{\"form\":\"NFC\"},\"ranges\":[")?;
        write_span(
            &mut ref_buf,
            &orig_val_id,
            &orig_space_id,
            0,
            u64::try_from(expl.original_utf8_len).unwrap_or(u64::MAX),
        )?;
        ref_buf.write_str("],\"target_value\":")?;
        write_str(&mut ref_buf, &orig_val_id)?;
        ref_buf.write_str("},\"run\":")?;
        write_str(&mut ref_buf, &diag.run_id)?;
        ref_buf.write_str(",\"snapshot\":")?;
        write_str(&mut ref_buf, &diag.snapshot_id)?;
        ref_buf.write_str(",\"specimen\":{\"id\":")?;
        write_str(&mut ref_buf, &diag.specimen_id)?;
        ref_buf.write_str(",\"revision\":")?;
        write_str(&mut ref_buf, &diag.specimen_rev)?;
        ref_buf.write_str("},\"total\":{\"evidence\":")?;
        write_str(&mut ref_buf, ev_norm_id)?;
        if expl.complete {
            write!(
                ref_buf,
                ",\"status\":\"available\",\"value\":\"{total_steps}\""
            )?;
        } else {
            write!(
                ref_buf,
                ",\"reason\":\"bounded scalar prefix\",\"status\":\"partial\",\"value\":\"{total_steps}\""
            )?;
        }
        ref_buf.write_str("},\"worker_epoch\":")?;
        write_str(&mut ref_buf, &diag.worker_epoch)?;
        ref_buf.write_char('}')
    })();
    if ref_res.is_err() {
        return Err((
            RpcErrorCode::ResourceLimit,
            "allocation failed serializing normalization page ref".to_owned(),
        ));
    }

    let page_json =
        finalize_serialized_page_json(ev_norm_id, items_buf.as_str(), ref_buf.as_str(), max_bytes)
            .map_err(|(_, msg)| (RpcErrorCode::ResourceLimit, msg))?;

    let partial_reason = if !expl.complete || expl.truncated {
        Some(
            expl.stop_reason
                .unwrap_or("normalization explanation bounded by debug budget")
                .to_owned(),
        )
    } else if item_dropped_for_budget {
        Some("normalization events truncated to page budget".to_owned())
    } else {
        None
    };

    Ok(NormLensOutcome::Computed(Box::new(NormLensComputed {
        source_stage,
        expl,
        norm_work_used,
        page_json,
        partial_reason,
        orig_val_id,
        orig_space_id,
        decomp_val_id,
        decomp_space_id,
        nfd_val_id,
        nfd_space_id,
        nfc_val_id,
        nfc_space_id,
    })))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_diagnose_operation(
    provider: &ProviderConfig,
    req: &ParsedRequest,
    key: &ParsedRunKey,
    primary_ref: &RetainedRunRef,
    primary_ev: &RetainedEval,
    compiled: &CompiledPolicy,
    budget: &ParsedDebugBudget,
    event_kinds: &[String],
    alloc_seq: u64,
) -> Result<(EngineReply, RetainedEval), RequestError> {
    if key.analysis.run == primary_ref.run {
        return Err(RequestError::new(
            &req.request_id,
            &req.worker_epoch,
            req.op_name,
            RpcErrorCode::InvalidRequest,
            "diagnose key.run must be distinct from primary_run.run",
        ));
    }
    if key.analysis.specimen.id != primary_ev.specimen_id
        || key.analysis.specimen.revision != primary_ev.specimen_rev
    {
        return Err(RequestError::new(
            &req.request_id,
            &req.worker_epoch,
            req.op_name,
            RpcErrorCode::InvalidRequest,
            "diagnose key.specimen must match primary_run specimen",
        ));
    }

    let selection = parse_event_kinds(event_kinds, req)?;
    let (report_options, report_flags) =
        crate::ops::parse_report_options_with_flags(&key.report_options).map_err(|msg| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                msg,
            )
        })?;
    let core_budget = crate::ops::budget_from_core(&key.core_budget);

    let temp_utf8: String;
    let (input, orig_unit, orig_encoding): (
        text_policy::Input<'_>,
        &'static str,
        Option<&'static str>,
    ) = match (&primary_ev.orig_payload, key.analysis.interpretation) {
        (SpecimenPayload::Bytes(b), ParsedInterpretation::RawBytes { encoding }) => {
            let inp = match encoding {
                ByteEncoding::Utf8 => text_policy::Input::Utf8Bytes(b),
                ByteEncoding::Utf16Le => text_policy::Input::Utf16LeBytes(b),
                ByteEncoding::Utf16Be => text_policy::Input::Utf16BeBytes(b),
            };
            (inp, "byte", Some(encoding.as_str()))
        }
        (SpecimenPayload::Bytes(b), ParsedInterpretation::DecodedText) => {
            let s = std::str::from_utf8(b).map_err(|_| {
                RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InvalidValue,
                    "decoded-text interpretation requires valid UTF-8 bytes",
                )
            })?;
            (text_policy::Input::Str(s), "byte", Some("utf-8"))
        }
        (SpecimenPayload::Utf16Units(u), ParsedInterpretation::NativeUtf16) => {
            (text_policy::Input::Utf16Units(u), "utf16-unit", None)
        }
        (SpecimenPayload::Utf16Units(u), ParsedInterpretation::DecodedText) => {
            temp_utf8 = String::from_utf16(u).map_err(|_| {
                RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InvalidValue,
                    "decoded-text interpretation requires valid UTF-16 without unpaired surrogates",
                )
            })?;
            (text_policy::Input::Str(&temp_utf8), "utf16-unit", None)
        }
        _ => {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                "interpretation kind does not match specimen storage kind",
            ));
        }
    };

    let max_events = budget.events.min(MAX_TRACE_EVENTS);
    let max_retained = usize::try_from(budget.retained_bytes)
        .unwrap_or(MAX_TRACE_BYTES)
        .min(MAX_TRACE_BYTES);
    let need_snapshots = selection.snapshots || selection.normalization;
    let mut recorder = BoundedTraceRecorder::with_options(
        max_events,
        max_retained,
        selection.rules,
        need_snapshots,
    );

    let diag_eval = compiled
        .profile
        .evaluate_with_options_and_observer(input, core_budget, &report_options, &mut recorder)
        .try_into_owned()
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InternalError,
                "failed to materialize owned diagnostic evaluation",
            )
        })?;

    if let Err(reason) = verify_primary_diagnostic_parity(&primary_ev.eval, &diag_eval) {
        return Err(RequestError::new(
            &req.request_id,
            &req.worker_epoch,
            req.op_name,
            RpcErrorCode::InvalidRequest,
            format!("diagnostic parity check failed: {reason} (primary run preserved)"),
        ));
    }

    let run_id = key.analysis.run.clone();
    let orig_val_id = format!("val-{run_id}-orig");
    let orig_space_id = format!("space-{run_id}-orig");
    let accepted_val_id = format!("val-{run_id}-accepted");
    let accepted_space_id = format!("space-{run_id}-accepted");
    let candidate_val_id = format!("val-{run_id}-candidate");
    let snapshot_id = format!("snap-{run_id}");

    let mut replacements: Vec<(String, String)> = Vec::new();
    let mut repl_map: BTreeMap<String, String> = BTreeMap::new();
    for rec in diag_eval.ledger().records() {
        let text = rec.replacement();
        if !repl_map.contains_key(text) {
            let vid = format!("val-{run_id}-repl-{}", replacements.len());
            repl_map.insert(text.to_owned(), vid.clone());
            replacements.push((vid, text.to_owned()));
        }
    }

    let diag_retained = RetainedEval {
        run_id: run_id.clone(),
        worker_epoch: req.worker_epoch.clone(),
        specimen_id: primary_ev.specimen_id.clone(),
        specimen_rev: primary_ev.specimen_rev.clone(),
        snapshot_id,
        orig_val_id,
        orig_space_id,
        orig_payload: primary_ev.orig_payload.clone(),
        orig_unit,
        orig_encoding,
        accepted_val_id,
        accepted_space_id,
        candidate_val_id,
        edition_id: compiled.edition_id.clone(),
        eval: diag_eval,
        replacements,
    };

    let _ = alloc_seq;
    let edition = compiled.profile.edition();
    let ev_norm_id = "ev-diag-norm";
    let norm_outcome = compute_normalization_lens(
        edition,
        &provider.id,
        &diag_retained,
        &recorder,
        budget,
        selection,
        ev_norm_id,
    )
    .map_err(|(code, msg)| {
        RequestError::new(&req.request_id, &req.worker_epoch, req.op_name, code, msg)
    })?;

    let mut out_buffers: Vec<OutboundBuffer> = Vec::new();
    let mut env_buf_refs: Vec<ParsedBufferRef> = Vec::new();
    let mut frame_buf = FallibleString::new();

    serialize_diagnose_frame(
        provider,
        key,
        primary_ev,
        compiled,
        report_flags,
        &diag_retained,
        &repl_map,
        &recorder,
        selection,
        &norm_outcome,
        ev_norm_id,
        &mut env_buf_refs,
        &mut out_buffers,
        &mut frame_buf,
    )
    .map_err(|(code, msg)| {
        RequestError::new(&req.request_id, &req.worker_epoch, req.op_name, code, msg)
    })?;

    let mut out = FallibleString::new();
    let env_res = (|| -> fmt::Result {
        write_ok_envelope_prefix(req, &env_buf_refs, "", &mut out)?;
        out.write_str("{\"frame\":")?;
        out.write_str(frame_buf.as_str())?;
        out.write_str(",\"op\":\"diagnose\"}}")
    })();
    env_res
        .map(|()| {
            (
                EngineReply {
                    json: out.into_string(),
                    buffers: out_buffers,
                },
                diag_retained,
            )
        })
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing diagnose response",
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn serialize_diagnose_frame(
    provider: &ProviderConfig,
    key: &ParsedRunKey,
    primary_ev: &RetainedEval,
    compiled: &CompiledPolicy,
    report_flags: crate::ops::ReportFlags,
    ev: &RetainedEval,
    repl_map: &BTreeMap<String, String>,
    recorder: &BoundedTraceRecorder,
    selection: DiagnoseSelection,
    norm_outcome: &NormLensOutcome,
    ev_norm_id: &str,
    env_buf_refs: &mut Vec<ParsedBufferRef>,
    out_buffers: &mut Vec<OutboundBuffer>,
    out: &mut FallibleString,
) -> Result<(), (RpcErrorCode, String)> {
    let eval = &ev.eval;
    let ev_core_id = "ev-eval-core";
    let ev_opt_id = "ev-eval-opt";
    let ev_trace_id = "ev-diag-trace";
    let ev_bind_id = "ev-diag-binding";
    let orig_len = u64::try_from(ev.orig_payload.len()).unwrap_or(u64::MAX);

    let ledger_page_json = match eval.outcome() {
        Outcome::Pass(_) => Some(
            build_ledger_page_json(
                ev,
                repl_map,
                &provider.id,
                ev_core_id,
                0,
                MAX_PAGE_ITEMS,
                MAX_PAGE_BYTES,
            )
            .map_err(|(_, msg)| (RpcErrorCode::ResourceLimit, msg))?,
        ),
        Outcome::Refuse(_) | Outcome::Incomplete(_) => None,
    };

    let domain_scan = match eval.outcome() {
        Outcome::Pass(_) => "complete",
        Outcome::Refuse(_) | Outcome::Incomplete(_) => "partial",
    };

    let mut total_outbound_bytes = 0usize;
    let mut try_attach_utf8_chunk = |buf_id: String, bytes: &[u8]| -> Option<ParsedBufferRef> {
        if bytes.len() > MAX_PAGE_BYTES
            || total_outbound_bytes.saturating_add(bytes.len()) > MAX_PAGE_BYTES * 2
            || env_buf_refs.len() >= 60
        {
            return None;
        }
        let mut owned = Vec::new();
        owned.try_reserve_exact(bytes.len()).ok()?;
        owned.extend_from_slice(bytes);
        let digest = sha256_hex(bytes);
        let bref = ParsedBufferRef {
            id: buf_id.clone(),
            byte_length: bytes.len(),
            sha256: Some(digest),
            residency: BufferResidency::HostCopy,
        };
        total_outbound_bytes = total_outbound_bytes.saturating_add(bytes.len());
        env_buf_refs.push(bref.clone());
        out_buffers.push(OutboundBuffer {
            id: buf_id,
            bytes: owned,
        });
        Some(bref)
    };

    let accepted_buf_ref = eval.accepted().and_then(|acc| {
        try_attach_utf8_chunk(
            format!("buf-{}-accepted", ev.run_id),
            acc.as_str().as_bytes(),
        )
    });
    let candidate_buf_ref = match eval.outcome() {
        Outcome::Refuse(refused) => refused.diagnostic_candidate().and_then(|cand| {
            try_attach_utf8_chunk(format!("buf-{}-candidate", ev.run_id), cand.as_bytes())
        }),
        _ => None,
    };

    let mut snap_entries: Vec<(String, String, usize, Option<ParsedBufferRef>)> = Vec::new();
    if selection.snapshots {
        for snap in recorder.snapshots() {
            let vid = format!("val-{}-snap-{}", ev.run_id, snap.kind.as_str());
            let sid = format!("space-{}-snap-{}", ev.run_id, snap.kind.as_str());
            let bref = try_attach_utf8_chunk(
                format!("buf-{}-snap-{}", ev.run_id, snap.kind.as_str()),
                snap.text.as_bytes(),
            );
            snap_entries.push((vid, sid, snap.text.len(), bref));
        }
    }

    let mut norm_bufs: Option<NormBufArray> = None;
    if let NormLensOutcome::Computed(comp) = norm_outcome {
        let expl = &comp.expl;
        let b_orig = scalars_to_utf8_bytes(&expl.original_scalars)
            .ok()
            .and_then(|b| try_attach_utf8_chunk(format!("buf-{}-norm-orig", ev.run_id), &b));
        let b_decomp = scalars_to_utf8_bytes(&expl.decomposed_scalars)
            .ok()
            .and_then(|b| try_attach_utf8_chunk(format!("buf-{}-norm-decomp", ev.run_id), &b));
        let b_nfd = scalars_to_utf8_bytes(&expl.nfd_scalars)
            .ok()
            .and_then(|b| try_attach_utf8_chunk(format!("buf-{}-norm-nfd", ev.run_id), &b));
        let b_nfc = scalars_to_utf8_bytes(&expl.nfc_scalars)
            .ok()
            .and_then(|b| try_attach_utf8_chunk(format!("buf-{}-norm-nfc", ev.run_id), &b));
        norm_bufs = Some([b_orig, b_decomp, b_nfd, b_nfc]);
    }

    let norm_work_used = match norm_outcome {
        NormLensOutcome::Computed(comp) => comp.norm_work_used,
        _ => 0,
    };

    let fmt_res = (|| -> fmt::Result {
        out.write_str("{\"analysis_runs\":[{\"analysis_options\":")?;
        key.analysis.analysis_options.write_canonical(out)?;
        out.write_str(",\"interpretation\":")?;
        write_interpretation_json(key.analysis.interpretation, out)?;
        out.write_str(",\"provider\":")?;
        write_provider_identity(provider, out)?;
        out.write_str(",\"run\":")?;
        write_str(out, &ev.run_id)?;
        out.write_str(",\"specimen\":{\"id\":")?;
        write_str(out, &ev.specimen_id)?;
        out.write_str(",\"revision\":")?;
        write_str(out, &ev.specimen_rev)?;
        out.write_str("},\"worker_epoch\":")?;
        write_str(out, &ev.worker_epoch)?;
        out.write_str("}],\"anatomy\":{\"reason\":\"use inspect-range for anatomy\",\"status\":\"not-requested\"}")?;

        out.write_str(",\"buffers\":[")?;
        for (idx, b) in env_buf_refs.iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            write_buffer_ref(out, &b.id, b.byte_length, b.sha256.as_deref(), None)?;
        }

        out.write_str(
            "],\"comparisons\":{\"reason\":\"not requested\",\"status\":\"not-requested\"}",
        )?;
        out.write_str(
            ",\"counterfactuals\":{\"reason\":\"not requested\",\"status\":\"not-requested\"}",
        )?;

        // Diagnostic bindings
        out.write_str(",\"diagnostic_bindings\":[{\"compared_fields\":[\"outcome\",\"deciding_refusal\",\"accepted_bytes\",\"repair_ledger\",\"mandatory_work\",\"peak_working_storage_bytes\",\"input_bytes\",\"output_bytes\",\"policy_digest\"],\"comparison_method\":\"core-1-mandatory-parity\",\"diagnostic_run\":")?;
        write_str(out, &ev.run_id)?;
        out.write_str(",\"evidence\":")?;
        write_str(out, ev_bind_id)?;
        out.write_str(",\"missing_fields\":[],\"primary_run\":")?;
        write_str(out, &primary_ev.run_id)?;
        out.write_str(
            ",\"status\":\"verified-corresponding\",\"value_correspondence\":[{\"diagnostic\":",
        )?;
        write_str(out, &ev.orig_val_id)?;
        out.write_str(",\"primary\":")?;
        write_str(out, &primary_ev.orig_val_id)?;
        out.write_char('}')?;
        if eval.accepted().is_some() && primary_ev.eval.accepted().is_some() {
            out.write_str(",{\"diagnostic\":")?;
            write_str(out, &ev.accepted_val_id)?;
            out.write_str(",\"primary\":")?;
            write_str(out, &primary_ev.accepted_val_id)?;
            out.write_char('}')?;
        } else if let (Outcome::Refuse(dr), Outcome::Refuse(pr)) =
            (eval.outcome(), primary_ev.eval.outcome())
            && dr.diagnostic_candidate().is_some()
            && pr.diagnostic_candidate().is_some()
        {
            out.write_str(",{\"diagnostic\":")?;
            write_str(out, &ev.candidate_val_id)?;
            out.write_str(",\"primary\":")?;
            write_str(out, &primary_ev.candidate_val_id)?;
            out.write_char('}')?;
        }
        out.write_str("]}]")?;

        // Evaluations
        out.write_str(",\"evaluations\":[{\"core\":")?;
        match eval.outcome() {
            Outcome::Pass(_) => {
                out.write_str("{\"evidence\":")?;
                write_str(out, ev_core_id)?;
                out.write_str(",\"status\":\"available\",\"value\":{\"accepted\":")?;
                write_str(out, &ev.accepted_val_id)?;
                out.write_str(",\"kind\":\"pass\",\"ledger\":")?;
                if let Some((ref_json, _)) = &ledger_page_json {
                    out.write_str(ref_json)?;
                }
                out.write_str("}}")?;
            }
            Outcome::Refuse(refused) => {
                out.write_str("{\"evidence\":")?;
                write_str(out, ev_core_id)?;
                out.write_str(",\"status\":\"available\",\"value\":{\"candidate\":")?;
                if refused.diagnostic_candidate().is_some() {
                    out.write_str("{\"evidence\":")?;
                    write_str(out, ev_opt_id)?;
                    out.write_str(",\"status\":\"available\",\"value\":")?;
                    write_str(out, &ev.candidate_val_id)?;
                    out.write_char('}')?;
                } else if !report_flags.refused_candidate {
                    out.write_str("{\"reason\":\"refused_candidate not enabled in ReportOptions\",\"status\":\"not-requested\"}")?;
                } else if matches!(refused.reason(), RefusalReason::InvalidEncoding(_)) {
                    out.write_str("{\"reason\":\"invalid encoding stopped before candidate\",\"status\":\"not-applicable\"}")?;
                } else {
                    out.write_str("{\"reason\":\"refused_candidate omitted due to pre-candidate limit or optional budget\",\"status\":\"incomplete\"}")?;
                }
                out.write_str(",\"kind\":\"refuse\",\"refusal\":{\"attribution\":")?;
                write_backward_attribution_json(
                    refused.attribution(),
                    &ev.orig_val_id,
                    &ev.orig_space_id,
                    ev_core_id,
                    out,
                )?;
                let cause_msg = refused.reason().to_string();
                out.write_str(",\"cause\":")?;
                write_str(out, &cause_msg)?;
                out.write_str(",\"class\":")?;
                write_str(out, refusal_class_str(refused.deciding_refusal().class()))?;
                out.write_str(",\"evidence\":")?;
                write_str(out, ev_core_id)?;
                out.write_str(",\"original_value\":")?;
                write_str(out, &ev.orig_val_id)?;
                out.write_str(",\"target\":")?;
                write_deciding_target_json(refused.deciding_refusal().target(), out)?;
                out.write_str("}}}")?;
            }
            Outcome::Incomplete(ex) => {
                out.write_str("{\"evidence\":")?;
                write_str(out, ev_core_id)?;
                out.write_str(",\"status\":\"available\",\"value\":{\"evidence\":")?;
                write_str(out, ev_core_id)?;
                out.write_str(",\"exhaustion\":")?;
                write_str(out, exhaustion_str(*ex))?;
                out.write_str(",\"kind\":\"incomplete\"}}")?;
            }
        }

        // Host + RunKey + Usage
        out.write_str(",\"host\":{\"kind\":\"finished\"},\"key\":{\"analysis_options\":")?;
        key.analysis.analysis_options.write_canonical(out)?;
        out.write_str(",\"core_budget\":")?;
        write_core_budget_json(&key.core_budget, out)?;
        out.write_str(",\"interpretation\":")?;
        write_interpretation_json(key.analysis.interpretation, out)?;
        out.write_str(",\"policy\":")?;
        write_policy_identity_json(compiled, out)?;
        out.write_str(",\"provider\":")?;
        write_provider_identity(provider, out)?;
        out.write_str(",\"report_options\":")?;
        key.report_options.write_canonical(out)?;
        out.write_str(",\"run\":")?;
        write_str(out, &ev.run_id)?;
        out.write_str(",\"specimen\":{\"id\":")?;
        write_str(out, &ev.specimen_id)?;
        out.write_str(",\"revision\":")?;
        write_str(out, &ev.specimen_rev)?;
        out.write_str("},\"worker_epoch\":")?;
        write_str(out, &ev.worker_epoch)?;

        let u = eval.report().usage();
        out.write_str(
            "},\"retired_worker_pages\":[],\"retained_host_bytes\":\"0\",\"usage\":{\"evidence\":",
        )?;
        write_str(out, ev_core_id)?;
        out.write_str(",\"status\":\"available\",\"value\":{\"accounting_id\":")?;
        write_str(out, text_policy::ACCOUNTING_EDITION)?;
        out.write_str(",\"debugger_retained_bytes\":{\"evidence\":")?;
        write_str(out, ev_trace_id)?;
        write!(
            out,
            ",\"status\":\"available\",\"value\":\"{}\"}},\"debugger_work\":{{\"evidence\":",
            recorder.retained_bytes()
        )?;
        write_str(out, ev_trace_id)?;
        write!(
            out,
            ",\"status\":\"available\",\"value\":\"{norm_work_used}\"}},\"input_bytes\":{{\"evidence\":",
        )?;
        write_str(out, ev_core_id)?;
        write!(
            out,
            ",\"status\":\"available\",\"value\":\"{}\"}},\"mandatory_work\":\"{}\",\"optional_peak_storage_bytes\":{{\"evidence\":",
            u.input_bytes(),
            u.work()
        )?;
        write_str(out, ev_opt_id)?;
        write!(
            out,
            ",\"status\":\"available\",\"value\":\"{}\"}},\"optional_work\":{{\"evidence\":",
            u.peak_optional_storage_bytes()
        )?;
        write_str(out, ev_opt_id)?;
        write!(
            out,
            ",\"status\":\"available\",\"value\":\"{}\"}},\"output_bytes\":{{\"evidence\":",
            u.optional_work()
        )?;
        write_str(out, ev_core_id)?;
        write!(
            out,
            ",\"status\":\"available\",\"value\":\"{}\"}},\"peak_working_storage_bytes\":{{\"evidence\":",
            u.output_bytes()
        )?;
        write_str(out, ev_core_id)?;
        write!(
            out,
            ",\"status\":\"available\",\"value\":\"{}\"}},\"wall_time_ms\":{{\"reason\":\"deterministic engine does not measure wall time\",\"status\":\"unobserved\"}},\"wasm_linear_memory_bytes\":",
            u.peak_working_storage_bytes()
        )?;
        write_wasm_memory_available(ev_core_id, out)?;
        out.write_str("}}}]")?;

        // Evidence records
        let report = eval.report();
        let any_section_incomplete = matches!(report.counts_state(), SectionState::Incomplete(_))
            || matches!(report.findings_state(), SectionState::Incomplete(_))
            || matches!(report.observations_state(), SectionState::Incomplete(_))
            || matches!(report.edit_map_state(), SectionState::Incomplete(_));
        let any_requested_omitted = (report_flags.counts
            && matches!(report.counts_state(), SectionState::Omitted))
            || (report_flags.findings
                && (matches!(report.findings_state(), SectionState::Omitted)
                    || report.omitted_findings() > 0))
            || (report_flags.observations
                && (matches!(report.observations_state(), SectionState::Omitted)
                    || report.omitted_observations() > 0))
            || (report_flags.edit_map && matches!(report.edit_map_state(), SectionState::Omitted))
            || (report_flags.refused_candidate
                && matches!(
                    eval.outcome(),
                    Outcome::Refuse(r)
                        if r.diagnostic_candidate().is_none()
                            && !matches!(r.reason(), RefusalReason::InvalidEncoding(_))
                ));
        let (opt_claim_support, opt_domain_scan) = match eval.outcome() {
            Outcome::Incomplete(_) => ("unestablished", "partial"),
            _ if any_section_incomplete || any_requested_omitted => ("partial", "partial"),
            _ => ("established", domain_scan),
        };
        let trace_claim_support = if recorder.is_truncated() {
            "partial"
        } else {
            "established"
        };
        let trace_domain_scan = if recorder.is_truncated() {
            "partial"
        } else {
            domain_scan
        };

        out.write_str(",\"evidence_records\":[")?;
        write_eval_core_evidence_record(ev, &compiled.edition_id, &provider.id, out)?;
        out.write_str(",{\"assumptions\":[],\"basis\":\"engine-result\",\"claim_support\":")?;
        write_str(out, opt_claim_support)?;
        out.write_str(",\"domain\":[")?;
        write_span(out, &ev.orig_val_id, &ev.orig_space_id, 0, orig_len)?;
        out.write_str("],\"domain_scan\":")?;
        write_str(out, opt_domain_scan)?;
        out.write_str(",\"id\":")?;
        write_str(out, ev_opt_id)?;
        out.write_str(",\"provider\":")?;
        write_str(out, &provider.id)?;
        out.write_str(",\"references\":[\"core@1\"]}")?;

        out.write_str(",{\"assumptions\":[],\"basis\":\"recorded-trace\",\"claim_support\":")?;
        write_str(out, trace_claim_support)?;
        out.write_str(",\"domain\":[")?;
        write_span(out, &ev.orig_val_id, &ev.orig_space_id, 0, orig_len)?;
        out.write_str("],\"domain_scan\":")?;
        write_str(out, trace_domain_scan)?;
        out.write_str(",\"id\":")?;
        write_str(out, ev_trace_id)?;
        out.write_str(",\"provider\":")?;
        write_str(out, &provider.id)?;
        out.write_str(",\"references\":[\"core@1\",")?;
        write_str(out, text_policy::ACCOUNTING_EDITION)?;
        out.write_str("]}")?;

        out.write_str(",{\"assumptions\":[],\"basis\":\"engine-result\",\"claim_support\":\"established\",\"domain\":[")?;
        write_span(out, &ev.orig_val_id, &ev.orig_space_id, 0, orig_len)?;
        out.write_str("],\"domain_scan\":")?;
        write_str(out, domain_scan)?;
        out.write_str(",\"id\":")?;
        write_str(out, ev_bind_id)?;
        out.write_str(",\"provider\":")?;
        write_str(out, &provider.id)?;
        out.write_str(",\"references\":[\"core@1\"]}")?;

        if let NormLensOutcome::Computed(comp) = norm_outcome {
            let expl = &comp.expl;
            out.write_str(",{\"assumptions\":[\"Canonical construction is an explanatory step model distinct from optimized nfc-repair implementation events\"],\"basis\":\"construction-proof\",\"claim_support\":")?;
            write_str(
                out,
                if expl.complete && !expl.truncated {
                    "established"
                } else {
                    "partial"
                },
            )?;
            out.write_str(",\"domain\":[")?;
            write_span(
                out,
                &comp.orig_val_id,
                &comp.orig_space_id,
                0,
                u64::try_from(expl.original_utf8_len).unwrap_or(u64::MAX),
            )?;
            out.write_str("],\"domain_scan\":")?;
            write_str(out, if expl.complete { "complete" } else { "partial" })?;
            out.write_str(",\"id\":")?;
            write_str(out, ev_norm_id)?;
            out.write_str(",\"provider\":")?;
            write_str(out, &provider.id)?;
            out.write_str(",\"references\":[\"uax15-nfc\",\"canonical-construction\"]}")?;
        }

        out.write_str("],\"glyphs\":{\"reason\":\"no qualified shaping provider attached\",\"status\":\"unsupported\"}")?;

        // Ledgers
        out.write_str(",\"ledgers\":[")?;
        if let Some((_, page_json)) = &ledger_page_json {
            out.write_str(page_json)?;
        }
        out.write_str("]")?;

        // Metadata: report + work_breakdown + trace + optional normalization_lens
        out.write_str(",\"metadata\":{\"report\":")?;
        write_report_metadata_json(ev, eval, out)?;

        // Work breakdown
        let mandatory_total = recorder.mandatory_work_total();
        let stage_sum = recorder.attributed_stage_work_sum();
        let unattributed = recorder.unattributed_mandatory_work();
        out.write_str(",\"work_breakdown\":{\"accounting_id\":")?;
        write_str(out, text_policy::ACCOUNTING_EDITION)?;
        write!(
            out,
            ",\"attributed_stage_work_sum\":\"{stage_sum}\",\"mandatory_work_used\":\"{mandatory_total}\",\"optional_work_used\":\"{}\",\"debugger_work_used\":\"{norm_work_used}\",\"stages\":[",
            recorder.optional_work_total()
        )?;
        for (idx, st) in recorder.stages().iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            out.write_str("{\"exclusive_mandatory_work\":\"")?;
            write!(
                out,
                "{}\",\"stage\":",
                st.exclusive_mandatory_work.unwrap_or(0)
            )?;
            write_str(out, st.stage.as_str())?;
            out.write_char('}')?;
        }
        write!(out, "],\"unattributed_mandatory_work\":\"{unattributed}\"")?;
        let mut expl_text = String::new();
        let _ = write!(
            expl_text,
            "Mandatory work {mandatory_total} = sum of recorded stage deltas ({stage_sum}) + unattributed ({unattributed}). Optional report work {opt} and debugger normalization work {norm_work_used} are tracked separately.",
            opt = recorder.optional_work_total()
        );
        out.write_str(",\"explanation\":")?;
        write_str(out, &expl_text)?;
        out.write_char('}')?;

        // Trace metadata (rule events + snapshot inventory + truncation)
        out.write_str(",\"trace\":{\"events_attempted\":")?;
        write!(
            out,
            "{},\"events_recorded\":{},\"retained_bytes\":{},\"rule_events\":[",
            recorder.events_attempted(),
            recorder
                .stages()
                .len()
                .saturating_add(recorder.rule_events().len()),
            recorder.retained_bytes(),
        )?;
        for (idx, re) in recorder
            .rule_events()
            .iter()
            .take(MAX_RULE_EVENTS_IN_METADATA)
            .enumerate()
        {
            if idx > 0 {
                out.write_char(',')?;
            }
            out.write_str("{\"changed\":")?;
            out.write_str(if re.changed { "true" } else { "false" })?;
            out.write_str(",\"kind\":")?;
            write_str(out, re.kind.as_str())?;
            out.write_str(",\"matched\":")?;
            out.write_str(if re.matched { "true" } else { "false" })?;
            out.write_str(",\"matcher\":")?;
            write_str(out, matcher_id_str(re.matcher))?;
            out.write_str(",\"span\":")?;
            if let Some((s, e)) = re.span {
                write!(out, "[{s},{e}]")?;
            } else {
                out.write_str("null")?;
            }
            out.write_str(",\"stage\":")?;
            write_str(out, re.stage.as_str())?;
            write!(out, ",\"work_delta\":\"{}\"}}", re.work_delta)?;
        }
        out.write_str("],\"snapshots\":[")?;
        for (idx, (snap, (vid, sid, blen, _))) in recorder
            .snapshots()
            .iter()
            .zip(snap_entries.iter())
            .enumerate()
        {
            if idx > 0 {
                out.write_char(',')?;
            }
            write!(out, "{{\"byte_length\":{blen},\"kind\":")?;
            write_str(out, snap.kind.as_str())?;
            out.write_str(",\"space\":")?;
            write_str(out, sid)?;
            out.write_str(",\"value\":")?;
            write_str(out, vid)?;
            out.write_char('}')?;
        }
        out.write_str("],\"snapshots_truncated\":")?;
        out.write_str(if recorder.snapshots_truncated() {
            "true"
        } else {
            "false"
        })?;
        out.write_str(",\"truncated\":")?;
        out.write_str(if recorder.is_truncated() {
            "true"
        } else {
            "false"
        })?;
        if let Some(reason) = recorder.truncation_reason() {
            out.write_str(",\"truncation_reason\":")?;
            write_str(out, reason)?;
        }
        out.write_char('}')?;

        if let NormLensOutcome::Computed(comp) = norm_outcome {
            let expl = &comp.expl;
            out.write_str(",\"normalization_lens\":{\"complete\":")?;
            out.write_str(if expl.complete { "true" } else { "false" })?;
            out.write_str(",\"kind\":\"explanatory-canonical-construction\",\"nfkc\":{\"reason\":\"Pinned NFKC/NFKD compatibility normalization unavailable in current provider\",\"status\":\"unavailable\"},\"original_scalars\":")?;
            write_explained_scalar_array(&expl.original_scalars, 256, out)?;
            out.write_str(",\"source_stage\":")?;
            write_str(out, comp.source_stage)?;
            out.write_str(",\"step1_decomposed_scalars\":")?;
            write_explained_scalar_array(&expl.decomposed_scalars, 256, out)?;
            out.write_str(",\"step2_nfd_scalars\":")?;
            write_explained_scalar_array(&expl.nfd_scalars, 256, out)?;
            out.write_str(",\"step3_nfc_scalars\":")?;
            write_explained_scalar_array(&expl.nfc_scalars, 256, out)?;
            out.write_str(",\"steps\":[")?;
            for (idx, step) in expl.steps.iter().take(256).enumerate() {
                if idx > 0 {
                    out.write_char(',')?;
                }
                out.write_str("{\"form\":")?;
                write_str(out, norm_form_str(step.form))?;
                out.write_str(",\"inputs\":[")?;
                for (i, ch) in step.input_scalars.iter().enumerate() {
                    if i > 0 {
                        out.write_char(',')?;
                    }
                    write!(out, "\"U+{:04X}\"", u32::from(*ch))?;
                }
                out.write_str("],\"kind\":")?;
                write_str(out, norm_step_kind_str(step.kind))?;
                out.write_str(",\"method\":\"canonical-construction\",\"outputs\":[")?;
                for (i, ch) in step.output_scalars.iter().enumerate() {
                    if i > 0 {
                        out.write_char(',')?;
                    }
                    write!(out, "\"U+{:04X}\"", u32::from(*ch))?;
                }
                out.write_str("],\"reason\":")?;
                write_str(out, &step.reason)?;
                out.write_char('}')?;
            }
            out.write_str("],\"truncated\":")?;
            out.write_str(if expl.truncated { "true" } else { "false" })?;
            out.write_char('}')?;
        }
        out.write_char('}')?;

        // Normalization frame field
        out.write_str(",\"normalization\":")?;
        match norm_outcome {
            NormLensOutcome::NotRequested => {
                out.write_str("{\"reason\":\"normalization not requested in event_kinds\",\"status\":\"not-requested\"}")?;
            }
            NormLensOutcome::NotApplicable(reason) => {
                out.write_str("{\"reason\":")?;
                write_str(out, reason)?;
                out.write_str(",\"status\":\"not-applicable\"}")?;
            }
            NormLensOutcome::Incomplete(reason) => {
                out.write_str("{\"reason\":")?;
                write_str(out, reason)?;
                out.write_str(",\"status\":\"incomplete\"}")?;
            }
            NormLensOutcome::Computed(comp) => {
                out.write_str("{\"evidence\":")?;
                write_str(out, ev_norm_id)?;
                if let Some(reason) = &comp.partial_reason {
                    out.write_str(",\"reason\":")?;
                    write_str(out, reason)?;
                    out.write_str(",\"status\":\"partial\",\"value\":")?;
                } else {
                    out.write_str(",\"status\":\"available\",\"value\":")?;
                }
                out.write_str(&comp.page_json)?;
                out.write_char('}')?;
            }
        }

        out.write_str(",\"providers\":[")?;
        write_provider_identity(provider, out)?;
        out.write_str("],\"relations\":[],\"schema\":")?;
        write_schema(out)?;

        // Spaces
        out.write_str(",\"spaces\":[")?;
        write_space_json(
            out,
            &ev.orig_space_id,
            &ev.orig_val_id,
            ev.orig_unit,
            ev.orig_encoding,
            orig_len,
        )?;
        if let Some(acc) = eval.accepted() {
            out.write_char(',')?;
            write_space_json(
                out,
                &ev.accepted_space_id,
                &ev.accepted_val_id,
                "byte",
                Some("utf-8"),
                u64::try_from(acc.as_str().len()).unwrap_or(u64::MAX),
            )?;
        }
        if let Outcome::Refuse(refused) = eval.outcome()
            && let Some(cand) = refused.diagnostic_candidate()
        {
            out.write_char(',')?;
            write_space_json(
                out,
                &format!("space-{}-candidate", ev.run_id),
                &ev.candidate_val_id,
                "byte",
                Some("utf-8"),
                u64::try_from(cand.len()).unwrap_or(u64::MAX),
            )?;
        }
        for (vid, sid, blen, _) in &snap_entries {
            out.write_char(',')?;
            write_space_json(
                out,
                sid,
                vid,
                "byte",
                Some("utf-8"),
                u64::try_from(*blen).unwrap_or(u64::MAX),
            )?;
        }
        if let NormLensOutcome::Computed(comp) = norm_outcome {
            let expl = &comp.expl;
            for (vid, sid, len) in [
                (
                    &comp.orig_val_id,
                    &comp.orig_space_id,
                    expl.original_utf8_len,
                ),
                (
                    &comp.decomp_val_id,
                    &comp.decomp_space_id,
                    expl.decomposed_utf8_len,
                ),
                (&comp.nfd_val_id, &comp.nfd_space_id, expl.nfd_utf8_len),
                (&comp.nfc_val_id, &comp.nfc_space_id, expl.nfc_utf8_len),
            ] {
                out.write_char(',')?;
                write_space_json(
                    out,
                    sid,
                    vid,
                    "byte",
                    Some("utf-8"),
                    u64::try_from(len).unwrap_or(u64::MAX),
                )?;
            }
        }
        out.write_str("],\"specimens\":[]")?;

        // Stages
        out.write_str(",\"stages\":")?;
        if !selection.stages {
            out.write_str(
                "{\"reason\":\"stages not requested in event_kinds\",\"status\":\"not-requested\"}",
            )?;
        } else if recorder.events_truncated() && recorder.stages().is_empty() {
            out.write_str("{\"reason\":")?;
            write_str(
                out,
                recorder
                    .truncation_reason()
                    .unwrap_or("trace event budget exhausted"),
            )?;
            out.write_str(",\"status\":\"incomplete\"}")?;
        } else {
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_trace_id)?;
            if recorder.events_truncated() {
                out.write_str(",\"reason\":")?;
                write_str(
                    out,
                    recorder
                        .truncation_reason()
                        .unwrap_or("trace event budget exhausted"),
                )?;
                out.write_str(",\"status\":\"partial\",\"value\":[")?;
            } else {
                out.write_str(",\"status\":\"available\",\"value\":[")?;
            }
            for (idx, st) in recorder.stages().iter().enumerate() {
                if idx > 0 {
                    out.write_char(',')?;
                }
                let st_id = format!("stage-{}-{idx}", ev.run_id);
                out.write_str("{\"completion\":")?;
                write_str(out, st.completion.as_str())?;
                out.write_str(",\"deciding_role\":")?;
                write_str(out, st.deciding_role.as_str())?;
                out.write_str(",\"disposition\":")?;
                write_str(out, st.disposition.as_str())?;
                out.write_str(",\"establishment\":")?;
                write_str(out, st.establishment.as_str())?;
                out.write_str(",\"evidence\":")?;
                write_str(out, ev_trace_id)?;
                out.write_str(",\"exclusive_mandatory_work\":")?;
                match st.exclusive_mandatory_work {
                    Some(w) => {
                        out.write_str("{\"evidence\":")?;
                        write_str(out, ev_trace_id)?;
                        write!(out, ",\"status\":\"available\",\"value\":\"{w}\"}}")?;
                    }
                    None => {
                        out.write_str("{\"reason\":\"not measured\",\"status\":\"unobserved\"}")?;
                    }
                }
                out.write_str(",\"findings\":")?;
                match st.findings {
                    Some(f) => {
                        out.write_str("{\"evidence\":")?;
                        write_str(out, ev_trace_id)?;
                        write!(out, ",\"status\":\"available\",\"value\":{f}}}")?;
                    }
                    None => {
                        out.write_str("{\"reason\":\"not applicable or unreached\",\"status\":\"not-applicable\"}")?;
                    }
                }
                out.write_str(",\"id\":")?;
                write_str(out, &st_id)?;
                if let Some(ip) = st.implementation_pass {
                    out.write_str(",\"implementation_pass\":")?;
                    write_str(out, ip)?;
                }
                out.write_str(",\"result\":")?;
                write_str(out, st.result.as_str())?;
                out.write_str(",\"run\":")?;
                write_str(out, &ev.run_id)?;
                out.write_str(",\"semantic_stage\":")?;
                write_str(out, st.stage.as_str())?;
                if let Some(sr) = st.stop_reason {
                    out.write_str(",\"stop_reason\":")?;
                    write_str(out, sr)?;
                }
                out.write_char('}')?;
            }
            out.write_str("]}")?;
        }

        // Values
        out.write_str(",\"values\":[{\"available_ranges\":[")?;
        write_span(out, &ev.orig_val_id, &ev.orig_space_id, 0, orig_len)?;
        out.write_str("],\"content\":{\"kind\":\"unavailable\",\"reason\":\"Retained in worker; query via read-value\"},\"extent\":\"complete\",\"id\":")?;
        write_str(out, &ev.orig_val_id)?;
        out.write_str(",\"primary_space\":")?;
        write_str(out, &ev.orig_space_id)?;
        out.write_str(",\"role\":\"original\",\"run\":")?;
        write_str(out, &ev.run_id)?;
        out.write_str(",\"specimen\":{\"id\":")?;
        write_str(out, &ev.specimen_id)?;
        out.write_str(",\"revision\":")?;
        write_str(out, &ev.specimen_rev)?;
        out.write_str("}}")?;

        if let Some(acc) = eval.accepted() {
            let acc_len = u64::try_from(acc.as_str().len()).unwrap_or(u64::MAX);
            out.write_str(",{\"available_ranges\":[")?;
            write_span(out, &ev.accepted_val_id, &ev.accepted_space_id, 0, acc_len)?;
            out.write_str("],\"content\":")?;
            if let Some(bref) = &accepted_buf_ref {
                out.write_str("{\"chunks\":[{\"buffer\":")?;
                write_buffer_ref(
                    out,
                    &bref.id,
                    bref.byte_length,
                    bref.sha256.as_deref(),
                    None,
                )?;
                out.write_str(",\"evidence\":")?;
                write_str(out, ev_core_id)?;
                out.write_str(",\"range\":")?;
                write_span(out, &ev.accepted_val_id, &ev.accepted_space_id, 0, acc_len)?;
                out.write_str(",\"serialization\":\"utf8\"}],\"kind\":\"resident\"}")?;
            } else {
                out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Exceeds inline resident chunk size; query via read-value\"}")?;
            }
            out.write_str(",\"extent\":\"complete\",\"id\":")?;
            write_str(out, &ev.accepted_val_id)?;
            out.write_str(",\"primary_space\":")?;
            write_str(out, &ev.accepted_space_id)?;
            out.write_str(",\"role\":\"accepted\",\"run\":")?;
            write_str(out, &ev.run_id)?;
            out.write_str(",\"specimen\":{\"id\":")?;
            write_str(out, &ev.specimen_id)?;
            out.write_str(",\"revision\":")?;
            write_str(out, &ev.specimen_rev)?;
            out.write_str("}}")?;
        }

        if let Outcome::Refuse(refused) = eval.outcome()
            && let Some(cand) = refused.diagnostic_candidate()
        {
            let cand_len = u64::try_from(cand.len()).unwrap_or(u64::MAX);
            let cand_space = format!("space-{}-candidate", ev.run_id);
            out.write_str(",{\"available_ranges\":[")?;
            write_span(out, &ev.candidate_val_id, &cand_space, 0, cand_len)?;
            out.write_str("],\"content\":")?;
            if let Some(bref) = &candidate_buf_ref {
                out.write_str("{\"chunks\":[{\"buffer\":")?;
                write_buffer_ref(
                    out,
                    &bref.id,
                    bref.byte_length,
                    bref.sha256.as_deref(),
                    None,
                )?;
                out.write_str(",\"evidence\":")?;
                write_str(out, ev_opt_id)?;
                out.write_str(",\"range\":")?;
                write_span(out, &ev.candidate_val_id, &cand_space, 0, cand_len)?;
                out.write_str(",\"serialization\":\"utf8\"}],\"kind\":\"resident\"}")?;
            } else {
                out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Exceeds inline resident chunk size; query via read-value\"}")?;
            }
            out.write_str(",\"extent\":\"complete\",\"id\":")?;
            write_str(out, &ev.candidate_val_id)?;
            out.write_str(",\"primary_space\":")?;
            write_str(out, &cand_space)?;
            out.write_str(",\"role\":\"refused-candidate\",\"run\":")?;
            write_str(out, &ev.run_id)?;
            out.write_str(",\"specimen\":{\"id\":")?;
            write_str(out, &ev.specimen_id)?;
            out.write_str(",\"revision\":")?;
            write_str(out, &ev.specimen_rev)?;
            out.write_str("}}")?;
        }

        for (repl_id, repl_text) in &ev.replacements {
            let rlen = u64::try_from(repl_text.len()).unwrap_or(u64::MAX);
            let rspace = format!("space-{repl_id}");
            out.write_str(",{\"available_ranges\":[")?;
            write_span(out, repl_id, &rspace, 0, rlen)?;
            out.write_str("],\"content\":{\"kind\":\"unavailable\",\"reason\":\"Query via read-value\"},\"extent\":\"complete\",\"id\":")?;
            write_str(out, repl_id)?;
            out.write_str(",\"primary_space\":")?;
            write_str(out, &rspace)?;
            out.write_str(",\"role\":\"replacement\",\"run\":")?;
            write_str(out, &ev.run_id)?;
            out.write_str(",\"specimen\":{\"id\":")?;
            write_str(out, &ev.specimen_id)?;
            out.write_str(",\"revision\":")?;
            write_str(out, &ev.specimen_rev)?;
            out.write_str("}}")?;
        }

        for (vid, sid, blen, bref_opt) in &snap_entries {
            let slen = u64::try_from(*blen).unwrap_or(u64::MAX);
            out.write_str(",{\"available_ranges\":[")?;
            write_span(out, vid, sid, 0, slen)?;
            out.write_str("],\"content\":")?;
            if let Some(bref) = bref_opt {
                out.write_str("{\"chunks\":[{\"buffer\":")?;
                write_buffer_ref(
                    out,
                    &bref.id,
                    bref.byte_length,
                    bref.sha256.as_deref(),
                    None,
                )?;
                out.write_str(",\"evidence\":")?;
                write_str(out, ev_trace_id)?;
                out.write_str(",\"range\":")?;
                write_span(out, vid, sid, 0, slen)?;
                out.write_str(",\"serialization\":\"utf8\"}],\"kind\":\"resident\"}")?;
            } else {
                out.write_str(
                    "{\"kind\":\"unavailable\",\"reason\":\"Exceeds inline resident chunk size\"}",
                )?;
            }
            out.write_str(",\"extent\":\"complete\",\"id\":")?;
            write_str(out, vid)?;
            out.write_str(",\"primary_space\":")?;
            write_str(out, sid)?;
            out.write_str(",\"role\":\"intermediate\",\"run\":")?;
            write_str(out, &ev.run_id)?;
            out.write_str(",\"specimen\":{\"id\":")?;
            write_str(out, &ev.specimen_id)?;
            out.write_str(",\"revision\":")?;
            write_str(out, &ev.specimen_rev)?;
            out.write_str("}}")?;
        }

        if let NormLensOutcome::Computed(comp) = norm_outcome {
            let expl = &comp.expl;
            let [b0, b1, b2, b3] = match &norm_bufs {
                Some([a, b, c, d]) => [a.as_ref(), b.as_ref(), c.as_ref(), d.as_ref()],
                None => [None, None, None, None],
            };
            for (vid, sid, len, bref_opt) in [
                (
                    &comp.orig_val_id,
                    &comp.orig_space_id,
                    expl.original_utf8_len,
                    b0,
                ),
                (
                    &comp.decomp_val_id,
                    &comp.decomp_space_id,
                    expl.decomposed_utf8_len,
                    b1,
                ),
                (&comp.nfd_val_id, &comp.nfd_space_id, expl.nfd_utf8_len, b2),
                (&comp.nfc_val_id, &comp.nfc_space_id, expl.nfc_utf8_len, b3),
            ] {
                let ulen = u64::try_from(len).unwrap_or(u64::MAX);
                out.write_str(",{\"available_ranges\":[")?;
                write_span(out, vid, sid, 0, ulen)?;
                out.write_str("],\"content\":")?;
                if let Some(bref) = bref_opt {
                    out.write_str("{\"chunks\":[{\"buffer\":")?;
                    write_buffer_ref(
                        out,
                        &bref.id,
                        bref.byte_length,
                        bref.sha256.as_deref(),
                        None,
                    )?;
                    out.write_str(",\"evidence\":")?;
                    write_str(out, ev_norm_id)?;
                    out.write_str(",\"range\":")?;
                    write_span(out, vid, sid, 0, ulen)?;
                    out.write_str(",\"serialization\":\"utf8\"}],\"kind\":\"resident\"}")?;
                } else {
                    out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Exceeds inline resident chunk size\"}")?;
                }
                out.write_str(",\"extent\":")?;
                write_str(out, if expl.complete { "complete" } else { "partial" })?;
                out.write_str(",\"id\":")?;
                write_str(out, vid)?;
                out.write_str(",\"primary_space\":")?;
                write_str(out, sid)?;
                out.write_str(",\"role\":\"intermediate\",\"run\":")?;
                write_str(out, &ev.run_id)?;
                out.write_str(",\"specimen\":{\"id\":")?;
                write_str(out, &ev.specimen_id)?;
                out.write_str(",\"revision\":")?;
                write_str(out, &ev.specimen_rev)?;
                out.write_str("}}")?;
            }
        }

        out.write_str("]}")
    })();

    fmt_res.map_err(|_| {
        (
            RpcErrorCode::ResourceLimit,
            "allocation failed serializing diagnose frame".to_owned(),
        )
    })
}
