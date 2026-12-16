#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::mem::size_of;

use text_policy::{
    Affinity, Attribution, DecidingTarget, Edition, Evaluation, FitBoundary, Input, OperationError,
    Options, Outcome, Policy, PolicyFinding, PolicyMatcher, RefusalClass, RefusalReason,
    RepairImpact, RepairRecord, ReportOptions, SectionState, TextObservation,
};

use crate::json::JcsValue;
use crate::sha256::sha256_hex;

use crate::anatomy_bridge::{
    SpecimenPayload, analyze_anatomy, build_anatomy_page_json, write_anatomy_evidence_records,
    write_inspect_range_frame_json,
};
use crate::catalogue::{ProviderConfig, write_capabilities_json, write_provider_identity};
use crate::codec::{
    BufferResidency, ByteEncoding, FallibleString, MAX_FRAME_BYTES, MAX_PAGE_BYTES, MAX_PAGE_ITEMS,
    PageKind, ParsedAnalysisKey, ParsedBufferRef, ParsedCoreOptions, ParsedDebugBudget,
    ParsedInterpretation, ParsedPageRef, ParsedRequest, ParsedRunKey, ParsedSpan, ParsedSpecimen,
    PolicySource, RequestError, RequestOp, RetainedRunRef, RpcErrorCode, SpecimenKind, SpecimenRef,
    finalize_serialized_page_json, parse_request_envelope, serialize_error_response,
    write_buffer_ref, write_schema, write_span, write_specimen_json, write_str,
};
use crate::policy_bridge::{
    PolicyCompileOutcome, compile_policy_draft, compile_policy_string, write_compile_result_json,
};

const MAX_RETAINED_SPECIMENS: usize = 32;
const MAX_RETAINED_POLICIES: usize = 64;
const MAX_RETAINED_RUNS: usize = 32;
const MAX_TOTAL_SPECIMEN_BYTES: usize = 16 * 1024 * 1024;
/// Bytes all retained runs may hold together, as [`DemoEngine::retained_run_bytes`] counts them:
/// 128 MiB. That keeps two runs of the largest specimen with a repair at every other character,
/// the costliest measured at about 59 MB each, and many ordinary runs.
pub const MAX_RETAINED_RUN_BYTES: u64 = 128 << 20;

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

    /// Bytes this run holds, with its entry in the run map under `run_id`.
    fn held_bytes(&self, run_id: &str) -> u64 {
        let entry = 2 * size_of::<(String, (u64, u64, Self))>() + run_id.len();
        let run = match self {
            Self::Evaluate(e) => e.held_bytes(),
            Self::Anatomy(a) => a.held_bytes(),
        };
        u64::try_from(entry).unwrap_or(u64::MAX).saturating_add(run)
    }
}

/// Bytes a vector whose capacity the debugger cannot see may hold for `len` elements of `T`:
/// text-policy grows its vectors by doubling, from four.
fn grown_bytes<T>(len: usize) -> usize {
    len.max(4).saturating_mul(2).saturating_mul(size_of::<T>())
}

fn attribution_heap_bytes(attribution: &Attribution) -> usize {
    match attribution {
        Attribution::Disjoint(set) => grown_bytes::<text_policy::Span>(set.spans().len()),
        _ => 0,
    }
}

impl RetainedEval {
    /// Bytes this run holds: its own fields, the specimen copy and the owned evaluation, counted
    /// from lengths and never below what it holds.
    pub(crate) fn held_bytes(&self) -> u64 {
        let strings = [
            &self.run_id,
            &self.worker_epoch,
            &self.specimen_id,
            &self.specimen_rev,
            &self.snapshot_id,
            &self.orig_val_id,
            &self.orig_space_id,
            &self.accepted_val_id,
            &self.accepted_space_id,
            &self.candidate_val_id,
            &self.edition_id,
        ]
        .iter()
        .map(|s| s.capacity())
        .sum::<usize>();
        let payload = match &self.orig_payload {
            SpecimenPayload::Bytes(b) => b.capacity(),
            SpecimenPayload::Utf16Units(u) => u.capacity().saturating_mul(2),
        };
        let replacements = self.replacements.capacity() * size_of::<(String, String)>()
            + self
                .replacements
                .iter()
                .map(|(id, text)| id.capacity() + text.capacity())
                .sum::<usize>();
        let outcome = match self.eval.outcome() {
            Outcome::Pass(accepted) => {
                let records = accepted.ledger().records();
                accepted.as_str().len().saturating_mul(2)
                    + grown_bytes::<RepairRecord>(records.len())
                    + records
                        .iter()
                        .map(|r| r.replacement().len() + attribution_heap_bytes(r.attribution()))
                        .sum::<usize>()
            }
            Outcome::Refuse(refused) => {
                refused
                    .diagnostic_candidate()
                    .map_or(0, |c| c.len().saturating_mul(2))
                    + attribution_heap_bytes(refused.attribution())
            }
        };
        let report = self.eval.report();
        let findings = grown_bytes::<PolicyFinding>(report.findings().len())
            + report
                .findings()
                .iter()
                .map(|f| attribution_heap_bytes(f.attribution()))
                .sum::<usize>();
        let observations = grown_bytes::<TextObservation>(report.observations().len())
            + report
                .observations()
                .iter()
                .map(|o| attribution_heap_bytes(o.attribution()))
                .sum::<usize>();
        let total = size_of::<Self>()
            + strings
            + payload
            + replacements
            + outcome
            + findings
            + observations;
        u64::try_from(total).unwrap_or(u64::MAX)
    }
}

pub struct DemoEngine {
    provider: ProviderConfig,
    specimens: BTreeMap<(String, String), RetainedSpecimen>,
    /// Compiled policies by pinned string.
    policies: BTreeMap<String, Policy>,
    /// Retained runs by ID: the sequence number of their last use, the bytes they hold and the
    /// run.
    runs: BTreeMap<String, (u64, u64, RetainedRun)>,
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
            "{\"buffers\":[],\"evidence_records\":[],\"error\":{\"code\":\"internal-error\",\"message\":\"error serialization failed\"},\"op\":\"capabilities\",\"request\":\"unknown-invalid-request\",\"schema\":{\"family\":\"text-policy-debugger\",\"major\":0,\"minor\":1,\"required_extensions\":[]},\"status\":\"error\",\"worker_epoch\":\"0\"}".to_owned()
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
            RequestOp::CompilePolicy(source) => self.op_compile_policy(req, source),
            RequestOp::Evaluate { key } => self.op_evaluate(req, key),
            RequestOp::InspectRange {
                key,
                edition,
                range,
                query,
                lenses,
                budget,
            } => self.op_inspect_range(req, key, edition, range, query, lenses, budget),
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

    /// Bytes all retained runs hold: each run's own fields, its specimen copy and its owned
    /// result, counted from lengths and never below what it holds.
    pub fn retained_run_bytes(&self) -> u64 {
        self.runs
            .values()
            .fold(0u64, |sum, (_, bytes, _)| sum.saturating_add(*bytes))
    }

    /// The oldest retained run of the kind `anatomy` names, or of either kind when `anatomy` is
    /// `None`.
    fn oldest_run(&self, anatomy: Option<bool>) -> Option<String> {
        self.runs
            .iter()
            .filter(|(_, (_, _, entry))| {
                anatomy.is_none_or(|a| matches!(entry, RetainedRun::Anatomy(_)) == a)
            })
            .min_by_key(|(_, (seq, _, _))| *seq)
            .map(|(k, _)| k.clone())
    }

    /// Retain `run` under `run_id`, replacing a run with that ID. Past the count ceiling of its
    /// kind, or the byte ceiling of all runs, the oldest runs of its kind go first, then the
    /// oldest of the other kind. `Err` with the bytes the run holds when it alone exceeds the
    /// byte ceiling; it is then not retained.
    fn insert_run(&mut self, run_id: String, run: RetainedRun) -> Result<(), u64> {
        let bytes = run.held_bytes(&run_id);
        if bytes > MAX_RETAINED_RUN_BYTES {
            return Err(bytes);
        }
        self.runs.remove(&run_id);
        let is_anatomy = matches!(run, RetainedRun::Anatomy(_));
        while self
            .runs
            .values()
            .filter(|(_, _, entry)| matches!(entry, RetainedRun::Anatomy(_)) == is_anatomy)
            .count()
            >= MAX_RETAINED_RUNS
        {
            let Some(k) = self.oldest_run(Some(is_anatomy)) else {
                break;
            };
            self.runs.remove(&k);
        }
        while self.retained_run_bytes().saturating_add(bytes) > MAX_RETAINED_RUN_BYTES {
            let Some(k) = self
                .oldest_run(Some(is_anatomy))
                .or_else(|| self.oldest_run(None))
            else {
                break;
            };
            self.runs.remove(&k);
        }
        let seq = self.alloc_seq();
        self.runs.insert(run_id, (seq, bytes, run));
        Ok(())
    }

    /// The error for a run that alone holds more than the retained-run byte ceiling.
    fn run_too_large(req: &ParsedRequest, bytes: u64) -> RequestError {
        RequestError::new(
            &req.request_id,
            &req.worker_epoch,
            req.op_name,
            RpcErrorCode::ResourceLimit,
            format!(
                "Not kept: this run holds {bytes} bytes, more than the debugger's {MAX_RETAINED_RUN_BYTES}-byte ceiling on retained runs."
            ),
        )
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

    fn insert_policy(&mut self, policy: Policy) {
        if !self.policies.contains_key(policy.as_str())
            && self.policies.len() >= MAX_RETAINED_POLICIES
            && let Some(first_key) = self.policies.keys().next().cloned()
        {
            self.policies.remove(&first_key);
        }
        self.policies.insert(policy.as_str().to_owned(), policy);
    }

    fn op_compile_policy(
        &mut self,
        req: &ParsedRequest,
        source: &PolicySource,
    ) -> Result<EngineReply, RequestError> {
        let outcome = match source {
            PolicySource::Draft(draft) => compile_policy_draft(draft),
            PolicySource::String(policy_string) => compile_policy_string(policy_string),
        };
        if let PolicyCompileOutcome::Compiled(ref policy) = outcome {
            self.insert_policy((**policy).clone());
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

    /// The policy a run names by its pinned string, which only a pinned string spells.
    fn resolve_policy_for_run(
        &mut self,
        req: &ParsedRequest,
        pinned: &str,
    ) -> Result<Policy, RequestError> {
        if let Some(policy) = self.policies.get(pinned) {
            return Ok(policy.clone());
        }
        let policy = Policy::parse(pinned).map_err(|err| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                format!("key.policy is not a pinned tp1: string: {err}"),
            )
        })?;
        self.insert_policy(policy.clone());
        Ok(policy)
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

        let policy = self.resolve_policy_for_run(req, &key.policy)?;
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
        self.execute_evaluation(
            req,
            key,
            &specimen,
            &policy,
            options_from_core(key.core_options),
            &report_options,
            report_flags,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_evaluation(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedRunKey,
        specimen: &RetainedSpecimen,
        policy: &Policy,
        options: Options,
        report_options: &ReportOptions,
        report_flags: ReportFlags,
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

        let eval_owned = policy
            .evaluate_with_options(input, options, report_options)
            .and_then(Evaluation::try_into_owned)
            .map_err(|err| operation_error(req, err))?;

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
            edition_id: policy.edition().id().to_owned(),
            eval: eval_owned,
            replacements,
        };

        let mut out_buffers: Vec<OutboundBuffer> = Vec::new();
        let mut env_buf_refs: Vec<ParsedBufferRef> = Vec::new();

        let mut frame_buf = FallibleString::new();
        let frame_res = self.serialize_eval_frame(
            key,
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

        self.insert_run(run_id, RetainedRun::Evaluate(Box::new(retained)))
            .map_err(|bytes| Self::run_too_large(req, bytes))?;

        let mut out = FallibleString::new();
        let env_res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &env_buf_refs, "", &mut out)?;
            out.write_str("{\"frame\":")?;
            out.write_str(frame_buf.as_str())?;
            out.write_str(",\"op\":")?;
            write_str(&mut out, req.op_name)?;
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
            Outcome::Refuse(_) => None,
        };

        let domain_scan = match eval.outcome() {
            Outcome::Pass(_) => "complete",
            Outcome::Refuse(_) => "partial",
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
            Outcome::Pass(_) => None,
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
                        out.write_str("{\"reason\":\"the refusal came before a candidate was built, or the candidate is longer than the output cap\",\"status\":\"not-applicable\"}")?;
                    }
                    out.write_str(",\"kind\":\"refuse\",\"refusal\":{\"attribution\":")?;
                    write_backward_attribution_json(
                        refused.attribution(),
                        &ev.orig_val_id,
                        &ev.orig_space_id,
                        ev_core_id,
                        out,
                    )?;
                    let cause_msg = refused.reason().describe(eval.edition()).to_string();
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
            }

            // Host + RunKey
            out.write_str(",\"host\":{\"kind\":\"finished\"},\"key\":{\"analysis_options\":")?;
            key.analysis.analysis_options.write_canonical(out)?;
            out.write_str(",\"core_options\":")?;
            write_core_options_json(key.core_options, out)?;
            out.write_str(",\"interpretation\":")?;
            write_interpretation_json(key.analysis.interpretation, out)?;
            out.write_str(",\"policy\":")?;
            write_str(out, &key.policy)?;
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

            out.write_str("},\"retired_worker_pages\":[],\"retained_host_bytes\":\"0\"}]")?;

            // Evidence records
            let report = eval.report();
            // The engine's section state decides completeness: a section is partial when it
            // was truncated at its cap, or when it was requested but omitted.
            let section_partial = |requested: bool, state: SectionState| match state {
                SectionState::Complete => false,
                SectionState::Omitted => requested,
                _ => true,
            };
            let any_section_partial = section_partial(report_flags.counts, report.counts_state())
                || section_partial(report_flags.findings, report.findings_state())
                || section_partial(report_flags.observations, report.observations_state());
            let (opt_claim_support, opt_domain_scan) = if any_section_partial {
                ("partial", "partial")
            } else {
                ("established", domain_scan)
            };

            out.write_str(",\"evidence_records\":[")?;
            write_eval_core_evidence_record(ev, &ev.edition_id, &self.provider.id, out)?;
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
            out.write_str("}")?;

            out.write_str(
                ",\"normalization\":{\"reason\":\"not-requested\",\"status\":\"not-requested\"}",
            )?;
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

            out.write_str("],\"specimens\":[],\"stages\":{\"reason\":\"not-requested\",\"status\":\"not-requested\"}")?;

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
        edition: &str,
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

        // The range is explained with the data of the edition the caller names: the edition of
        // the result beside it.
        let edition = Edition::from_id(edition).ok_or_else(|| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::UnsupportedCapability,
                format!("edition {edition} is not installed in this build"),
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
            range,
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

        self.insert_run(key.run.clone(), RetainedRun::Anatomy(Box::new(anat)))
            .map_err(|bytes| Self::run_too_large(req, bytes))?;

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
        if let Some((seq, _, entry)) = self.runs.get_mut(&run_ref.run) {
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
        let Some((_, _, entry)) = self.runs.get(&run_ref.run) else {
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
        if let Some((seq, _, entry)) = self.runs.get_mut(&run_ref.run) {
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
        let Some((_, _, entry)) = self.runs.get(&run_ref.run) else {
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
    let domain_scan = match ev.eval.outcome() {
        Outcome::Pass(_) => "complete",
        Outcome::Refuse(_) => "partial",
    };
    out.write_str(
        "{\"assumptions\":[],\"basis\":\"engine-result\",\"claim_support\":\"established\"",
    )?;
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

pub(crate) const fn options_from_core(core: ParsedCoreOptions) -> Options {
    Options::for_max_input(core.input_bytes)
        .with_output_bytes(core.output_bytes)
        .with_storage_bytes(core.storage_bytes)
}

/// The error for an evaluation that gave no result, naming the cap it needed more than.
fn operation_error(req: &ParsedRequest, err: OperationError) -> RequestError {
    let (code, message) = match err {
        OperationError::InputTooLarge { limit } => (
            RpcErrorCode::ResourceLimit,
            format!("Not checked: this text is longer than the {limit}-byte input cap."),
        ),
        OperationError::Capacity { resource, limit } => (
            RpcErrorCode::ResourceLimit,
            format!(
                "Not checked: this text needs more {resource} than the {limit}-byte {resource} cap."
            ),
        ),
        OperationError::AllocationFailed => (
            RpcErrorCode::ResourceLimit,
            "Not checked: memory ran out while checking this text.".to_owned(),
        ),
        _ => (RpcErrorCode::InternalError, format!("Not checked: {err}.")),
    };
    RequestError::new(
        &req.request_id,
        &req.worker_epoch,
        req.op_name,
        code,
        message,
    )
}

#[derive(Clone, Copy)]
pub(crate) struct ReportFlags {
    pub(crate) counts: bool,
    pub(crate) findings: bool,
    pub(crate) observations: bool,
    pub(crate) refused_candidate: bool,
}

impl Default for ReportFlags {
    fn default() -> Self {
        Self {
            counts: true,
            findings: true,
            observations: false,
            refused_candidate: false,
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
            "exclude_plain_whitespace" => {
                let JcsValue::Bool(b) = v else {
                    return Err(
                        "report_options.exclude_plain_whitespace must be boolean".to_owned()
                    );
                };
                opts = opts.exclude_plain_ascii_whitespace(*b);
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

pub(crate) fn write_core_options_json(
    core: ParsedCoreOptions,
    out: &mut FallibleString,
) -> fmt::Result {
    write!(
        out,
        "{{\"input_bytes\":\"{}\",\"output_bytes\":\"{}\",\"storage_bytes\":\"{}\"}}",
        core.input_bytes, core.output_bytes, core.storage_bytes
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
    write_section_state(report.counts_state(), out)?;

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
        write_str(out, &f.kind().label(eval.edition()))?;
        out.write_str(",\"matcher\":")?;
        write_str(out, matcher_name)?;
        out.write_char('}')?;
    }
    out.write_str("],\"findings_state\":")?;
    write_section_state(report.findings_state(), out)?;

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
        write_str(out, &obs.kind().label(eval.edition()))?;
        out.write_str(",\"scalar\":")?;
        match obs.scalar() {
            Some(ch) => write!(out, "{}", u32::from(ch))?,
            None => out.write_str("null")?,
        }
        out.write_char('}')?;
    }
    out.write_str("],\"observations_state\":")?;
    write_section_state(report.observations_state(), out)?;
    write!(
        out,
        ",\"omitted_findings\":{},\"omitted_observations\":{}}}",
        report.omitted_findings(),
        report.omitted_observations()
    )
}

/// Writes the engine's state for a report section: `complete`, `truncated` (cut at the report
/// options' cap, with the rest counted) or `omitted`.
fn write_section_state(state: SectionState, out: &mut FallibleString) -> fmt::Result {
    out.write_str("{\"kind\":")?;
    write_str(out, state.id())?;
    out.write_char('}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anatomy_bridge::{CompactAnatomyToken, RetainedAnatomy};

    #[test]
    fn a_run_larger_than_the_byte_ceiling_is_not_retained() {
        let ceiling = usize::try_from(MAX_RETAINED_RUN_BYTES).unwrap_or(usize::MAX);
        let anat = RetainedAnatomy {
            edition: Edition::U18_0_2026,
            run_id: "big".to_owned(),
            worker_epoch: "1".to_owned(),
            specimen_id: "s".to_owned(),
            specimen_rev: "1".to_owned(),
            snapshot_id: "snap".to_owned(),
            orig_val_id: "val".to_owned(),
            orig_space_id: "space".to_owned(),
            orig_unit: "byte",
            orig_encoding: Some("utf-8"),
            orig_length: 0,
            grapheme_space_id: "graphemes".to_owned(),
            tokens: Vec::with_capacity(ceiling / size_of::<CompactAnatomyToken>() + 1),
            graphemes: Vec::new(),
            decode_complete: true,
            grapheme_complete: true,
            nfc_complete: true,
            valid_prefix_end: 0,
            stop_reason: None,
            retained_bytes: 0,
        };
        let mut engine = DemoEngine::new();
        let held = engine.insert_run("big".to_owned(), RetainedRun::Anatomy(Box::new(anat)));
        assert!(held.is_err_and(|bytes| bytes > MAX_RETAINED_RUN_BYTES));
        assert_eq!(engine.retained_run_bytes(), 0);
    }
}
