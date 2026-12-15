#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use text_policy::{
    Affinity, Attribution, Budget, DecidingTarget, Edition, Evaluation, Exhaustion, FitBoundary,
    Input, JcsValue, Outcome, PolicyMatcher, ProjectedSpan, RefusalClass, RefusalReason,
    RepairImpact, RepairRecord, ReportOptions, SectionState, Span, WorkBudget, sha256_hex,
};

use crate::anatomy_bridge::{
    SpecimenPayload, analyze_anatomy, build_anatomy_page_json, write_anatomy_evidence_records,
    write_inspect_range_frame_json,
};
use crate::catalogue::{ProviderConfig, write_capabilities_json, write_provider_identity};
use crate::codec::{
    BufferResidency, ByteEncoding, FallibleString, MAX_FRAME_BYTES, MAX_PAGE_BYTES, MAX_PAGE_ITEMS,
    PageKind, ParsedAnalysisKey, ParsedBufferRef, ParsedCoreBudget, ParsedDebugBudget,
    ParsedInterpretation, ParsedPageRef, ParsedRequest, ParsedRunKey, ParsedSpan, ParsedSpecimen,
    ProjectDirection, RequestError, RequestOp, RetainedRunRef, RpcErrorCode, SpecimenKind,
    SpecimenOrigin, SpecimenRef, SpecimenSerialization, finalize_serialized_page_json,
    parse_request_envelope, serialize_error_response, write_buffer_ref, write_schema, write_span,
    write_specimen_json, write_str,
};
use crate::policy_bridge::{
    CompiledPolicy, PolicyCompileOutcome, compile_policy_document, write_compile_result_json,
    write_policy_identity_json,
};

const MAX_RETAINED_SPECIMENS: usize = 32;
const MAX_RETAINED_POLICIES: usize = 64;
const MAX_RETAINED_RUNS: usize = 32;
const MAX_TOTAL_SPECIMEN_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboundBuffer {
    pub id: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineReply {
    pub json: String,
    pub buffers: Vec<OutboundBuffer>,
}

#[derive(Clone)]
struct RetainedSpecimen {
    id: String,
    revision: String,
    payload: SpecimenPayload,
    content_digest: String,
    seq: u64,
}

#[derive(Clone)]
pub(crate) struct RetainedEval {
    pub(crate) run_id: String,
    pub(crate) worker_epoch: String,
    pub(crate) specimen_id: String,
    pub(crate) specimen_rev: String,
    pub(crate) snapshot_id: String,
    pub(crate) orig_val_id: String,
    pub(crate) orig_space_id: String,
    pub(crate) orig_payload: SpecimenPayload,
    pub(crate) orig_unit: &'static str,
    pub(crate) orig_encoding: Option<&'static str>,
    pub(crate) accepted_val_id: String,
    pub(crate) accepted_space_id: String,
    pub(crate) candidate_val_id: String,
    pub(crate) edition_id: String,
    pub(crate) eval: Evaluation<'static>,
    pub(crate) replacements: Vec<(String, String)>, // (value_id, utf8_text)
}

enum RetainedRun {
    Evaluate(Box<RetainedEval>),
    Anatomy(Box<crate::anatomy_bridge::RetainedAnatomy>),
}

impl RetainedRun {
    fn worker_epoch(&self) -> &str {
        match self {
            Self::Evaluate(e) => &e.worker_epoch,
            Self::Anatomy(a) => &a.worker_epoch,
        }
    }
}

pub struct DemoEngine {
    provider: ProviderConfig,
    specimens: BTreeMap<(String, String), RetainedSpecimen>,
    policies: BTreeMap<String, CompiledPolicy>,
    runs: BTreeMap<String, (u64, RetainedRun)>,
    next_seq: u64,
}

impl Default for DemoEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl DemoEngine {
    pub fn new() -> Self {
        Self {
            provider: ProviderConfig::default_for_build(),
            specimens: BTreeMap::new(),
            policies: BTreeMap::new(),
            runs: BTreeMap::new(),
            next_seq: 1,
        }
    }

    pub fn set_adapter_identity(
        &mut self,
        build_id: &str,
        artifact_sha256: Option<&str>,
    ) -> Result<(), &'static str> {
        if !crate::codec::is_sha256_hex(build_id) {
            return Err("build_id must be 64 lowercase hex chars");
        }
        if let Some(sha) = artifact_sha256
            && !crate::codec::is_sha256_hex(sha)
        {
            return Err("artifact_sha256 must be 64 lowercase hex chars");
        }
        self.provider.build_id = build_id.to_owned();
        self.provider.artifact_sha256 = artifact_sha256.map(str::to_owned);
        Ok(())
    }

    /// Process a Protocol 0.1 JSON request with an optional binary payload (for `register-specimen`).
    pub fn handle_json(&mut self, req_json: &str, binary_payload: Option<&[u8]>) -> EngineReply {
        let req = match parse_request_envelope(req_json) {
            Ok(req) => req,
            Err(err) => return self.error_reply(&err),
        };

        let ctx_req = req.request_id.clone();
        let ctx_epoch = req.worker_epoch.clone();
        let ctx_op = req.op_name;

        match self.dispatch(&req, binary_payload) {
            Ok(reply) => {
                if reply.json.len() > MAX_FRAME_BYTES {
                    return self.error_reply(&RequestError::new(
                        &ctx_req,
                        &ctx_epoch,
                        ctx_op,
                        RpcErrorCode::ResourceLimit,
                        format!(
                            "response frame ({} bytes) exceeds cap {MAX_FRAME_BYTES}",
                            reply.json.len()
                        ),
                    ));
                }
                reply
            }
            Err(err) => self.error_reply(&err),
        }
    }

    /// Convenience wrapper when no out-of-band binary payload is supplied.
    pub fn handle_json_only(&mut self, req_json: &str) -> String {
        self.handle_json(req_json, None).json
    }

    fn alloc_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        seq
    }

    fn error_reply(&self, err: &RequestError) -> EngineReply {
        let json = serialize_error_response(err).unwrap_or_else(|()| {
            "{\"buffers\":[],\"evidence_records\":[],\"error\":{\"code\":\"internal-error\",\"message\":\"error serialization failed\"},\"op\":\"capabilities\",\"request\":\"unknown-invalid-request\",\"schema\":{\"family\":\"integrity-debugger\",\"major\":0,\"minor\":1,\"required_extensions\":[]},\"status\":\"error\",\"worker_epoch\":\"0\"}".to_owned()
        });
        EngineReply {
            json,
            buffers: Vec::new(),
        }
    }

    fn dispatch(
        &mut self,
        req: &ParsedRequest,
        binary_payload: Option<&[u8]>,
    ) -> Result<EngineReply, RequestError> {
        match &req.operation {
            RequestOp::Capabilities => self.op_capabilities(req),
            RequestOp::RegisterSpecimen(spec) => {
                self.op_register_specimen(req, spec, binary_payload)
            }
            RequestOp::ReleaseSpecimen(spec_ref) => self.op_release_specimen(req, spec_ref),
            RequestOp::CompilePolicy {
                document,
                parse_limits,
            } => self.op_compile_policy(req, document, parse_limits),
            RequestOp::Evaluate { key } => self.op_evaluate(req, key),
            RequestOp::InspectRange {
                key,
                range,
                query,
                lenses,
                budget,
            } => self.op_inspect_range(req, key, range, query, lenses, budget),
            RequestOp::Project {
                run,
                range,
                target,
                direction,
                budget,
            } => self.op_project(req, run, range, target, *direction, budget),
            RequestOp::ReadValue {
                run,
                value,
                range,
                query,
                budget,
            } => self.op_read_value(req, run, value, range, query, budget),
            RequestOp::Page {
                run,
                reference,
                budget,
            } => self.op_page(req, run, reference, budget),
            RequestOp::ReleaseRun { run } => self.op_release_run(req, run),
            RequestOp::ReenterAcceptedAsDecodedText { key, accepted_run } => {
                self.op_reenter_accepted(req, key, accepted_run)
            }
            RequestOp::Diagnose {
                key,
                primary_run,
                budget,
                event_kinds,
            } => self.op_diagnose(req, key, primary_run, budget, event_kinds),
        }
    }

    fn op_capabilities(&self, req: &ParsedRequest) -> Result<EngineReply, RequestError> {
        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &[], "", &mut out)?;
            out.write_str("{\"capabilities\":")?;
            write_capabilities_json(&self.provider, &mut out)?;
            out.write_str(",\"op\":\"capabilities\"}}")
        })();
        res.map(|()| EngineReply {
            json: out.into_string(),
            buffers: Vec::new(),
        })
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing capabilities",
            )
        })
    }

    fn enforce_specimen_cache_bounds(&mut self, incoming_bytes: usize) {
        while self.specimens.len() >= MAX_RETAINED_SPECIMENS {
            let oldest_key = self
                .specimens
                .iter()
                .min_by_key(|(_, v)| v.seq)
                .map(|(k, _)| k.clone());
            let Some(k) = oldest_key else {
                break;
            };
            self.specimens.remove(&k);
        }
        loop {
            let total: usize = self.specimens.values().map(|s| s.payload.byte_len()).sum();
            if total.saturating_add(incoming_bytes) <= MAX_TOTAL_SPECIMEN_BYTES {
                break;
            }
            let oldest_key = self
                .specimens
                .iter()
                .min_by_key(|(_, v)| v.seq)
                .map(|(k, _)| k.clone());
            let Some(k) = oldest_key else {
                break;
            };
            self.specimens.remove(&k);
        }
    }

    fn insert_run(&mut self, run_id: String, run: RetainedRun) {
        let is_anatomy = matches!(run, RetainedRun::Anatomy(_));
        if !self.runs.contains_key(&run_id) {
            loop {
                let count = self
                    .runs
                    .values()
                    .filter(|(_, entry)| matches!(entry, RetainedRun::Anatomy(_)) == is_anatomy)
                    .count();
                if count < MAX_RETAINED_RUNS {
                    break;
                }
                let oldest = self
                    .runs
                    .iter()
                    .filter(|(_, (_, entry))| {
                        matches!(entry, RetainedRun::Anatomy(_)) == is_anatomy
                    })
                    .min_by_key(|(_, (seq, _))| *seq)
                    .map(|(k, _)| k.clone());
                let Some(k) = oldest else {
                    break;
                };
                self.runs.remove(&k);
            }
        }
        let seq = self.alloc_seq();
        self.runs.insert(run_id, (seq, run));
    }

    fn op_register_specimen(
        &mut self,
        req: &ParsedRequest,
        spec: &ParsedSpecimen,
        binary_payload: Option<&[u8]>,
    ) -> Result<EngineReply, RequestError> {
        let raw_bytes: &[u8] = match binary_payload {
            Some(b) => b,
            None if spec.buffer.byte_length == 0 => &[],
            None => {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InvalidRequest,
                    "missing binary payload for non-empty specimen buffer",
                ));
            }
        };

        if raw_bytes.len() != spec.buffer.byte_length {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                format!(
                    "binary payload length {} does not match buffer.byte_length {}",
                    raw_bytes.len(),
                    spec.buffer.byte_length
                ),
            ));
        }

        let actual_digest = sha256_hex(raw_bytes);
        if let Some(expected) = &spec.buffer.sha256
            && expected != &actual_digest
        {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                "binary payload SHA-256 does not match buffer.sha256",
            ));
        }
        if let Some(expected) = &spec.content_digest
            && expected != &actual_digest
        {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                "binary payload SHA-256 does not match specimen.content_digest",
            ));
        }

        let key = (spec.id.clone(), spec.revision.clone());
        let already_matches = if let Some(existing) = self.specimens.get(&key) {
            let same_kind = matches!(
                (&existing.payload, spec.kind),
                (SpecimenPayload::Bytes(_), SpecimenKind::Bytes)
                    | (SpecimenPayload::Utf16Units(_), SpecimenKind::Utf16Units)
            );
            if !same_kind
                || existing.content_digest != actual_digest
                || existing.payload.len() != spec.length
            {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InvalidRequest,
                    format!(
                        "specimen {}@{} already registered with different kind, length, or content_digest (specimen-conflict)",
                        spec.id, spec.revision
                    ),
                ));
            }
            true
        } else {
            false
        };

        if !already_matches {
            let payload = match spec.kind {
                SpecimenKind::Bytes => {
                    let mut vec = Vec::new();
                    vec.try_reserve_exact(raw_bytes.len()).map_err(|_| {
                        RequestError::new(
                            &req.request_id,
                            &req.worker_epoch,
                            req.op_name,
                            RpcErrorCode::ResourceLimit,
                            "allocation failed retaining specimen bytes",
                        )
                    })?;
                    vec.extend_from_slice(raw_bytes);
                    SpecimenPayload::Bytes(vec)
                }
                SpecimenKind::Utf16Units => {
                    if !raw_bytes.len().is_multiple_of(2) {
                        return Err(RequestError::new(
                            &req.request_id,
                            &req.worker_epoch,
                            req.op_name,
                            RpcErrorCode::InvalidRequest,
                            "utf16-units-le payload must have even byte length",
                        ));
                    }
                    let unit_count = raw_bytes.len() / 2;
                    let mut units = Vec::new();
                    units.try_reserve_exact(unit_count).map_err(|_| {
                        RequestError::new(
                            &req.request_id,
                            &req.worker_epoch,
                            req.op_name,
                            RpcErrorCode::ResourceLimit,
                            "allocation failed retaining UTF-16 specimen units",
                        )
                    })?;
                    for pair in raw_bytes.chunks_exact(2) {
                        if let [lo, hi] = *pair {
                            units.push(u16::from_le_bytes([lo, hi]));
                        }
                    }
                    SpecimenPayload::Utf16Units(units)
                }
            };

            self.enforce_specimen_cache_bounds(raw_bytes.len());
            let seq = self.alloc_seq();
            let retained = RetainedSpecimen {
                id: spec.id.clone(),
                revision: spec.revision.clone(),
                payload,
                content_digest: actual_digest.clone(),
                seq,
            };
            self.specimens.insert(key, retained);
        }

        let val_id = format!("val-{}-r{}-orig", spec.id, spec.revision);
        let space_id = format!("space-{}-r{}-orig", spec.id, spec.revision);
        let unit = match spec.kind {
            SpecimenKind::Bytes => "byte",
            SpecimenKind::Utf16Units => "utf16-unit",
        };
        let worker_buf = ParsedBufferRef {
            id: spec.buffer.id.clone(),
            byte_length: spec.buffer.byte_length,
            sha256: Some(actual_digest.clone()),
            residency: BufferResidency::WorkerHandle {
                worker_epoch: req.worker_epoch.clone(),
            },
        };

        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, std::slice::from_ref(&worker_buf), "", &mut out)?;
            out.write_str("{\"op\":\"register-specimen\",\"original\":{\"available_ranges\":[")?;
            write_span(
                &mut out,
                &val_id,
                &space_id,
                0,
                u64::try_from(spec.length).unwrap_or(u64::MAX),
            )?;
            out.write_str("],\"content\":{\"kind\":\"unavailable\",\"reason\":\"Retained in worker; query via read-value\"},\"extent\":\"complete\",\"id\":")?;
            write_str(&mut out, &val_id)?;
            out.write_str(",\"primary_space\":")?;
            write_str(&mut out, &space_id)?;
            out.write_str(",\"role\":\"original\",\"specimen\":{\"id\":")?;
            write_str(&mut out, &spec.id)?;
            out.write_str(",\"revision\":")?;
            write_str(&mut out, &spec.revision)?;
            out.write_str("}},\"space\":{\"extent\":{\"kind\":\"complete\",\"length\":")?;
            write!(out, "{}}},\"id\":", spec.length)?;
            write_str(&mut out, &space_id)?;
            out.write_str(",\"unit\":")?;
            write_str(&mut out, unit)?;
            out.write_str(",\"value\":")?;
            write_str(&mut out, &val_id)?;
            out.write_str("},\"specimen\":")?;
            write_specimen_json(
                &mut out,
                &spec.id,
                &spec.revision,
                spec.kind,
                spec.length,
                Some(&actual_digest),
                spec.origin,
                spec.origin_metadata.as_ref(),
                &worker_buf,
                spec.serialization,
            )?;
            out.write_str("}}")
        })();

        res.map(|()| EngineReply {
            json: out.into_string(),
            buffers: Vec::new(),
        })
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing register-specimen response",
            )
        })
    }

    fn op_release_specimen(
        &mut self,
        req: &ParsedRequest,
        spec_ref: &SpecimenRef,
    ) -> Result<EngineReply, RequestError> {
        self.specimens
            .remove(&(spec_ref.id.clone(), spec_ref.revision.clone()));

        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &[], "", &mut out)?;
            out.write_str("{\"op\":\"release-specimen\",\"released\":{\"id\":")?;
            write_str(&mut out, &spec_ref.id)?;
            out.write_str(",\"revision\":")?;
            write_str(&mut out, &spec_ref.revision)?;
            out.write_str("}}}")
        })();
        res.map(|()| EngineReply {
            json: out.into_string(),
            buffers: Vec::new(),
        })
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing release-specimen response",
            )
        })
    }

    fn insert_policy(&mut self, compiled: CompiledPolicy) {
        if !self.policies.contains_key(&compiled.digest_hex)
            && self.policies.len() >= MAX_RETAINED_POLICIES
            && let Some(first_key) = self.policies.keys().next().cloned()
        {
            self.policies.remove(&first_key);
        }
        self.policies.insert(compiled.digest_hex.clone(), compiled);
    }

    fn op_compile_policy(
        &mut self,
        req: &ParsedRequest,
        document: &str,
        parse_limits: &JcsValue,
    ) -> Result<EngineReply, RequestError> {
        let outcome = compile_policy_document(document, parse_limits);
        if let PolicyCompileOutcome::Compiled(ref compiled) = outcome {
            self.insert_policy((**compiled).clone());
        }

        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &[], "", &mut out)?;
            out.write_str("{\"op\":\"compile-policy\",\"result\":")?;
            write_compile_result_json(&outcome, &mut out)?;
            out.write_str("}}")
        })();
        res.map(|()| EngineReply {
            json: out.into_string(),
            buffers: Vec::new(),
        })
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing compile-policy response",
            )
        })
    }

    fn resolve_policy_for_run(
        &mut self,
        req: &ParsedRequest,
        policy: &crate::codec::ParsedPolicyIdentity,
    ) -> Result<CompiledPolicy, RequestError> {
        let compiled = match self.policies.get(&policy.digest).cloned() {
            Some(c) if c.canonical_document == policy.canonical_document => c,
            _ => match compile_policy_document(&policy.canonical_document, &JcsValue::Null) {
                PolicyCompileOutcome::Compiled(c) => {
                    self.insert_policy((*c).clone());
                    *c
                }
                PolicyCompileOutcome::Invalid { code, message, .. } => {
                    return Err(RequestError::new(
                        &req.request_id,
                        &req.worker_epoch,
                        req.op_name,
                        RpcErrorCode::InvalidRequest,
                        format!("invalid policy canonical_document ({code}): {message}"),
                    ));
                }
            },
        };
        if policy.core != "core@1" || policy.schema != "policy-document@1" {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                "unsupported policy core or schema identifier",
            ));
        }
        if compiled.digest_hex != policy.digest
            || compiled.field != policy.field
            || compiled.edition_id != policy.edition_id
            || compiled.edition_digest != policy.edition_digest
        {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                "policy identity fields do not match compiled canonical policy",
            ));
        }
        Ok(compiled)
    }

    fn op_evaluate(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedRunKey,
    ) -> Result<EngineReply, RequestError> {
        if key.analysis.worker_epoch != req.worker_epoch {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::StaleEpoch,
                format!(
                    "RunKey worker_epoch {} does not match request worker_epoch {}",
                    key.analysis.worker_epoch, req.worker_epoch
                ),
            ));
        }

        let spec_key = (
            key.analysis.specimen.id.clone(),
            key.analysis.specimen.revision.clone(),
        );
        let specimen = self.specimens.get(&spec_key).cloned().ok_or_else(|| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidValue,
                format!(
                    "specimen {}@{} is not registered",
                    key.analysis.specimen.id, key.analysis.specimen.revision
                ),
            )
        })?;

        let compiled = self.resolve_policy_for_run(req, &key.policy)?;
        let (report_options, report_flags) = parse_report_options_with_flags(&key.report_options)
            .map_err(|msg| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                msg,
            )
        })?;
        let budget = budget_from_core(&key.core_budget);

        self.execute_evaluation(
            req,
            key,
            &specimen,
            &compiled,
            budget,
            &report_options,
            report_flags,
            None,
        )
    }

    fn op_reenter_accepted(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedRunKey,
        accepted_run: &RetainedRunRef,
    ) -> Result<EngineReply, RequestError> {
        if key.analysis.worker_epoch != req.worker_epoch
            || accepted_run.worker_epoch != req.worker_epoch
        {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::StaleEpoch,
                "worker_epoch mismatch on reenter-accepted-as-decoded-text",
            ));
        }
        if !matches!(
            key.analysis.interpretation,
            ParsedInterpretation::DecodedText
        ) {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                "reenter-accepted-as-decoded-text requires decoded-text interpretation",
            ));
        }
        let accepted_bytes = match self.runs.get(&accepted_run.run) {
            Some((_, RetainedRun::Evaluate(ev))) => {
                if ev.worker_epoch != req.worker_epoch {
                    return Err(RequestError::new(
                        &req.request_id,
                        &req.worker_epoch,
                        req.op_name,
                        RpcErrorCode::StaleEpoch,
                        "accepted_run belongs to another worker_epoch",
                    ));
                }
                match ev.eval.accepted() {
                    Some(acc) => acc.as_str().as_bytes().to_vec(),
                    None => {
                        return Err(RequestError::new(
                            &req.request_id,
                            &req.worker_epoch,
                            req.op_name,
                            RpcErrorCode::InvalidValue,
                            "accepted_run did not pass; cannot reenter refused or incomplete run",
                        ));
                    }
                }
            }
            Some((_, RetainedRun::Anatomy(_))) => {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InvalidValue,
                    "accepted_run is not an evaluation run",
                ));
            }
            None => {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::ReleasedRun,
                    format!("run {} is not retained", accepted_run.run),
                ));
            }
        };

        let digest = sha256_hex(&accepted_bytes);
        let len = accepted_bytes.len();
        let target_key = (
            key.analysis.specimen.id.clone(),
            key.analysis.specimen.revision.clone(),
        );
        let specimen = if let Some(existing) = self.specimens.get(&target_key) {
            if matches!(existing.payload, SpecimenPayload::Bytes(_))
                && existing.content_digest == digest
                && existing.payload.len() == len
            {
                existing.clone()
            } else {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InvalidRequest,
                    format!(
                        "specimen {}@{} already registered with different kind, length, or content_digest (specimen-conflict)",
                        target_key.0, target_key.1
                    ),
                ));
            }
        } else {
            self.enforce_specimen_cache_bounds(len);
            let seq = self.alloc_seq();
            let s = RetainedSpecimen {
                id: target_key.0.clone(),
                revision: target_key.1.clone(),
                payload: SpecimenPayload::Bytes(accepted_bytes),
                content_digest: digest.clone(),
                seq,
            };
            self.specimens.insert(target_key, s.clone());
            s
        };

        let compiled = self.resolve_policy_for_run(req, &key.policy)?;
        let (report_options, report_flags) = parse_report_options_with_flags(&key.report_options)
            .map_err(|msg| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                msg,
            )
        })?;
        let budget = budget_from_core(&key.core_budget);
        let reenter_buf = ParsedBufferRef {
            id: format!("buf-{}-reenter", key.analysis.run),
            byte_length: len,
            sha256: Some(digest),
            residency: BufferResidency::WorkerHandle {
                worker_epoch: req.worker_epoch.clone(),
            },
        };
        self.execute_evaluation(
            req,
            key,
            &specimen,
            &compiled,
            budget,
            &report_options,
            report_flags,
            Some(&reenter_buf),
        )
    }

    fn op_diagnose(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedRunKey,
        primary_ref: &RetainedRunRef,
        budget: &ParsedDebugBudget,
        event_kinds: &[String],
    ) -> Result<EngineReply, RequestError> {
        if key.analysis.worker_epoch != req.worker_epoch
            || primary_ref.worker_epoch != req.worker_epoch
        {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::StaleEpoch,
                "diagnose worker_epoch does not match request worker_epoch",
            ));
        }

        let primary_ev = match self.runs.get(&primary_ref.run) {
            Some((_, RetainedRun::Evaluate(ev))) => {
                if ev.worker_epoch != req.worker_epoch {
                    return Err(RequestError::new(
                        &req.request_id,
                        &req.worker_epoch,
                        req.op_name,
                        RpcErrorCode::StaleEpoch,
                        "primary_run belongs to another worker_epoch",
                    ));
                }
                ev.as_ref().clone()
            }
            Some((_, RetainedRun::Anatomy(_))) => {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InvalidValue,
                    "primary_run is not an evaluation run",
                ));
            }
            None => {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::ReleasedRun,
                    format!("primary_run {} is not retained", primary_ref.run),
                ));
            }
        };

        // Keep primary_run fresh in LRU so inserting the diagnostic run never evicts it.
        let fresh_seq = self.alloc_seq();
        if let Some((seq, _)) = self.runs.get_mut(&primary_ref.run) {
            *seq = fresh_seq;
        }

        let compiled = self.resolve_policy_for_run(req, &key.policy)?;
        let seq_hint = self.alloc_seq();
        let (reply, diag_retained) = crate::diagnose_bridge::run_diagnose_operation(
            &self.provider,
            req,
            key,
            primary_ref,
            &primary_ev,
            &compiled,
            budget,
            event_kinds,
            seq_hint,
        )?;
        self.insert_run(
            diag_retained.run_id.clone(),
            RetainedRun::Evaluate(Box::new(diag_retained)),
        );
        Ok(reply)
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_evaluation(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedRunKey,
        specimen: &RetainedSpecimen,
        compiled: &CompiledPolicy,
        budget: Budget,
        report_options: &ReportOptions,
        report_flags: ReportFlags,
        reenter_specimen_buf: Option<&ParsedBufferRef>,
    ) -> Result<EngineReply, RequestError> {
        let temp_utf8: String;
        let (input, orig_unit, orig_encoding): (Input<'_>, &'static str, Option<&'static str>) =
            match (&specimen.payload, key.analysis.interpretation) {
                (SpecimenPayload::Bytes(b), ParsedInterpretation::RawBytes { encoding }) => {
                    let inp = match encoding {
                        ByteEncoding::Utf8 => Input::Utf8Bytes(b),
                        ByteEncoding::Utf16Le => Input::Utf16LeBytes(b),
                        ByteEncoding::Utf16Be => Input::Utf16BeBytes(b),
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
                    (Input::Str(s), "byte", Some("utf-8"))
                }
                (SpecimenPayload::Utf16Units(u), ParsedInterpretation::NativeUtf16) => {
                    (Input::Utf16Units(u), "utf16-unit", None)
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
                    (Input::Str(&temp_utf8), "utf16-unit", None)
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

        let eval_owned = compiled
            .profile
            .evaluate_with_options(input, budget, report_options)
            .try_into_owned()
            .map_err(|_| {
                RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InternalError,
                    "failed to materialize owned evaluation",
                )
            })?;

        let run_id = key.analysis.run.clone();
        let orig_val_id = format!("val-{run_id}-orig");
        let orig_space_id = format!("space-{run_id}-orig");
        let accepted_val_id = format!("val-{run_id}-accepted");
        let accepted_space_id = format!("space-{run_id}-accepted");
        let candidate_val_id = format!("val-{run_id}-candidate");
        let snapshot_id = format!("snap-{run_id}");

        let mut replacements: Vec<(String, String)> = Vec::new();
        let mut repl_map: BTreeMap<String, String> = BTreeMap::new();
        for rec in eval_owned.ledger().records() {
            let text = rec.replacement();
            if !repl_map.contains_key(text) {
                let vid = format!("val-{run_id}-repl-{}", replacements.len());
                repl_map.insert(text.to_owned(), vid.clone());
                replacements.push((vid, text.to_owned()));
            }
        }

        let retained = RetainedEval {
            run_id: run_id.clone(),
            worker_epoch: req.worker_epoch.clone(),
            specimen_id: specimen.id.clone(),
            specimen_rev: specimen.revision.clone(),
            snapshot_id: snapshot_id.clone(),
            orig_val_id: orig_val_id.clone(),
            orig_space_id: orig_space_id.clone(),
            orig_payload: specimen.payload.clone(),
            orig_unit,
            orig_encoding,
            accepted_val_id: accepted_val_id.clone(),
            accepted_space_id: accepted_space_id.clone(),
            candidate_val_id: candidate_val_id.clone(),
            edition_id: compiled.edition_id.clone(),
            eval: eval_owned,
            replacements,
        };

        let mut out_buffers: Vec<OutboundBuffer> = Vec::new();
        let mut env_buf_refs: Vec<ParsedBufferRef> = Vec::new();

        let mut frame_buf = FallibleString::new();
        let frame_res = self.serialize_eval_frame(
            key,
            compiled,
            report_flags,
            &retained,
            &repl_map,
            &mut env_buf_refs,
            &mut out_buffers,
            &mut frame_buf,
        );
        if let Err(err) = frame_res {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                err.0,
                err.1,
            ));
        }

        self.insert_run(run_id, RetainedRun::Evaluate(Box::new(retained)));

        let mut out = FallibleString::new();
        let env_res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &env_buf_refs, "", &mut out)?;
            out.write_str("{\"frame\":")?;
            out.write_str(frame_buf.as_str())?;
            out.write_str(",\"op\":")?;
            write_str(&mut out, req.op_name)?;
            if let Some(buf) = reenter_specimen_buf {
                out.write_str(",\"specimen\":")?;
                write_specimen_json(
                    &mut out,
                    &specimen.id,
                    &specimen.revision,
                    SpecimenKind::Bytes,
                    buf.byte_length,
                    Some(&specimen.content_digest),
                    SpecimenOrigin::Conversion,
                    None,
                    buf,
                    SpecimenSerialization::Bytes,
                )?;
            }
            out.write_str("}}")
        })();
        env_res
            .map(|()| EngineReply {
                json: out.into_string(),
                buffers: out_buffers,
            })
            .map_err(|_| {
                RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::ResourceLimit,
                    "allocation failed serializing evaluate response",
                )
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn serialize_eval_frame(
        &self,
        key: &ParsedRunKey,
        compiled: &CompiledPolicy,
        report_flags: ReportFlags,
        ev: &RetainedEval,
        repl_map: &BTreeMap<String, String>,
        env_buf_refs: &mut Vec<ParsedBufferRef>,
        out_buffers: &mut Vec<OutboundBuffer>,
        out: &mut FallibleString,
    ) -> Result<(), (RpcErrorCode, String)> {
        let eval = &ev.eval;
        let ev_core_id = "ev-eval-core";
        let ev_opt_id = "ev-eval-opt";
        let orig_len = u64::try_from(ev.orig_payload.len()).unwrap_or(u64::MAX);

        let ledger_page_json = match eval.outcome() {
            Outcome::Pass(_) => Some(
                build_ledger_page_json(
                    ev,
                    repl_map,
                    &self.provider.id,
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

        let fmt_res = (|| -> fmt::Result {
            out.write_str("{\"analysis_runs\":[{\"analysis_options\":")?;
            key.analysis.analysis_options.write_canonical(out)?;
            out.write_str(",\"interpretation\":")?;
            write_interpretation_json(key.analysis.interpretation, out)?;
            out.write_str(",\"provider\":")?;
            write_provider_identity(&self.provider, out)?;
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
            out.write_str(",\"diagnostic_bindings\":[]")?;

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
            write_provider_identity(&self.provider, out)?;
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
            out.write_str("},\"retired_worker_pages\":[],\"retained_host_bytes\":\"0\",\"usage\":{\"evidence\":")?;
            write_str(out, ev_core_id)?;
            out.write_str(",\"status\":\"available\",\"value\":{\"accounting_id\":")?;
            write_str(out, text_policy::ACCOUNTING_EDITION)?;
            write!(out, ",\"debugger_retained_bytes\":{{\"evidence\":",)?;
            write_str(out, ev_core_id)?;
            write!(
                out,
                ",\"status\":\"available\",\"value\":\"0\"}},\"debugger_work\":{{\"evidence\":",
            )?;
            write_str(out, ev_core_id)?;
            write!(
                out,
                ",\"status\":\"available\",\"value\":\"0\"}},\"input_bytes\":{{\"evidence\":",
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
            let any_section_incomplete =
                matches!(report.counts_state(), SectionState::Incomplete(_))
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
                || (report_flags.edit_map
                    && matches!(report.edit_map_state(), SectionState::Omitted))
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

            out.write_str(",\"evidence_records\":[")?;
            write_eval_core_evidence_record(ev, &compiled.edition_id, &self.provider.id, out)?;
            out.write_str(",{\"assumptions\":[],\"basis\":\"engine-result\",\"claim_support\":")?;
            write_str(out, opt_claim_support)?;
            out.write_str(",\"domain\":[")?;
            write_span(out, &ev.orig_val_id, &ev.orig_space_id, 0, orig_len)?;
            out.write_str("],\"domain_scan\":")?;
            write_str(out, opt_domain_scan)?;
            out.write_str(",\"id\":")?;
            write_str(out, ev_opt_id)?;
            out.write_str(",\"provider\":")?;
            write_str(out, &self.provider.id)?;
            out.write_str(",\"references\":[\"core@1\"]}]")?;

            out.write_str(",\"glyphs\":{\"reason\":\"no qualified shaping provider attached\",\"status\":\"unsupported\"}")?;

            // Ledgers
            out.write_str(",\"ledgers\":[")?;
            if let Some((_, page_json)) = &ledger_page_json {
                out.write_str(page_json)?;
            }
            out.write_str("]")?;

            // Metadata: structured report details (counts, findings, observations, limits)
            out.write_str(",\"metadata\":{\"report\":")?;
            write_report_metadata_json(ev, eval, out)?;
            out.write_str(",\"stage_work_breakdown\":\"use diagnose for stage trace\"}")?;

            out.write_str(",\"normalization\":{\"reason\":\"use diagnose for normalization lens\",\"status\":\"not-requested\"}")?;
            out.write_str(",\"providers\":[")?;
            write_provider_identity(&self.provider, out)?;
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

            out.write_str("],\"specimens\":[],\"stages\":{\"reason\":\"use diagnose for stage trace\",\"status\":\"not-requested\"}")?;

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

            out.write_str("]}")
        })();

        fmt_res.map_err(|_| {
            (
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing evaluation frame".to_owned(),
            )
        })
    }

    fn op_inspect_range(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedAnalysisKey,
        range: &ParsedSpan,
        query: &str,
        lenses: &[String],
        budget: &ParsedDebugBudget,
    ) -> Result<EngineReply, RequestError> {
        if key.worker_epoch != req.worker_epoch {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::StaleEpoch,
                "AnalysisKey worker_epoch does not match request worker_epoch",
            ));
        }

        let edition = Edition::latest().ok_or_else(|| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::UnsupportedCapability,
                "no compiled Unicode edition available in this build",
            )
        })?;

        let spec_key = (key.specimen.id.clone(), key.specimen.revision.clone());
        let specimen = self.specimens.get(&spec_key).cloned().ok_or_else(|| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidValue,
                format!(
                    "specimen {}@{} is not registered",
                    key.specimen.id, key.specimen.revision
                ),
            )
        })?;

        let spec_len = u64::try_from(specimen.payload.len()).unwrap_or(u64::MAX);
        if range.end > spec_len {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                format!("range end {} exceeds specimen length {spec_len}", range.end),
            ));
        }

        let snapshot_id = format!("snap-anat-{}", key.run);
        let anat = analyze_anatomy(
            &specimen.payload,
            key,
            budget,
            edition,
            snapshot_id,
            range.value.clone(),
            range.space.clone(),
        )
        .map_err(|(code, msg)| {
            let rpc = match code {
                "invalid-value" => RpcErrorCode::InvalidValue,
                "resource-limit" => RpcErrorCode::ResourceLimit,
                _ => RpcErrorCode::InvalidRequest,
            };
            RequestError::new(&req.request_id, &req.worker_epoch, req.op_name, rpc, msg)
        })?;

        let page_id = format!("pg-anat-{}-0", key.run);
        let page = build_anatomy_page_json(
            &anat,
            &page_id,
            query,
            "anatomy",
            range,
            0,
            budget,
            &self.provider.id,
            "ev-anatomy-1",
            "ev-nfc-1",
        )
        .map_err(|(code, msg)| {
            let rpc = if code == "resource-limit" {
                RpcErrorCode::ResourceLimit
            } else {
                RpcErrorCode::InvalidPage
            };
            RequestError::new(&req.request_id, &req.worker_epoch, req.op_name, rpc, msg)
        })?;

        let mut frame_buf = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &[], "", &mut frame_buf)?;
            frame_buf.write_str("{\"frame\":")?;
            write_inspect_range_frame_json(
                &anat,
                key,
                range,
                query,
                lenses,
                budget,
                &self.provider,
                &page,
                &mut frame_buf,
            )?;
            frame_buf.write_str(",\"op\":\"inspect-range\"}}")
        })();

        self.insert_run(key.run.clone(), RetainedRun::Anatomy(Box::new(anat)));

        res.map(|()| EngineReply {
            json: frame_buf.into_string(),
            buffers: Vec::new(),
        })
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing inspect-range frame",
            )
        })
    }

    fn op_project(
        &mut self,
        req: &ParsedRequest,
        run_ref: &RetainedRunRef,
        range: &ParsedSpan,
        target: &str,
        direction: ProjectDirection,
        budget: &ParsedDebugBudget,
    ) -> Result<EngineReply, RequestError> {
        if run_ref.worker_epoch != req.worker_epoch {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::StaleEpoch,
                "run worker_epoch does not match request worker_epoch",
            ));
        }

        let next_seq = self.alloc_seq();
        if let Some((seq, entry)) = self.runs.get_mut(&run_ref.run) {
            if entry.worker_epoch() != req.worker_epoch {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::StaleEpoch,
                    "retained run belongs to a different worker_epoch",
                ));
            }
            *seq = next_seq;
        }
        let Some((_, entry)) = self.runs.get(&run_ref.run) else {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ReleasedRun,
                format!("run {} is not retained or was released", run_ref.run),
            ));
        };

        let RetainedRun::Evaluate(ev) = entry else {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidValue,
                "project requires an evaluation run",
            ));
        };

        let ev_proj_id = "ev-project-1";
        let orig_len = u64::try_from(ev.orig_payload.len()).unwrap_or(u64::MAX);
        let mut out = FallibleString::new();

        let res = (|| -> fmt::Result {
            // Write envelope with interned evidence record for projection
            out.write_str("{\"buffers\":[],\"evidence_records\":[{\"assumptions\":[],\"basis\":\"engine-result\",\"claim_support\":\"established\",\"domain\":[")?;
            write_span(&mut out, &ev.orig_val_id, &ev.orig_space_id, 0, orig_len)?;
            out.write_str("],\"domain_scan\":\"complete\",\"id\":")?;
            write_str(&mut out, ev_proj_id)?;
            out.write_str(",\"provider\":")?;
            write_str(&mut out, &self.provider.id)?;
            out.write_str(",\"references\":[\"core@1\",\"edit-map\"]}],\"operation\":{\"op\":\"project\",\"range\":")?;
            write_span(&mut out, &range.value, &range.space, range.start, range.end)?;
            out.write_str(",\"result\":")?;

            match direction {
                ProjectDirection::Forward => {
                    out.write_str("{\"direction\":\"forward\",\"projection\":")?;
                    if target != ev.accepted_val_id {
                        out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Projection scope is accepted-only; target lacks an explicit diagnostic relation map\"}")?;
                    } else if range.value != ev.orig_val_id || range.space != ev.orig_space_id {
                        out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Forward projection requires an original-space span\"}")?;
                    } else if let Some(acc) = ev.eval.accepted() {
                        if let Some(edit_map) = acc.edit_map() {
                            if let Some(orig_span) =
                                Span::new(edit_map.original_source().id(), range.start, range.end)
                            {
                                let mut meter = WorkBudget::new(budget.work);
                                match edit_map.project_span(orig_span, &mut meter) {
                                    Ok(ProjectedSpan::Exact(s)) => {
                                        out.write_str("{\"evidence\":")?;
                                        write_str(&mut out, ev_proj_id)?;
                                        out.write_str(",\"kind\":\"exact\",\"target\":")?;
                                        write_span(
                                            &mut out,
                                            &ev.accepted_val_id,
                                            &ev.accepted_space_id,
                                            s.start(),
                                            s.end(),
                                        )?;
                                        out.write_char('}')?;
                                    }
                                    Ok(ProjectedSpan::Ambiguous { covering }) => {
                                        out.write_str("{\"covering\":")?;
                                        write_span(
                                            &mut out,
                                            &ev.accepted_val_id,
                                            &ev.accepted_space_id,
                                            covering.start(),
                                            covering.end(),
                                        )?;
                                        out.write_str(",\"evidence\":")?;
                                        write_str(&mut out, ev_proj_id)?;
                                        out.write_str(",\"kind\":\"ambiguous\"}")?;
                                    }
                                    Ok(ProjectedSpan::Deleted(anchor)) => {
                                        out.write_str("{\"anchor\":")?;
                                        crate::codec::write_anchor(
                                            &mut out,
                                            &ev.accepted_val_id,
                                            &ev.accepted_space_id,
                                            anchor.offset(),
                                            affinity_str(anchor.affinity()),
                                        )?;
                                        out.write_str(",\"evidence\":")?;
                                        write_str(&mut out, ev_proj_id)?;
                                        out.write_str(",\"kind\":\"deleted\"}")?;
                                    }
                                    Ok(ProjectedSpan::Unavailable) | Err(_) | Ok(_) => {
                                        out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Projection budget exhausted or span out of bounds\"}")?;
                                    }
                                }
                            } else {
                                out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Invalid projection span\"}")?;
                            }
                        } else {
                            out.write_str("{\"kind\":\"unavailable\",\"reason\":\"edit_map was not enabled in ReportOptions for this run\"}")?;
                        }
                    } else {
                        out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Evaluation did not pass; no accepted output exists\"}")?;
                    }
                    out.write_char('}')?;
                }
                ProjectDirection::Backward => {
                    out.write_str("{\"attribution\":")?;
                    if range.value != ev.accepted_val_id || range.space != ev.accepted_space_id {
                        out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Backward projection requires an accepted-output span\"}")?;
                    } else if target != ev.orig_val_id {
                        out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Backward projection targets the original value\"}")?;
                    } else if let Some(acc) = ev.eval.accepted() {
                        if let Some(edit_map) = acc.edit_map() {
                            let min_work = 1u64.saturating_add(
                                u64::try_from(edit_map.passes().len()).unwrap_or(u64::MAX),
                            );
                            if budget.work < min_work {
                                out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Projection work budget exhausted\"}")?;
                            } else if range.end
                                > u64::try_from(acc.as_str().len()).unwrap_or(u64::MAX)
                            {
                                out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Output span out of bounds\"}")?;
                            } else {
                                let attr = edit_map.attribute_output_range(range.start, range.end);
                                write_backward_attribution_json(
                                    &attr,
                                    &ev.orig_val_id,
                                    &ev.orig_space_id,
                                    ev_proj_id,
                                    &mut out,
                                )?;
                            }
                        } else {
                            out.write_str("{\"kind\":\"unavailable\",\"reason\":\"edit_map was not enabled in ReportOptions for this run\"}")?;
                        }
                    } else {
                        out.write_str("{\"kind\":\"unavailable\",\"reason\":\"Evaluation did not pass; no accepted output exists\"}")?;
                    }
                    out.write_str(",\"direction\":\"backward\"}")?;
                }
            }

            out.write_str(",\"run\":{\"run\":")?;
            write_str(&mut out, &run_ref.run)?;
            out.write_str(",\"worker_epoch\":")?;
            write_str(&mut out, &run_ref.worker_epoch)?;
            out.write_str("},\"target\":")?;
            write_str(&mut out, target)?;
            out.write_str("},\"request\":")?;
            write_str(&mut out, &req.request_id)?;
            out.write_str(",\"schema\":")?;
            write_schema(&mut out)?;
            out.write_str(",\"status\":\"ok\",\"worker_epoch\":")?;
            write_str(&mut out, &req.worker_epoch)?;
            out.write_char('}')
        })();

        res.map(|()| EngineReply {
            json: out.into_string(),
            buffers: Vec::new(),
        })
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing project response",
            )
        })
    }

    fn op_read_value(
        &mut self,
        req: &ParsedRequest,
        run_ref: &RetainedRunRef,
        value_id: &str,
        range: &ParsedSpan,
        query_id: &str,
        budget: &ParsedDebugBudget,
    ) -> Result<EngineReply, RequestError> {
        if run_ref.worker_epoch != req.worker_epoch {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::StaleEpoch,
                "run worker_epoch does not match request worker_epoch",
            ));
        }

        let next_seq = self.alloc_seq();
        if let Some((seq, entry)) = self.runs.get_mut(&run_ref.run) {
            if entry.worker_epoch() != req.worker_epoch {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::StaleEpoch,
                    "retained run belongs to another worker_epoch",
                ));
            }
            *seq = next_seq;
        }
        let Some((_, entry)) = self.runs.get(&run_ref.run) else {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ReleasedRun,
                format!("run {} is not retained", run_ref.run),
            ));
        };

        let RetainedRun::Evaluate(ev) = entry else {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidValue,
                "read-value requires an evaluation run",
            ));
        };

        let mut le_scratch = Vec::<u8>::new();
        let (bytes_slice, serialization, space_id, total_axis_len): (
            &[u8],
            &'static str,
            String,
            usize,
        ) = if value_id == ev.orig_val_id {
            match &ev.orig_payload {
                SpecimenPayload::Bytes(b) => {
                    (b.as_slice(), "bytes", ev.orig_space_id.clone(), b.len())
                }
                SpecimenPayload::Utf16Units(u) => {
                    le_scratch
                        .try_reserve_exact(u.len().saturating_mul(2))
                        .map_err(|_| {
                            RequestError::new(
                                &req.request_id,
                                &req.worker_epoch,
                                req.op_name,
                                RpcErrorCode::ResourceLimit,
                                "allocation failed serializing UTF-16 value",
                            )
                        })?;
                    for &unit in u {
                        le_scratch.extend_from_slice(&unit.to_le_bytes());
                    }
                    (
                        le_scratch.as_slice(),
                        "utf16-units-le",
                        ev.orig_space_id.clone(),
                        u.len(),
                    )
                }
            }
        } else if value_id == ev.accepted_val_id
            && let Some(acc) = ev.eval.accepted()
        {
            let b = acc.as_str().as_bytes();
            (b, "utf8", ev.accepted_space_id.clone(), b.len())
        } else if value_id == ev.candidate_val_id
            && let Outcome::Refuse(refused) = ev.eval.outcome()
            && let Some(cand) = refused.diagnostic_candidate()
        {
            let b = cand.as_bytes();
            (b, "utf8", format!("space-{}-candidate", ev.run_id), b.len())
        } else if let Some((_, text)) = ev.replacements.iter().find(|(id, _)| id == value_id) {
            let b = text.as_bytes();
            (b, "utf8", format!("space-{value_id}"), b.len())
        } else {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidValue,
                format!("unknown value {value_id} in run {}", run_ref.run),
            ));
        };

        let start = usize::try_from(range.start).unwrap_or(usize::MAX);
        let end = usize::try_from(range.end).unwrap_or(usize::MAX);
        if start > end || end > total_axis_len {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                format!("range [{start}, {end}) out of bounds for value length {total_axis_len}"),
            ));
        }

        let is_u16 = serialization == "utf16-units-le";
        let max_page_bytes = usize::try_from(budget.serialized_bytes)
            .unwrap_or(MAX_PAGE_BYTES)
            .min(MAX_PAGE_BYTES);
        let max_retained_bytes = usize::try_from(budget.retained_bytes)
            .unwrap_or(MAX_PAGE_BYTES)
            .min(MAX_PAGE_BYTES);
        let max_chunk_bytes = max_page_bytes.min(max_retained_bytes).max(1);
        let max_units_by_bytes = if is_u16 {
            (max_chunk_bytes / 2).max(1)
        } else {
            max_chunk_bytes.max(1)
        };
        let mut chunk_end = end.min(start.saturating_add(max_units_by_bytes));
        if !is_u16 && serialization == "utf8" && chunk_end < end && max_units_by_bytes >= 4 {
            let mut steps = 0usize;
            while chunk_end > start && steps < 3 {
                let is_cont = bytes_slice
                    .get(chunk_end)
                    .is_some_and(|b| (*b & 0xC0) == 0x80);
                if !is_cont {
                    break;
                }
                chunk_end -= 1;
                steps += 1;
            }
        }
        let byte_start = if is_u16 {
            start.saturating_mul(2)
        } else {
            start
        };
        let byte_end = if is_u16 {
            chunk_end.saturating_mul(2)
        } else {
            chunk_end
        };
        let chunk_slice = bytes_slice.get(byte_start..byte_end).unwrap_or(&[]);

        let mut chunk_vec = Vec::new();
        chunk_vec
            .try_reserve_exact(chunk_slice.len())
            .map_err(|_| {
                RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::ResourceLimit,
                    "allocation failed copying value chunk",
                )
            })?;
        chunk_vec.extend_from_slice(chunk_slice);
        let digest = sha256_hex(&chunk_vec);
        let buf_id = format!("buf-{}-val-{value_id}-{start}", ev.run_id);
        let bref = ParsedBufferRef {
            id: buf_id.clone(),
            byte_length: chunk_vec.len(),
            sha256: Some(digest),
            residency: BufferResidency::HostCopy,
        };
        let ev_val_id = "ev-read-value-1";
        let next_cursor = if chunk_end < end {
            Some(format!("val:{value_id}:{chunk_end}:{end}"))
        } else {
            None
        };
        let total_chunks = if chunk_end >= end {
            1usize
        } else {
            1usize.saturating_add(end.saturating_sub(chunk_end).div_ceil(max_units_by_bytes))
        };

        let mut items_buf = FallibleString::new();
        let items_res = (|| -> fmt::Result {
            items_buf.write_str("{\"buffer\":")?;
            write_buffer_ref(
                &mut items_buf,
                &bref.id,
                bref.byte_length,
                bref.sha256.as_deref(),
                None,
            )?;
            items_buf.write_str(",\"evidence\":")?;
            write_str(&mut items_buf, ev_val_id)?;
            items_buf.write_str(",\"range\":")?;
            write_span(
                &mut items_buf,
                value_id,
                &space_id,
                u64::try_from(start).unwrap_or(u64::MAX),
                u64::try_from(chunk_end).unwrap_or(u64::MAX),
            )?;
            items_buf.write_str(",\"serialization\":")?;
            write_str(&mut items_buf, serialization)?;
            items_buf.write_char('}')
        })();
        if items_res.is_err() {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing value chunk item",
            ));
        }

        let mut ref_buf = FallibleString::new();
        let ref_res = (|| -> fmt::Result {
            ref_buf.write_str("{\"id\":")?;
            write_str(&mut ref_buf, &format!("pg-val-{value_id}-{start}"))?;
            ref_buf.write_str(",\"kind\":\"value-chunks\"")?;
            if let Some(nxt) = &next_cursor {
                ref_buf.write_str(",\"next\":")?;
                write_str(&mut ref_buf, nxt)?;
            }
            ref_buf.write_str(",\"provider\":")?;
            write_str(&mut ref_buf, &self.provider.id)?;
            ref_buf.write_str(",\"query\":{\"id\":")?;
            write_str(&mut ref_buf, query_id)?;
            ref_buf.write_str(",\"lens\":\"value-chunks\",\"parameters\":{},\"ranges\":[")?;
            write_span(&mut ref_buf, value_id, &space_id, range.start, range.end)?;
            ref_buf.write_str("],\"target_value\":")?;
            write_str(&mut ref_buf, value_id)?;
            ref_buf.write_str("},\"run\":")?;
            write_str(&mut ref_buf, &ev.run_id)?;
            ref_buf.write_str(",\"snapshot\":")?;
            write_str(&mut ref_buf, &ev.snapshot_id)?;
            ref_buf.write_str(",\"specimen\":{\"id\":")?;
            write_str(&mut ref_buf, &ev.specimen_id)?;
            ref_buf.write_str(",\"revision\":")?;
            write_str(&mut ref_buf, &ev.specimen_rev)?;
            ref_buf.write_str("},\"total\":{\"evidence\":")?;
            write_str(&mut ref_buf, ev_val_id)?;
            write!(
                ref_buf,
                ",\"status\":\"available\",\"value\":\"{total_chunks}\"}},\"worker_epoch\":",
            )?;
            write_str(&mut ref_buf, &ev.worker_epoch)?;
            ref_buf.write_char('}')
        })();
        if ref_res.is_err() {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing value page reference",
            ));
        }

        let page_json = finalize_serialized_page_json(
            ev_val_id,
            items_buf.as_str(),
            ref_buf.as_str(),
            max_page_bytes,
        )
        .map_err(|(_, msg)| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                msg,
            )
        })?;

        let mut ev_buf = FallibleString::new();
        let ev_res = (|| -> fmt::Result {
            let domain_scan = if start == 0 && chunk_end == total_axis_len {
                "complete"
            } else {
                "partial"
            };
            ev_buf.write_str("{\"assumptions\":[],\"basis\":\"pinned-algorithm\",\"claim_support\":\"established\",\"domain\":[")?;
            write_span(
                &mut ev_buf,
                value_id,
                &space_id,
                0,
                u64::try_from(total_axis_len).unwrap_or(u64::MAX),
            )?;
            ev_buf.write_str("],\"domain_scan\":")?;
            write_str(&mut ev_buf, domain_scan)?;
            ev_buf.write_str(",\"examined\":[")?;
            write_span(
                &mut ev_buf,
                value_id,
                &space_id,
                u64::try_from(start).unwrap_or(u64::MAX),
                u64::try_from(chunk_end).unwrap_or(u64::MAX),
            )?;
            ev_buf.write_str("],\"id\":")?;
            write_str(&mut ev_buf, ev_val_id)?;
            ev_buf.write_str(",\"provider\":")?;
            write_str(&mut ev_buf, &self.provider.id)?;
            ev_buf.write_str(",\"references\":[\"core@1\"]}")
        })();
        if ev_res.is_err() {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing read-value evidence",
            ));
        }

        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, std::slice::from_ref(&bref), ev_buf.as_str(), &mut out)?;
            out.write_str("{\"op\":\"read-value\",\"page\":{\"evidence\":")?;
            write_str(&mut out, ev_val_id)?;
            out.write_str(",\"status\":\"available\",\"value\":")?;
            out.write_str(&page_json)?;
            out.write_str("}}}")
        })();

        res.map(|()| EngineReply {
            json: out.into_string(),
            buffers: vec![OutboundBuffer {
                id: buf_id,
                bytes: chunk_vec,
            }],
        })
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing read-value response",
            )
        })
    }

    fn op_page(
        &mut self,
        req: &ParsedRequest,
        run_ref: &RetainedRunRef,
        reference: &ParsedPageRef,
        budget: &ParsedDebugBudget,
    ) -> Result<EngineReply, RequestError> {
        if run_ref.worker_epoch != req.worker_epoch || reference.worker_epoch != req.worker_epoch {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::StaleEpoch,
                "page worker_epoch does not match request worker_epoch",
            ));
        }
        if reference.run != run_ref.run {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidPage,
                "page reference run disagrees with operation.run",
            ));
        }

        let next_seq = self.alloc_seq();
        if let Some((seq, entry)) = self.runs.get_mut(&run_ref.run) {
            if entry.worker_epoch() != req.worker_epoch {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::StaleEpoch,
                    "retained run belongs to another worker_epoch",
                ));
            }
            *seq = next_seq;
        }
        let Some((_, entry)) = self.runs.get(&run_ref.run) else {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ReleasedRun,
                format!("run {} is not retained", run_ref.run),
            ));
        };

        match (entry, reference.kind) {
            (RetainedRun::Anatomy(anat), PageKind::Anatomy) => {
                if reference.snapshot != anat.snapshot_id
                    || reference.specimen.id != anat.specimen_id
                    || reference.specimen.revision != anat.specimen_rev
                    || reference.provider != self.provider.id
                {
                    return Err(RequestError::new(
                        &req.request_id,
                        &req.worker_epoch,
                        req.op_name,
                        RpcErrorCode::InvalidPage,
                        "page snapshot, specimen, or provider mismatch",
                    ));
                }
                let cursor = match reference.next.as_deref() {
                    Some(s) => s
                        .strip_prefix("anat:")
                        .and_then(|n| n.parse::<usize>().ok())
                        .ok_or_else(|| {
                            RequestError::new(
                                &req.request_id,
                                &req.worker_epoch,
                                req.op_name,
                                RpcErrorCode::InvalidPage,
                                "invalid anatomy continuation cursor",
                            )
                        })?,
                    None => 0,
                };
                let range = reference
                    .query
                    .ranges
                    .first()
                    .cloned()
                    .unwrap_or_else(|| ParsedSpan {
                        value: anat.orig_val_id.clone(),
                        space: anat.orig_space_id.clone(),
                        start: 0,
                        end: u64::try_from(anat.orig_length).unwrap_or(u64::MAX),
                    });
                let page = build_anatomy_page_json(
                    anat,
                    &reference.id,
                    &reference.query.id,
                    &reference.query.lens,
                    &range,
                    cursor,
                    budget,
                    &self.provider.id,
                    "ev-anatomy-1",
                    "ev-nfc-1",
                )
                .map_err(|(code, msg)| {
                    let rpc = if code == "resource-limit" {
                        RpcErrorCode::ResourceLimit
                    } else {
                        RpcErrorCode::InvalidPage
                    };
                    RequestError::new(&req.request_id, &req.worker_epoch, req.op_name, rpc, msg)
                })?;

                let mut ev_buf = FallibleString::new();
                if write_anatomy_evidence_records(
                    anat,
                    &self.provider.id,
                    "ev-anatomy-1",
                    "ev-nfc-1",
                    None,
                    &mut ev_buf,
                )
                .is_err()
                {
                    return Err(RequestError::new(
                        &req.request_id,
                        &req.worker_epoch,
                        req.op_name,
                        RpcErrorCode::ResourceLimit,
                        "allocation failed serializing anatomy page evidence",
                    ));
                }

                let mut out = FallibleString::new();
                let res = (|| -> fmt::Result {
                    write_ok_envelope_prefix(req, &[], ev_buf.as_str(), &mut out)?;
                    out.write_str("{\"op\":\"page\",\"page\":{\"evidence\":\"ev-anatomy-1\",\"status\":\"available\",\"value\":")?;
                    out.write_str(&page.page_json)?;
                    out.write_str("}}}")
                })();
                res.map(|()| EngineReply {
                    json: out.into_string(),
                    buffers: Vec::new(),
                })
                .map_err(|_| {
                    RequestError::new(
                        &req.request_id,
                        &req.worker_epoch,
                        req.op_name,
                        RpcErrorCode::ResourceLimit,
                        "allocation failed serializing anatomy page",
                    )
                })
            }
            (RetainedRun::Evaluate(ev), PageKind::RepairRecords) => {
                if reference.snapshot != ev.snapshot_id {
                    return Err(RequestError::new(
                        &req.request_id,
                        &req.worker_epoch,
                        req.op_name,
                        RpcErrorCode::InvalidPage,
                        "page snapshot mismatch",
                    ));
                }
                let cursor = match reference.next.as_deref() {
                    Some(s) => s
                        .strip_prefix("rep:")
                        .and_then(|n| n.parse::<usize>().ok())
                        .ok_or_else(|| {
                            RequestError::new(
                                &req.request_id,
                                &req.worker_epoch,
                                req.op_name,
                                RpcErrorCode::InvalidPage,
                                "invalid repair-records continuation cursor",
                            )
                        })?,
                    None => 0,
                };
                let mut repl_map = BTreeMap::new();
                for (vid, text) in &ev.replacements {
                    repl_map.insert(text.clone(), vid.clone());
                }
                let max_bytes = usize::try_from(budget.serialized_bytes)
                    .unwrap_or(MAX_PAGE_BYTES)
                    .min(MAX_PAGE_BYTES);
                let max_items = budget.page_items.min(MAX_PAGE_ITEMS);
                let (_, page_json) = build_ledger_page_json(
                    ev,
                    &repl_map,
                    &self.provider.id,
                    "ev-eval-core",
                    cursor,
                    max_items,
                    max_bytes,
                )
                .map_err(|(code, msg)| {
                    let rpc = if code == "resource-limit" {
                        RpcErrorCode::ResourceLimit
                    } else {
                        RpcErrorCode::InvalidPage
                    };
                    RequestError::new(&req.request_id, &req.worker_epoch, req.op_name, rpc, msg)
                })?;

                let mut ev_buf = FallibleString::new();
                if write_eval_core_evidence_record(
                    ev,
                    &ev.edition_id,
                    &self.provider.id,
                    &mut ev_buf,
                )
                .is_err()
                {
                    return Err(RequestError::new(
                        &req.request_id,
                        &req.worker_epoch,
                        req.op_name,
                        RpcErrorCode::ResourceLimit,
                        "allocation failed serializing repair ledger page evidence",
                    ));
                }

                let mut out = FallibleString::new();
                let res = (|| -> fmt::Result {
                    write_ok_envelope_prefix(req, &[], ev_buf.as_str(), &mut out)?;
                    out.write_str("{\"op\":\"page\",\"page\":{\"evidence\":\"ev-eval-core\",\"status\":\"available\",\"value\":")?;
                    out.write_str(&page_json)?;
                    out.write_str("}}}")
                })();
                res.map(|()| EngineReply {
                    json: out.into_string(),
                    buffers: Vec::new(),
                })
                .map_err(|_| {
                    RequestError::new(
                        &req.request_id,
                        &req.worker_epoch,
                        req.op_name,
                        RpcErrorCode::ResourceLimit,
                        "allocation failed serializing ledger page",
                    )
                })
            }
            _ => Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidPage,
                format!(
                    "page kind {} is unavailable for this retained run",
                    reference.kind.as_str()
                ),
            )),
        }
    }

    fn op_release_run(
        &mut self,
        req: &ParsedRequest,
        run_ref: &RetainedRunRef,
    ) -> Result<EngineReply, RequestError> {
        if run_ref.worker_epoch != req.worker_epoch {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::StaleEpoch,
                "release-run worker_epoch does not match request worker_epoch",
            ));
        }
        if self.runs.remove(&run_ref.run).is_none() {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ReleasedRun,
                format!("run {} is already released or unknown", run_ref.run),
            ));
        }

        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &[], "", &mut out)?;
            out.write_str("{\"op\":\"release-run\",\"released\":{\"run\":")?;
            write_str(&mut out, &run_ref.run)?;
            out.write_str(",\"worker_epoch\":")?;
            write_str(&mut out, &run_ref.worker_epoch)?;
            out.write_str("}}}")
        })();
        res.map(|()| EngineReply {
            json: out.into_string(),
            buffers: Vec::new(),
        })
        .map_err(|_| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing release-run response",
            )
        })
    }
}

// ============================================================================
// Helpers
// ============================================================================

pub(crate) fn write_eval_core_evidence_record(
    ev: &RetainedEval,
    edition_id: &str,
    provider_id: &str,
    out: &mut FallibleString,
) -> fmt::Result {
    let orig_len = u64::try_from(ev.orig_payload.len()).unwrap_or(u64::MAX);
    let claim_support = match ev.eval.outcome() {
        Outcome::Pass(_) | Outcome::Refuse(_) => "established",
        Outcome::Incomplete(_) => "unestablished",
    };
    let domain_scan = match ev.eval.outcome() {
        Outcome::Pass(_) => "complete",
        Outcome::Refuse(_) | Outcome::Incomplete(_) => "partial",
    };
    out.write_str("{\"assumptions\":[],\"basis\":\"engine-result\",\"claim_support\":")?;
    write_str(out, claim_support)?;
    out.write_str(",\"domain\":[")?;
    write_span(out, &ev.orig_val_id, &ev.orig_space_id, 0, orig_len)?;
    out.write_str("],\"domain_scan\":")?;
    write_str(out, domain_scan)?;
    out.write_str(",\"id\":\"ev-eval-core\",\"provider\":")?;
    write_str(out, provider_id)?;
    out.write_str(",\"references\":[\"core@1\",")?;
    write_str(out, edition_id)?;
    out.write_str("]}")
}

pub(crate) fn write_ok_envelope_prefix(
    req: &ParsedRequest,
    buffers: &[ParsedBufferRef],
    evidence_records_json: &str,
    out: &mut FallibleString,
) -> fmt::Result {
    out.write_str("{\"buffers\":[")?;
    for (idx, b) in buffers.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let epoch = match &b.residency {
            BufferResidency::HostCopy => None,
            BufferResidency::WorkerHandle { worker_epoch } => Some(worker_epoch.as_str()),
        };
        write_buffer_ref(out, &b.id, b.byte_length, b.sha256.as_deref(), epoch)?;
    }
    out.write_str("],\"evidence_records\":[")?;
    out.write_str(evidence_records_json)?;
    out.write_str("],\"request\":")?;
    write_str(out, &req.request_id)?;
    out.write_str(",\"schema\":")?;
    write_schema(out)?;
    out.write_str(",\"status\":\"ok\",\"worker_epoch\":")?;
    write_str(out, &req.worker_epoch)?;
    out.write_str(",\"operation\":")
}

pub(crate) fn budget_from_core(cb: &ParsedCoreBudget) -> Budget {
    let mut b = Budget::new()
        .with_input_bytes(cb.input_bytes)
        .with_output_bytes(cb.output_bytes)
        .with_working_storage_bytes(cb.working_storage_bytes)
        .with_work(cb.work);
    if let Some(ow) = cb.optional_work {
        b = b.with_optional_work(ow);
    }
    if let Some(os) = cb.optional_storage_bytes {
        b = b.with_optional_storage_bytes(os);
    }
    b
}

#[derive(Clone, Copy)]
pub(crate) struct ReportFlags {
    pub(crate) counts: bool,
    pub(crate) findings: bool,
    pub(crate) observations: bool,
    pub(crate) refused_candidate: bool,
    pub(crate) edit_map: bool,
}

impl Default for ReportFlags {
    fn default() -> Self {
        Self {
            counts: true,
            findings: true,
            observations: false,
            refused_candidate: false,
            edit_map: false,
        }
    }
}

pub(crate) fn parse_report_options_with_flags(
    val: &JcsValue,
) -> Result<(ReportOptions, ReportFlags), String> {
    if matches!(val, JcsValue::Null) {
        return Ok((ReportOptions::default(), ReportFlags::default()));
    }
    let Some(obj) = val.as_object() else {
        return Err("report_options must be an object".to_owned());
    };
    let mut opts = ReportOptions::new();
    let mut flags = ReportFlags::default();
    for (k, v) in obj.entries() {
        match k.as_str() {
            "counts" => {
                let JcsValue::Bool(b) = v else {
                    return Err("report_options.counts must be boolean".to_owned());
                };
                opts = opts.counts(*b);
                flags.counts = *b;
            }
            "refused_candidate" => {
                let JcsValue::Bool(b) = v else {
                    return Err("report_options.refused_candidate must be boolean".to_owned());
                };
                opts = opts.refused_candidate(*b);
                flags.refused_candidate = *b;
            }
            "edit_map" => {
                let JcsValue::Bool(b) = v else {
                    return Err("report_options.edit_map must be boolean".to_owned());
                };
                opts = opts.edit_map(*b);
                flags.edit_map = *b;
            }
            "findings" => {
                let Some(n) = v.as_u64() else {
                    return Err("report_options.findings must be non-negative integer".to_owned());
                };
                let cap = usize::try_from(n).unwrap_or(usize::MAX);
                opts = opts.findings(cap);
                flags.findings = cap > 0;
            }
            "observations" => {
                let Some(n) = v.as_u64() else {
                    return Err(
                        "report_options.observations must be non-negative integer".to_owned()
                    );
                };
                let cap = usize::try_from(n).unwrap_or(usize::MAX);
                opts = opts.observations(cap);
                flags.observations = cap > 0;
            }
            other => {
                return Err(format!("unknown report_options field: {other}"));
            }
        }
    }
    Ok((opts, flags))
}

fn affinity_str(a: Affinity) -> &'static str {
    match a {
        Affinity::Left => "left",
        Affinity::Right => "right",
    }
}

pub(crate) fn refusal_class_str(c: RefusalClass) -> &'static str {
    match c {
        RefusalClass::Rule => "rule",
        RefusalClass::RepairConflict(_) => "repair-conflict",
        RefusalClass::MaxLimitExceeded => "max-limit-exceeded",
        RefusalClass::MinLimitNotMet => "min-limit-not-met",
        RefusalClass::InvalidEncoding => "invalid-encoding",
        _ => "rule",
    }
}

pub(crate) fn exhaustion_str(e: Exhaustion) -> &'static str {
    match e {
        Exhaustion::InputBytes => "input-bytes",
        Exhaustion::OutputBytes => "output-bytes",
        Exhaustion::WorkingStorage => "working-storage",
        Exhaustion::Work => "work",
        Exhaustion::Cancelled => "cancelled",
        Exhaustion::AllocationFailed => "allocation-failed",
        Exhaustion::Internal => "internal",
        _ => "internal",
    }
}

fn repair_impact_str(impact: RepairImpact) -> &'static str {
    match impact {
        RepairImpact::Spelling => "spelling",
        RepairImpact::Layout => "layout",
        RepairImpact::DiscardedWhitespace => "discarded-whitespace",
        _ => "spelling",
    }
}

pub(crate) fn write_deciding_target_json(
    target: &DecidingTarget,
    out: &mut FallibleString,
) -> fmt::Result {
    match target {
        DecidingTarget::Rule(id) => {
            out.write_str("{\"id\":")?;
            write_str(out, id.as_str())?;
            out.write_str(",\"kind\":\"rule\"}")
        }
        DecidingTarget::Repertoire => out.write_str("{\"kind\":\"repertoire\"}"),
        DecidingTarget::MaxLimit { unit, bound } => {
            out.write_str("{\"bound\":")?;
            write_str(out, &bound.to_string())?;
            out.write_str(",\"kind\":\"max-limit\",\"unit\":")?;
            write_str(out, unit.id())?;
            out.write_char('}')
        }
        DecidingTarget::MinLimit { unit, bound } => {
            out.write_str("{\"bound\":")?;
            write_str(out, &bound.to_string())?;
            out.write_str(",\"kind\":\"min-limit\",\"unit\":")?;
            write_str(out, unit.id())?;
            out.write_char('}')
        }
        DecidingTarget::Absent => out.write_str("{\"kind\":\"absent\"}"),
        _ => out.write_str("{\"kind\":\"absent\"}"),
    }
}

fn write_source_backed_attribution_json(
    attr: &Attribution,
    orig_val_id: &str,
    orig_space_id: &str,
    ev_id: &str,
    out: &mut FallibleString,
) -> fmt::Result {
    match attr {
        Attribution::Exact(span) => {
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"kind\":\"exact\",\"source\":")?;
            write_span(out, orig_val_id, orig_space_id, span.start(), span.end())?;
            out.write_char('}')
        }
        Attribution::Covering(span) => {
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"kind\":\"covering\",\"source\":")?;
            write_span(out, orig_val_id, orig_space_id, span.start(), span.end())?;
            out.write_char('}')
        }
        Attribution::Disjoint(set) => {
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"kind\":\"disjoint\",\"sources\":[")?;
            for (i, span) in set.spans().iter().enumerate() {
                if i > 0 {
                    out.write_char(',')?;
                }
                write_span(out, orig_val_id, orig_space_id, span.start(), span.end())?;
            }
            out.write_str("]}")
        }
        _ => {
            // RepairRecord attribution in core@1 is source-backed; fallback safely to zero span covering.
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"kind\":\"covering\",\"source\":")?;
            write_span(out, orig_val_id, orig_space_id, 0, 0)?;
            out.write_char('}')
        }
    }
}

pub(crate) fn write_backward_attribution_json(
    attr: &Attribution,
    orig_val_id: &str,
    orig_space_id: &str,
    ev_id: &str,
    out: &mut FallibleString,
) -> fmt::Result {
    match attr {
        Attribution::Exact(_) | Attribution::Covering(_) | Attribution::Disjoint(_) => {
            write_source_backed_attribution_json(attr, orig_val_id, orig_space_id, ev_id, out)
        }
        Attribution::Inserted(anchor) => {
            out.write_str("{\"anchor\":")?;
            crate::codec::write_anchor(
                out,
                orig_val_id,
                orig_space_id,
                anchor.offset(),
                affinity_str(anchor.affinity()),
            )?;
            out.write_str(",\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"kind\":\"inserted\"}")
        }
        Attribution::Unavailable | _ => {
            out.write_str("{\"kind\":\"unavailable\",\"reason\":\"attribution unavailable\"}")
        }
    }
}

pub(crate) fn build_ledger_page_json(
    ev: &RetainedEval,
    repl_map: &BTreeMap<String, String>,
    provider_id: &str,
    ev_id: &str,
    cursor_idx: usize,
    max_items: usize,
    max_bytes: usize,
) -> Result<(String, String), (&'static str, String)> {
    let records = ev.eval.ledger().records();
    if cursor_idx > records.len() {
        return Err((
            "invalid-page",
            "repair ledger cursor out of range".to_owned(),
        ));
    }
    let total = records.len();
    let pass_val_id = format!("val-{}-pass-input", ev.run_id);
    let pass_space_id = format!("space-{}-pass-input", ev.run_id);
    let items_budget = max_bytes.saturating_sub(1024);

    let mut items_json = FallibleString::new();
    let mut next_cursor: Option<usize> = None;
    let mut rendered_count = 0usize;
    for (count, (idx, rec)) in records.iter().enumerate().skip(cursor_idx).enumerate() {
        if count >= max_items {
            next_cursor = Some(idx);
            break;
        }
        let item_str =
            serialize_repair_record(idx, rec, ev, repl_map, &pass_val_id, &pass_space_id, ev_id)
                .map_err(|()| {
                    (
                        "resource-limit",
                        "allocation failed serializing repair record".to_owned(),
                    )
                })?;
        let sep = usize::from(count > 0);
        if items_json
            .len()
            .saturating_add(sep)
            .saturating_add(item_str.len())
            > items_budget
        {
            if count == 0 {
                return Err((
                    "resource-limit",
                    "serialized_bytes budget too small for a single repair record".to_owned(),
                ));
            }
            next_cursor = Some(idx);
            break;
        }
        if count > 0 {
            let _ = items_json.try_push_str(",");
        }
        if items_json.try_push_str(&item_str).is_err() {
            return Err((
                "resource-limit",
                "allocation failed building ledger page".to_owned(),
            ));
        }
        rendered_count = count + 1;
    }
    let _ = rendered_count;

    let next_str = next_cursor.map(|n| format!("rep:{n}"));
    let page_id = format!("pg-rep-{}-{cursor_idx}", ev.run_id);

    let mut ref_buf = FallibleString::new();
    let ref_res = (|| -> fmt::Result {
        ref_buf.write_str("{\"id\":")?;
        write_str(&mut ref_buf, &page_id)?;
        ref_buf.write_str(",\"kind\":\"repair-records\"")?;
        if let Some(nxt) = &next_str {
            ref_buf.write_str(",\"next\":")?;
            write_str(&mut ref_buf, nxt)?;
        }
        ref_buf.write_str(",\"provider\":")?;
        write_str(&mut ref_buf, provider_id)?;
        ref_buf.write_str(",\"query\":{\"id\":\"q-ledger\",\"lens\":\"repair-records\",\"parameters\":{},\"ranges\":[]},\"run\":")?;
        write_str(&mut ref_buf, &ev.run_id)?;
        ref_buf.write_str(",\"snapshot\":")?;
        write_str(&mut ref_buf, &ev.snapshot_id)?;
        ref_buf.write_str(",\"specimen\":{\"id\":")?;
        write_str(&mut ref_buf, &ev.specimen_id)?;
        ref_buf.write_str(",\"revision\":")?;
        write_str(&mut ref_buf, &ev.specimen_rev)?;
        ref_buf.write_str("},\"total\":{\"evidence\":")?;
        write_str(&mut ref_buf, ev_id)?;
        write!(
            ref_buf,
            ",\"status\":\"available\",\"value\":\"{total}\"}},\"worker_epoch\":",
        )?;
        write_str(&mut ref_buf, &ev.worker_epoch)?;
        ref_buf.write_char('}')
    })();
    if ref_res.is_err() {
        return Err((
            "resource-limit",
            "allocation failed building ledger page ref".to_owned(),
        ));
    }

    let page_json =
        finalize_serialized_page_json(ev_id, items_json.as_str(), ref_buf.as_str(), max_bytes)?;
    Ok((ref_buf.into_string(), page_json))
}

fn serialize_repair_record(
    idx: usize,
    rec: &RepairRecord,
    ev: &RetainedEval,
    repl_map: &BTreeMap<String, String>,
    pass_val_id: &str,
    pass_space_id: &str,
    ev_id: &str,
) -> Result<String, ()> {
    let mut out = FallibleString::new();
    let range = rec.pass_input_range();
    let repl_id = repl_map
        .get(rec.replacement())
        .map(String::as_str)
        .unwrap_or("val-repl-unknown");

    let res = (|| -> fmt::Result {
        out.write_str("{\"attribution\":")?;
        write_source_backed_attribution_json(
            rec.attribution(),
            &ev.orig_val_id,
            &ev.orig_space_id,
            ev_id,
            &mut out,
        )?;
        out.write_str(",\"evidence\":")?;
        write_str(&mut out, ev_id)?;
        out.write_str(",\"final_survival\":")?;
        match rec.final_span() {
            Some(sp) => {
                out.write_str("{\"kind\":\"single-interval\",\"span\":")?;
                write_span(
                    &mut out,
                    &ev.accepted_val_id,
                    &ev.accepted_space_id,
                    sp.start(),
                    sp.end(),
                )?;
                out.write_char('}')?;
            }
            None => out.write_str("{\"kind\":\"no-single-interval\"}")?,
        }
        write!(out, ",\"id\":\"rep-{idx}\",\"impact\":")?;
        write_str(&mut out, repair_impact_str(rec.impact()))?;
        out.write_str(",\"pass_input\":")?;
        write_span(
            &mut out,
            pass_val_id,
            pass_space_id,
            u64::try_from(range.start).unwrap_or(u64::MAX),
            u64::try_from(range.end).unwrap_or(u64::MAX),
        )?;
        out.write_str(",\"replacement\":")?;
        write_str(&mut out, repl_id)?;
        out.write_str(",\"rule\":")?;
        write_str(&mut out, rec.rule().as_str())?;
        out.write_char('}')
    })();
    res.map(|()| out.into_string()).map_err(|_| ())
}

pub(crate) fn write_interpretation_json(
    interp: ParsedInterpretation,
    out: &mut FallibleString,
) -> fmt::Result {
    match interp {
        ParsedInterpretation::RawBytes { encoding } => {
            out.write_str("{\"encoding\":")?;
            write_str(out, encoding.as_str())?;
            out.write_str(",\"kind\":\"raw-bytes\"}")
        }
        ParsedInterpretation::NativeUtf16 => out.write_str("{\"kind\":\"native-utf16\"}"),
        ParsedInterpretation::DecodedText => out.write_str("{\"kind\":\"decoded-text\"}"),
    }
}

pub(crate) fn write_core_budget_json(
    cb: &ParsedCoreBudget,
    out: &mut FallibleString,
) -> fmt::Result {
    write!(
        out,
        "{{\"input_bytes\":\"{}\",\"optional_storage_bytes\":",
        cb.input_bytes
    )?;
    match cb.optional_storage_bytes {
        Some(v) => write!(out, "\"{v}\"")?,
        None => out.write_str("null")?,
    }
    out.write_str(",\"optional_work\":")?;
    match cb.optional_work {
        Some(v) => write!(out, "\"{v}\"")?,
        None => out.write_str("null")?,
    }
    write!(
        out,
        ",\"output_bytes\":\"{}\",\"work\":\"{}\",\"working_storage_bytes\":\"{}\"}}",
        cb.output_bytes, cb.work, cb.working_storage_bytes
    )
}

pub(crate) fn write_space_json(
    out: &mut FallibleString,
    id: &str,
    value: &str,
    unit: &str,
    encoding: Option<&str>,
    length: u64,
) -> fmt::Result {
    out.write_str("{\"extent\":{\"kind\":\"complete\",\"length\":")?;
    write!(out, "{length}}}")?;
    if let Some(enc) = encoding {
        out.write_str(",\"encoding\":")?;
        write_str(out, enc)?;
    }
    out.write_str(",\"id\":")?;
    write_str(out, id)?;
    out.write_str(",\"unit\":")?;
    write_str(out, unit)?;
    out.write_str(",\"value\":")?;
    write_str(out, value)?;
    out.write_char('}')
}

pub(crate) fn write_wasm_memory_available(ev_id: &str, out: &mut FallibleString) -> fmt::Result {
    #[cfg(target_arch = "wasm32")]
    {
        let pages = u64::try_from(core::arch::wasm32::memory_size(0)).unwrap_or(0);
        let bytes = pages.saturating_mul(65_536);
        out.write_str("{\"evidence\":")?;
        write_str(out, ev_id)?;
        write!(out, ",\"status\":\"available\",\"value\":\"{bytes}\"}}")
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ev_id;
        out.write_str("{\"reason\":\"native target (not wasm32)\",\"status\":\"not-applicable\"}")
    }
}

fn section_state_str(s: SectionState) -> (&'static str, Option<&'static str>) {
    match s {
        SectionState::Complete => ("complete", None),
        SectionState::Omitted => ("omitted", None),
        SectionState::Incomplete(ex) => ("incomplete", Some(exhaustion_str(ex))),
        _ => ("omitted", None),
    }
}

fn write_counts_opt(c: Option<&text_policy::Counts>, out: &mut FallibleString) -> fmt::Result {
    let Some(c) = c else {
        return out.write_str("null");
    };
    write!(
        out,
        "{{\"bytes\":{},\"graphemes\":{},\"scalars\":{},\"unicode_version\":",
        c.bytes, c.graphemes, c.scalars
    )?;
    write_str(out, c.unicode_version)?;
    write!(out, ",\"utf16_units\":{}}}", c.utf16_units)
}

pub(crate) fn write_report_metadata_json(
    ev: &RetainedEval,
    eval: &Evaluation<'static>,
    out: &mut FallibleString,
) -> fmt::Result {
    let report = eval.report();
    out.write_str("{\"counts\":{\"candidate\":")?;
    write_counts_opt(report.candidate_counts(), out)?;
    out.write_str(",\"input\":")?;
    write_counts_opt(report.input_counts(), out)?;
    out.write_str(",\"output\":")?;
    write_counts_opt(report.output_counts(), out)?;
    out.write_str("},\"counts_state\":")?;
    let (cs, cex) = section_state_str(report.counts_state());
    write_section_state_obj(cs, cex, out)?;

    out.write_str(",\"edit_map_state\":")?;
    let (es, eex) = section_state_str(report.edit_map_state());
    write_section_state_obj(es, eex, out)?;

    out.write_str(",\"findings\":[")?;
    for (idx, f) in report.findings().iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let matcher_name = match f.matcher() {
            PolicyMatcher::Rule(r) => r.as_str(),
            PolicyMatcher::Repertoire => "repertoire",
            _ => "unknown",
        };
        out.write_str("{\"attribution\":")?;
        write_backward_attribution_json(
            f.attribution(),
            &ev.orig_val_id,
            &ev.orig_space_id,
            "ev-eval-opt",
            out,
        )?;
        out.write_str(",\"kind\":")?;
        write_str(out, f.kind().name())?;
        out.write_str(",\"matcher\":")?;
        write_str(out, matcher_name)?;
        out.write_char('}')?;
    }
    out.write_str("],\"findings_state\":")?;
    let (fs, fex) = section_state_str(report.findings_state());
    write_section_state_obj(fs, fex, out)?;

    out.write_str(",\"limits\":[")?;
    for (idx, lim) in report.limits().iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"actual\":")?;
        match lim.actual() {
            Some(a) => write!(out, "{a}")?,
            None => out.write_str("null")?,
        }
        out.write_str(",\"fit_boundary\":")?;
        match lim.fit_boundary() {
            FitBoundary::FitsThrough(off) => {
                write!(out, "{{\"kind\":\"fits_through\",\"offset\":{off}}}")?
            }
            FitBoundary::NoFit => out.write_str("{\"kind\":\"no_fit\"}")?,
            _ => out.write_str("{\"kind\":\"unavailable\"}")?,
        }
        out.write_str(",\"max\":")?;
        match lim.max() {
            Some(m) => write!(out, "{m}")?,
            None => out.write_str("null")?,
        }
        out.write_str(",\"min\":")?;
        match lim.min() {
            Some(m) => write!(out, "{m}")?,
            None => out.write_str("null")?,
        }
        out.write_str(",\"unit\":")?;
        write_str(out, lim.unit().id())?;
        out.write_char('}')?;
    }
    out.write_str("],\"observations\":[")?;
    for (idx, obs) in report.observations().iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"attribution\":")?;
        write_backward_attribution_json(
            obs.attribution(),
            &ev.orig_val_id,
            &ev.orig_space_id,
            "ev-eval-opt",
            out,
        )?;
        out.write_str(",\"classes\":[")?;
        for (ci, cls) in obs.classes().iter().enumerate() {
            if ci > 0 {
                out.write_char(',')?;
            }
            write_str(out, cls.name())?;
        }
        out.write_str("],\"kind\":")?;
        write_str(out, obs.kind().name())?;
        out.write_str(",\"scalar\":")?;
        match obs.scalar() {
            Some(ch) => write!(out, "{}", u32::from(ch))?,
            None => out.write_str("null")?,
        }
        out.write_char('}')?;
    }
    out.write_str("],\"observations_state\":")?;
    let (os, oex) = section_state_str(report.observations_state());
    write_section_state_obj(os, oex, out)?;
    write!(
        out,
        ",\"omitted_findings\":{},\"omitted_observations\":{}}}",
        report.omitted_findings(),
        report.omitted_observations()
    )
}

fn write_section_state_obj(kind: &str, ex: Option<&str>, out: &mut FallibleString) -> fmt::Result {
    out.write_str("{\"kind\":")?;
    write_str(out, kind)?;
    if let Some(e) = ex {
        out.write_str(",\"exhaustion\":")?;
        write_str(out, e)?;
    }
    out.write_char('}')
}
