#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::mem::size_of;

use text_policy::describe::DescribeError;
use text_policy::inspection::review::{self, Medium, ReviewRequest};
use text_policy::inspection::{
    DetailRequest, FeatureSelection, Inspection, InspectionOutcome, InspectionRequest, inspect,
};
use text_policy::transform::{self, Suggestion};
use text_policy::{
    Accepted, Admission, Checks, Edition, Input, OperationError, Options, Policy, Refused,
};

use crate::json::JcsValue;
use crate::records::{self, Style};

use crate::anatomy_bridge::{
    SpecimenPayload, analyze_anatomy, build_anatomy_page_json, write_inspect_range_frame_json,
};
use crate::catalogue::{ProviderConfig, write_capabilities_json};
use crate::clean_bridge::{CleanRequest, clean_reply};
use crate::codec::{
    ByteEncoding, FallibleString, MAX_FRAME_BYTES, MAX_PAGE_BYTES, MAX_PAGE_ITEMS,
    ParsedAnalysisKey, ParsedCoreOptions, ParsedDebugBudget, ParsedInterpretation, ParsedRequest,
    ParsedRunKey, ParsedSpan, ParsedSpecimen, PolicySource, RequestError, RequestOp, RpcErrorCode,
    SpecimenKind, page_json, parse_request_envelope, serialize_error_response, write_buffer_ref,
    write_page_reference, write_schema, write_span, write_str,
};
use crate::policy_bridge::{
    PolicyCompileOutcome, compile_policy_draft, compile_policy_string, write_compile_result_json,
};

const MAX_RETAINED_SPECIMENS: usize = 32;
const MAX_RETAINED_POLICIES: usize = 64;
const MAX_RETAINED_RUNS: usize = 32;
const MAX_TOTAL_SPECIMEN_BYTES: usize = 16 * 1024 * 1024;
/// Bytes all retained runs may hold together, as [`DemoEngine::retained_run_bytes`] counts them:
/// 128 MiB. That keeps seven runs of the costliest largest specimen measured, a CRLF line ending
/// every three bytes, at 17.1 MB each, and many ordinary runs.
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
    seq: u64,
}

#[derive(Clone)]
pub(crate) struct RetainedEval {
    pub(crate) run_id: String,
    pub(crate) worker_epoch: String,
    pub(crate) specimen_id: String,
    pub(crate) specimen_rev: String,
    pub(crate) orig_val_id: String,
    pub(crate) orig_space_id: String,
    pub(crate) orig_payload: SpecimenPayload,
    pub(crate) accepted_val_id: String,
    pub(crate) accepted_space_id: String,
    pub(crate) edition: Edition,
    pub(crate) admission: Admission<'static>,
}

/// A retained evaluation run, kept so a later `read-value` can read its accepted text.
type RetainedRun = Box<RetainedEval>;

impl RetainedEval {
    /// Bytes this run holds, with its entry in the run map under a key of `key_capacity` bytes.
    /// The map allocates B-tree nodes of up to 11 entries whole, so a lone entry can cost a whole
    /// node; counting one per entry bounds the map from above.
    fn held_bytes_in_map(&self, key_capacity: usize) -> u64 {
        let node = 11 * size_of::<(String, (u64, u64, RetainedRun))>() + 2 * size_of::<usize>();
        let entry = node.saturating_add(key_capacity);
        u64::try_from(entry)
            .unwrap_or(u64::MAX)
            .saturating_add(self.held_bytes())
    }

    /// Bytes this run holds: its own fields, the specimen copy, and what the admission result
    /// holds on the heap, the accepted text and its repair ledger or the refusal's violations.
    pub(crate) fn held_bytes(&self) -> u64 {
        let strings = [
            &self.run_id,
            &self.worker_epoch,
            &self.specimen_id,
            &self.specimen_rev,
            &self.orig_val_id,
            &self.orig_space_id,
            &self.accepted_val_id,
            &self.accepted_space_id,
        ]
        .iter()
        .map(|s| s.capacity())
        .sum::<usize>();
        let payload = match &self.orig_payload {
            SpecimenPayload::Bytes(b) => b.capacity(),
            SpecimenPayload::Utf16Units(u) => u.capacity().saturating_mul(2),
        };
        let result = self.admission.retained_heap_bytes();
        let total = size_of::<Self>()
            .saturating_add(strings)
            .saturating_add(payload)
            .saturating_add(result);
        u64::try_from(total).unwrap_or(u64::MAX)
    }

    /// The accepted text and its repairs; `None` when the policy refused the text.
    pub(crate) const fn accepted(&self) -> Option<&Accepted<'static>> {
        match &self.admission {
            Admission::Pass(accepted) => Some(accepted),
            Admission::Refuse(_) => None,
        }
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

    /// Process a Protocol 0.5 JSON request with an optional binary payload (for `register-specimen`).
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
            "{\"error\":{\"code\":\"internal-error\",\"message\":\"error serialization failed\"},\"op\":\"capabilities\",\"request\":\"unknown-invalid-request\",\"schema\":{\"family\":\"text-policy-debugger\",\"major\":0,\"minor\":5},\"status\":\"error\",\"worker_epoch\":\"0\"}".to_owned()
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
            RequestOp::CompilePolicy(source) => self.op_compile_policy(req, source),
            RequestOp::Evaluate { key } => self.op_evaluate(req, key),
            RequestOp::InspectRange {
                key,
                resume_malformed,
                edition,
                range,
                budget,
            } => self.op_inspect_range(req, key, *resume_malformed, edition, range, budget),
            RequestOp::ReadValue {
                run,
                value,
                range,
                budget,
            } => self.op_read_value(req, run, value, range, budget),
            RequestOp::Review {
                key,
                edition,
                medium,
                core_options,
                shown,
            } => self.op_review(req, key, edition, *medium, *core_options, *shown),
            RequestOp::Clean {
                key,
                policy,
                recipe,
                core_options,
                shown,
            } => self.op_clean(req, key, policy, recipe, *core_options, *shown),
        }
    }

    fn op_capabilities(&self, req: &ParsedRequest) -> Result<EngineReply, RequestError> {
        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &mut out)?;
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

    /// Bytes all retained runs hold: each run's own fields, its specimen copy, the heap bytes of its
    /// result, and a whole map node for its entry, so never below what they hold.
    pub fn retained_run_bytes(&self) -> u64 {
        self.runs
            .values()
            .fold(0u64, |sum, (_, bytes, _)| sum.saturating_add(*bytes))
    }

    /// The least recently used retained run.
    fn oldest_run(&self) -> Option<String> {
        self.runs
            .iter()
            .min_by_key(|(_, (seq, _, _))| *seq)
            .map(|(k, _)| k.clone())
    }

    /// Retain `run` under `run_id`, replacing a run with that ID. Past the count ceiling or the
    /// byte ceiling of all runs, the least recently used runs go first, so retention stays bounded
    /// without the page releasing anything. `Err` with the bytes the run holds when it alone
    /// exceeds the byte ceiling; it is then not retained.
    fn insert_run(&mut self, run_id: String, run: RetainedRun) -> Result<(), u64> {
        let bytes = run.held_bytes_in_map(run_id.capacity());
        if bytes > MAX_RETAINED_RUN_BYTES {
            return Err(bytes);
        }
        self.runs.remove(&run_id);
        while self.runs.len() >= MAX_RETAINED_RUNS
            || self.retained_run_bytes().saturating_add(bytes) > MAX_RETAINED_RUN_BYTES
        {
            let Some(k) = self.oldest_run() else {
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
        let raw_bytes: &[u8] = binary_payload.unwrap_or(&[]);
        let byte_length = match spec.kind {
            SpecimenKind::Bytes => spec.length,
            SpecimenKind::Utf16Units => spec.length.saturating_mul(2),
        };
        if raw_bytes.len() != byte_length {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidRequest,
                format!(
                    "binary payload length {} does not match the specimen's {byte_length} bytes",
                    raw_bytes.len()
                ),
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
                || existing.payload.len() != spec.length
                || !existing.payload.has_raw_bytes(raw_bytes)
            {
                return Err(RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::InvalidRequest,
                    format!(
                        "specimen {}@{} already registered with different kind, length, or content (specimen-conflict)",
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
                seq,
            };
            self.specimens.insert(key, retained);
        }

        // The reply names the specimen, which the client checks against the request.
        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &mut out)?;
            out.write_str("{\"op\":\"register-specimen\",\"specimen\":{\"id\":")?;
            write_str(&mut out, &spec.id)?;
            out.write_str(",\"revision\":")?;
            write_str(&mut out, &spec.revision)?;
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
                "allocation failed serializing register-specimen response",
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
            write_ok_envelope_prefix(req, &mut out)?;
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
        let detail = parse_report_options(&key.report_options).map_err(|msg| {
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
            &options_from_core(key.core_options),
            detail,
        )
    }

    /// Admit the specimen under `policy` and inspect its characters, retain the run and answer
    /// with its frame.
    fn execute_evaluation(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedRunKey,
        specimen: &RetainedSpecimen,
        policy: &Policy,
        options: &Options,
        detail: DetailRequest,
    ) -> Result<EngineReply, RequestError> {
        let mut temp_utf8 = String::new();
        let input = specimen_input(
            req,
            &specimen.payload,
            key.analysis.interpretation,
            &mut temp_utf8,
        )?;

        let admission = policy
            .admit(input, options)
            .and_then(Admission::try_into_owned)
            .map_err(|err| operation_error(req, err, input))?;
        // A refusal's findings in the library's words, which quote the input it read.
        let mut described = FallibleString::new();
        if let Admission::Refuse(refused) = &admission {
            let style = Style {
                edition: policy.edition(),
                ascii: false,
            };
            write_described(&mut described, style, refused, input).map_err(|_| {
                RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::ResourceLimit,
                    "allocation failed describing the refusal",
                )
            })?;
        }
        // The characters the page marks: what the original contains under the policy's edition,
        // whatever the policy decides. Counting properties runs no rule's matcher.
        // The debugger is built with the anatomy tables every inspection needs.
        let request = InspectionRequest::new(policy.edition())
            .map_err(|_| operation_error(req, OperationError::Internal, input))?
            .features(FeatureSelection::PROPERTIES)
            .detail(detail);
        let inspection = match inspect(input, &request, options) {
            Ok(InspectionOutcome::Complete(inspection)) => Some(inspection),
            Ok(InspectionOutcome::InvalidEncoding(..)) => None,
            Err(err) => return Err(operation_error(req, err, input)),
        };

        let run_id = key.analysis.run.clone();
        let retained = RetainedEval {
            run_id: run_id.clone(),
            worker_epoch: req.worker_epoch.clone(),
            specimen_id: specimen.id.clone(),
            specimen_rev: specimen.revision.clone(),
            orig_val_id: format!("val-{run_id}-orig"),
            orig_space_id: format!("space-{run_id}-orig"),
            orig_payload: specimen.payload.clone(),
            accepted_val_id: format!("val-{run_id}-accepted"),
            accepted_space_id: format!("space-{run_id}-accepted"),
            edition: policy.edition(),
            admission,
        };

        // What a refusal suggests doing, decided by the library for every client; a malformed
        // input, which no cleaning reads, suggests nothing.
        let suggestion = match &retained.admission {
            Admission::Refuse(refused) => {
                transform::suggest_cleaning(policy, input, refused, None, options).ok()
            }
            Admission::Pass(_) => None,
        };
        // What a refusal left unchecked, which only the policy that refused can say.
        let checks_not_run = match &retained.admission {
            Admission::Refuse(refused) => refused.checks_not_run(policy),
            Admission::Pass(_) => Checks::default(),
        };
        let mut out_buffers: Vec<OutboundBuffer> = Vec::new();
        let mut frame_buf = FallibleString::new();
        let frame_res = write_eval_frame(
            key,
            &retained,
            described.as_str(),
            checks_not_run,
            suggestion.as_ref(),
            inspection.as_ref(),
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

        self.insert_run(run_id, Box::new(retained))
            .map_err(|bytes| Self::run_too_large(req, bytes))?;

        let mut out = FallibleString::new();
        let env_res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &mut out)?;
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

    /// What in a registered specimen deserves attention, under `review@1`: the review's JSON, in
    /// the input's units, for every verdict, including a review that could not finish. Nothing
    /// is retained.
    fn op_review(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedAnalysisKey,
        edition: &str,
        medium: Medium,
        core_options: ParsedCoreOptions,
        shown: usize,
    ) -> Result<EngineReply, RequestError> {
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
        let mut temp_utf8 = String::new();
        let input = specimen_input(req, &specimen.payload, key.interpretation, &mut temp_utf8)?;
        // The debugger is built with every table and matcher a review needs.
        let request = ReviewRequest::new(edition, medium)
            .map_err(|_| operation_error(req, OperationError::Internal, input))?
            .shown(shown);
        let result = review::review(input, &request, &options_from_core(core_options));

        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &mut out)?;
            // What was reviewed, which the client checks against what it asked for.
            out.write_str("{\"key\":{\"interpretation\":")?;
            write_interpretation_json(key.interpretation, &mut out)?;
            out.write_str(",\"run\":")?;
            write_str(&mut out, &key.run)?;
            out.write_str(",\"specimen\":{\"id\":")?;
            write_str(&mut out, &key.specimen.id)?;
            out.write_str(",\"revision\":")?;
            write_str(&mut out, &key.specimen.revision)?;
            out.write_str("}},\"op\":\"review\",\"review\":")?;
            review::write_json(&mut out, &request, &result, false)?;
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
                "allocation failed serializing review response",
            )
        })
    }

    /// A recipe over a registered specimen, then admission of the whole proposed text under the
    /// pinned policy: the accepted or proposed text, its changes and, for a refusal, why. Nothing
    /// is retained.
    fn op_clean(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedAnalysisKey,
        policy: &str,
        recipe: &str,
        core_options: ParsedCoreOptions,
        shown: usize,
    ) -> Result<EngineReply, RequestError> {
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
        let policy = self.resolve_policy_for_run(req, policy)?;
        let mut temp_utf8 = String::new();
        let input = specimen_input(req, &specimen.payload, key.interpretation, &mut temp_utf8)?;
        let options = options_from_core(core_options);
        let clean = CleanRequest {
            key,
            policy: &policy,
            recipe,
            options: &options,
            shown,
        };
        clean_reply(req, &clean, input)
    }

    /// The anatomy of a range of a registered specimen. Nothing is retained: the frame carries
    /// all of it the request's budget allows.
    fn op_inspect_range(
        &mut self,
        req: &ParsedRequest,
        key: &ParsedAnalysisKey,
        resume_malformed: bool,
        edition: &str,
        range: &ParsedSpan,
        budget: &ParsedDebugBudget,
    ) -> Result<EngineReply, RequestError> {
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

        let anat = analyze_anatomy(
            &specimen.payload,
            key,
            resume_malformed,
            range,
            budget,
            edition,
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

        let page = build_anatomy_page_json(&anat, range, budget).map_err(|(_, msg)| {
            RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                msg,
            )
        })?;

        let mut frame_buf = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &mut frame_buf)?;
            frame_buf.write_str("{\"frame\":")?;
            write_inspect_range_frame_json(&anat, range, &page, &mut frame_buf)?;
            frame_buf.write_str(",\"op\":\"inspect-range\"}}")
        })();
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
        run_id: &str,
        value_id: &str,
        range: &ParsedSpan,
        budget: &ParsedDebugBudget,
    ) -> Result<EngineReply, RequestError> {
        let next_seq = self.alloc_seq();
        if let Some((seq, _, entry)) = self.runs.get_mut(run_id) {
            if entry.worker_epoch != req.worker_epoch {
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
        let Some((_, _, ev)) = self.runs.get(run_id) else {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ReleasedRun,
                format!("run {run_id} is not retained"),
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
            && let Some(acc) = ev.accepted()
        {
            let b = acc.as_str().as_bytes();
            (b, "utf8", ev.accepted_space_id.clone(), b.len())
        } else {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::InvalidValue,
                format!("unknown value {value_id} in run {run_id}"),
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
        let buf_id = format!("buf-{}-val-{value_id}-{start}", ev.run_id);
        let total_chunks = if chunk_end >= end {
            1usize
        } else {
            1usize.saturating_add(end.saturating_sub(chunk_end).div_ceil(max_units_by_bytes))
        };

        let mut items_buf = FallibleString::new();
        let items_res = (|| -> fmt::Result {
            items_buf.write_str("{\"buffer\":")?;
            write_buffer_ref(&mut items_buf, &buf_id, chunk_vec.len())?;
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
        let ref_res = write_page_reference(
            &mut ref_buf,
            &ev.run_id,
            &ev.specimen_id,
            &ev.specimen_rev,
            &format!("{{\"status\":\"available\",\"value\":\"{total_chunks}\"}}"),
        );
        if ref_res.is_err() {
            return Err(RequestError::new(
                &req.request_id,
                &req.worker_epoch,
                req.op_name,
                RpcErrorCode::ResourceLimit,
                "allocation failed serializing value page reference",
            ));
        }

        let page_json = page_json(items_buf.as_str(), ref_buf.as_str(), max_page_bytes).map_err(
            |(_, msg)| {
                RequestError::new(
                    &req.request_id,
                    &req.worker_epoch,
                    req.op_name,
                    RpcErrorCode::ResourceLimit,
                    msg,
                )
            },
        )?;

        let mut out = FallibleString::new();
        let res = (|| -> fmt::Result {
            write_ok_envelope_prefix(req, &mut out)?;
            out.write_str("{\"op\":\"read-value\",\"page\":{\"status\":\"available\",\"value\":")?;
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
}

// ============================================================================
// Helpers
// ============================================================================

/// The start of an `ok` reply, up to its `operation` member. Members follow in their order
/// after `operation`, so the JSON is canonical but for that member's place.
pub(crate) fn write_ok_envelope_prefix(
    req: &ParsedRequest,
    out: &mut FallibleString,
) -> fmt::Result {
    out.write_str("{\"request\":")?;
    write_str(out, &req.request_id)?;
    out.write_str(",\"schema\":")?;
    write_schema(out)?;
    out.write_str(",\"status\":\"ok\",\"worker_epoch\":")?;
    write_str(out, &req.worker_epoch)?;
    out.write_str(",\"operation\":")
}

/// The engine input for a specimen read under `interpretation`. Decoded text from UTF-16 is
/// converted into `temp_utf8`, which the input then borrows.
fn specimen_input<'a>(
    req: &ParsedRequest,
    payload: &'a SpecimenPayload,
    interpretation: ParsedInterpretation,
    temp_utf8: &'a mut String,
) -> Result<Input<'a>, RequestError> {
    let invalid = |code, message: &str| {
        RequestError::new(
            &req.request_id,
            &req.worker_epoch,
            req.op_name,
            code,
            message,
        )
    };
    Ok(match (payload, interpretation) {
        (SpecimenPayload::Bytes(b), ParsedInterpretation::RawBytes { encoding }) => {
            match encoding {
                ByteEncoding::Utf8 => Input::Utf8Bytes(b),
                ByteEncoding::Utf16Le => Input::Utf16LeBytes(b),
                ByteEncoding::Utf16Be => Input::Utf16BeBytes(b),
            }
        }
        (SpecimenPayload::Bytes(b), ParsedInterpretation::DecodedText) => {
            Input::Str(std::str::from_utf8(b).map_err(|_| {
                invalid(
                    RpcErrorCode::InvalidValue,
                    "decoded-text interpretation requires valid UTF-8 bytes",
                )
            })?)
        }
        (SpecimenPayload::Utf16Units(u), ParsedInterpretation::NativeUtf16) => Input::Utf16Units(u),
        (SpecimenPayload::Utf16Units(u), ParsedInterpretation::DecodedText) => {
            *temp_utf8 = String::from_utf16(u).map_err(|_| {
                invalid(
                    RpcErrorCode::InvalidValue,
                    "decoded-text interpretation requires valid UTF-16 without unpaired surrogates",
                )
            })?;
            Input::Str(temp_utf8)
        }
        _ => {
            return Err(invalid(
                RpcErrorCode::InvalidRequest,
                "interpretation kind does not match specimen storage kind",
            ));
        }
    })
}

pub(crate) const fn options_from_core(core: ParsedCoreOptions) -> Options {
    Options::for_max_input(core.input_bytes)
        .with_output_bytes(core.output_bytes)
        .with_storage_bytes(core.storage_bytes)
}

/// `["rules","limits",...]`: the checks a refusal left unrun, in the order admission runs them,
/// spelled as the findings record spells them.
pub(crate) fn write_checks_not_run(out: &mut FallibleString, checks: Checks) -> fmt::Result {
    out.write_char('[')?;
    for (i, check) in checks.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write_str(out, check.id())?;
    }
    out.write_char(']')
}

/// `[{"location":{...},"words":"..."},...]`: each finding of a refusal in the library's words
/// ([`text_policy::Finding::describe`]), such as "contains a word that mixes writing systems
/// (U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word) after 'Hi p'", keyed by its
/// location so the page can name what each violation found without words of its own. `input`
/// is the input the refusal read. A finding the words cannot place in `input` is left out.
pub(crate) fn write_described(
    out: &mut FallibleString,
    style: Style,
    refused: &Refused,
    input: Input<'_>,
) -> fmt::Result {
    out.write_char('[')?;
    let mut first = true;
    for finding in refused.findings(style.edition).iter() {
        let words = match finding.describe(style.edition, input) {
            Ok(words) => words,
            Err(DescribeError::NotTheInput) => continue,
            Err(_) => return Err(fmt::Error),
        };
        if !first {
            out.write_char(',')?;
        }
        first = false;
        out.write_str("{\"location\":")?;
        records::location(out, &finding.location())?;
        out.write_str(",\"words\":")?;
        records::string(out, &words, style.ascii)?;
        out.write_char('}')?;
    }
    out.write_char(']')
}

/// `n` with a comma between each group of three digits, as the page writes counts.
pub(crate) fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The error for an operation on `input` that gave no result, naming the cap it needed more
/// than. The input cap counts bytes; for text the page holds as UTF-16 units, two bytes each, it
/// is said in those units, as the page's own cap counts them.
pub(crate) fn operation_error(
    req: &ParsedRequest,
    err: OperationError,
    input: Input<'_>,
) -> RequestError {
    let (code, message) = match err {
        OperationError::InputTooLarge { limit, size } => {
            let (unit, per_unit) = match input {
                Input::Utf16Units(_) => ("UTF-16 units", 2),
                _ => ("bytes", 1),
            };
            let limit = grouped(limit / per_unit);
            (
                RpcErrorCode::ResourceLimit,
                match size {
                    Some(size) => format!(
                        "Not checked: this text is {} {unit} long; the debugger checks at most {limit}.",
                        grouped(size / per_unit)
                    ),
                    None => format!(
                        "Not checked: this text is longer than the debugger's limit of {limit} {unit}."
                    ),
                },
            )
        }
        OperationError::Capacity { resource, limit } => (
            RpcErrorCode::ResourceLimit,
            format!(
                "Not checked: this text needs more {resource} than the {}-byte {resource} cap.",
                grouped(limit)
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

/// The detail an evaluation keeps besides its result, from `report_options`: `characters`, how
/// many of the original's characters with an inspection class to list, and
/// `skip_plain_whitespace`, whether to leave U+0020 and U+000A out of that list. Both default to
/// none.
pub(crate) fn parse_report_options(val: &JcsValue) -> Result<DetailRequest, String> {
    let mut detail = DetailRequest::NONE;
    if matches!(val, JcsValue::Null) {
        return Ok(detail);
    }
    let Some(obj) = val.as_object() else {
        return Err("report_options must be an object".to_owned());
    };
    for (k, v) in obj.entries() {
        match k.as_str() {
            "characters" => {
                let Some(n) = v.as_u64() else {
                    return Err(
                        "report_options.characters must be a non-negative integer".to_owned()
                    );
                };
                detail = detail.characters(usize::try_from(n).unwrap_or(usize::MAX));
            }
            "skip_plain_whitespace" => {
                let JcsValue::Bool(b) = v else {
                    return Err("report_options.skip_plain_whitespace must be boolean".to_owned());
                };
                detail = detail.skip_plain_whitespace(*b);
            }
            other => {
                return Err(format!("unknown report_options field: {other}"));
            }
        }
    }
    Ok(detail)
}

/// The first page of a passed run's repairs, each in the shared repair record form, and how many
/// there are in all.
fn ledger_page_json(ev: &RetainedEval, accepted: &Accepted<'_>) -> Result<String, String> {
    let records = accepted.repairs();
    let style = Style {
        edition: ev.edition,
        ascii: false,
    };
    let items_budget = MAX_PAGE_BYTES.saturating_sub(1024);
    let mut items_json = FallibleString::new();
    for (count, rec) in records.iter().take(MAX_PAGE_ITEMS).enumerate() {
        let mut item = FallibleString::new();
        records::repair(&mut item, style, rec)
            .map_err(|_| "allocation failed serializing repair record".to_owned())?;
        let sep = usize::from(count > 0);
        if items_json
            .len()
            .saturating_add(sep)
            .saturating_add(item.len())
            > items_budget
        {
            break;
        }
        if (count > 0 && items_json.try_push_str(",").is_err())
            || items_json.try_push_str(item.as_str()).is_err()
        {
            return Err("allocation failed building ledger page".to_owned());
        }
    }
    let mut ref_buf = FallibleString::new();
    write_page_reference(
        &mut ref_buf,
        &ev.run_id,
        &ev.specimen_id,
        &ev.specimen_rev,
        &format!(
            "{{\"status\":\"available\",\"value\":\"{}\"}}",
            records.len()
        ),
    )
    .map_err(|_| "allocation failed building ledger page reference".to_owned())?;
    page_json(items_json.as_str(), ref_buf.as_str(), MAX_PAGE_BYTES).map_err(|(_, msg)| msg)
}

/// The frame of an evaluation: what it evaluated (`key`) and its result, the first page of a
/// pass's repairs, the original's characters from inspection (`metadata.inspection`, null when the
/// original is not valid in its encoding) and the values the run holds; the accepted value names
/// the buffer its text travels in when it fits one page. A pass's accepted text up
/// to one page travels with the reply in `out_buffers`; longer text is read by value. A refusal
/// lists `checks_not_run`, the checks of the policy it stopped before.
fn write_eval_frame(
    key: &ParsedRunKey,
    ev: &RetainedEval,
    described: &str,
    checks_not_run: Checks,
    suggestion: Option<&Suggestion>,
    inspection: Option<&Inspection>,
    out_buffers: &mut Vec<OutboundBuffer>,
    out: &mut FallibleString,
) -> Result<(), (RpcErrorCode, String)> {
    let orig_len = u64::try_from(ev.orig_payload.len()).unwrap_or(u64::MAX);
    let style = Style {
        edition: ev.edition,
        ascii: false,
    };

    let ledger_page_json = match ev.accepted() {
        Some(accepted) => {
            Some(ledger_page_json(ev, accepted).map_err(|msg| (RpcErrorCode::ResourceLimit, msg))?)
        }
        None => None,
    };

    let accepted_buf_ref = match ev.accepted() {
        Some(accepted) if accepted.as_str().len() <= MAX_PAGE_BYTES => {
            let bytes = accepted.as_str().as_bytes();
            let mut owned = Vec::new();
            owned.try_reserve_exact(bytes.len()).map_err(|_| {
                (
                    RpcErrorCode::ResourceLimit,
                    "allocation failed copying the accepted text".to_owned(),
                )
            })?;
            owned.extend_from_slice(bytes);
            let id = format!("buf-{}-accepted", ev.run_id);
            let byte_length = owned.len();
            out_buffers.push(OutboundBuffer {
                id: id.clone(),
                bytes: owned,
            });
            Some((id, byte_length))
        }
        _ => None,
    };

    let fmt_res = (|| -> fmt::Result {
        out.write_str("{\"evaluations\":[{\"core\":{\"status\":\"available\",\"value\":")?;
        match &ev.admission {
            Admission::Pass(accepted) => {
                out.write_str("{\"accepted\":")?;
                write_str(out, &ev.accepted_val_id)?;
                out.write_str(",\"counts\":")?;
                records::counts(out, accepted.counts())?;
                out.write_str(",\"ingress\":")?;
                records::ingress(out, accepted.ingress())?;
                out.write_str(",\"kind\":\"pass\"}")?;
            }
            Admission::Refuse(refused) => {
                out.write_str("{\"checks_not_run\":")?;
                write_checks_not_run(out, checks_not_run)?;
                out.write_str(",\"described\":")?;
                out.write_str(described)?;
                out.write_str(",\"ingress\":")?;
                records::ingress(out, refused.ingress())?;
                out.write_str(",\"kind\":\"refuse\",\"refusal\":")?;
                records::refusal(out, style, refused)?;
                out.write_str(",\"suggestion\":")?;
                match suggestion {
                    Some(suggestion) => records::suggestion(out, style, suggestion)?,
                    None => out.write_str("null")?,
                }
                out.write_char('}')?;
            }
        }

        // What was evaluated, which the client checks against what it asked for.
        out.write_str("},\"key\":{\"interpretation\":")?;
        write_interpretation_json(key.analysis.interpretation, out)?;
        out.write_str(",\"policy\":")?;
        write_str(out, &key.policy)?;
        out.write_str(",\"run\":")?;
        write_str(out, &ev.run_id)?;
        out.write_str(",\"specimen\":{\"id\":")?;
        write_str(out, &ev.specimen_id)?;
        out.write_str(",\"revision\":")?;
        write_str(out, &ev.specimen_rev)?;
        out.write_str("}}}],\"ledgers\":[")?;
        if let Some(page_json) = &ledger_page_json {
            out.write_str(page_json)?;
        }

        out.write_str("],\"metadata\":{\"inspection\":")?;
        match inspection {
            Some(inspection) => records::inspection(out, style, inspection)?,
            None => out.write_str("null")?,
        }
        out.write_str("},\"values\":[{\"available_ranges\":[")?;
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

        if let Some(acc) = ev.accepted() {
            let acc_len = u64::try_from(acc.as_str().len()).unwrap_or(u64::MAX);
            out.write_str(",{\"available_ranges\":[")?;
            write_span(out, &ev.accepted_val_id, &ev.accepted_space_id, 0, acc_len)?;
            out.write_str("],\"content\":")?;
            if let Some((id, byte_length)) = &accepted_buf_ref {
                out.write_str("{\"chunks\":[{\"buffer\":")?;
                write_buffer_ref(out, id, *byte_length)?;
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

        out.write_str("]}")
    })();

    fmt_res.map_err(|_| {
        (
            RpcErrorCode::ResourceLimit,
            "allocation failed serializing evaluation frame".to_owned(),
        )
    })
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

#[cfg(all(test, feature = "edition-u18"))]
mod tests {
    #![allow(clippy::panic)]

    use super::*;
    use crate::codec::CORE_OPTIONS;

    #[test]
    fn a_run_larger_than_the_byte_ceiling_is_not_retained() {
        let ceiling = usize::try_from(MAX_RETAINED_RUN_BYTES).unwrap_or(usize::MAX);
        let edition = Edition::U18_0_2026;
        let Ok(policy) = Policy::parse_or_expand("prose@1:any", edition) else {
            panic!("the prose preset compiles");
        };
        let Ok(admission) = policy
            .admit(Input::Str("a"), &CORE_OPTIONS)
            .and_then(Admission::try_into_owned)
        else {
            panic!("one letter is admitted");
        };
        let run = RetainedEval {
            run_id: "big".to_owned(),
            worker_epoch: "1".to_owned(),
            specimen_id: "s".to_owned(),
            specimen_rev: "1".to_owned(),
            orig_val_id: "val".to_owned(),
            orig_space_id: "space".to_owned(),
            orig_payload: SpecimenPayload::Bytes(Vec::with_capacity(ceiling + 1)),
            accepted_val_id: "acc".to_owned(),
            accepted_space_id: "acc-space".to_owned(),
            edition,
            admission,
        };
        let mut engine = DemoEngine::new();
        let held = engine.insert_run("big".to_owned(), Box::new(run));
        assert!(held.is_err_and(|bytes| bytes > MAX_RETAINED_RUN_BYTES));
        assert_eq!(engine.retained_run_bytes(), 0);
    }
}
