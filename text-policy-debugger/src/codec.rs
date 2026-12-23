#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};

use text_policy::inspection::review::Medium;

use crate::json::{JcsObject, JcsValue, ParseLimits, write_jcs_string};

pub const PROTOCOL_FAMILY: &str = "text-policy-debugger";
pub const PROTOCOL_MAJOR: u64 = 0;
pub const PROTOCOL_MINOR: u64 = 5;

pub const MAX_SPECIMEN_BYTES: usize = 1_048_576; // 1 MiB
pub const MAX_SPECIMEN_UTF16_UNITS: usize = 524_288; // 512 Ki units
pub const MAX_PAGE_ITEMS: usize = 256;
pub const MAX_PAGE_BYTES: usize = 262_144; // 256 KiB
pub const MAX_FRAME_BYTES: usize = 8_388_608; // 8 MiB
pub const MAX_JSON_DEPTH: usize = 32;
/// The caps the debugger announces for evaluations, in its capabilities' `core_options`: those
/// text-policy gives an entry point whose largest input is the largest specimen.
pub const CORE_OPTIONS: text_policy::Options =
    text_policy::Options::for_max_input(MAX_SPECIMEN_BYTES as u64);

pub(crate) struct FallibleString {
    buf: String,
}

impl FallibleString {
    pub(crate) const fn new() -> Self {
        Self { buf: String::new() }
    }

    pub(crate) fn try_push_str(&mut self, s: &str) -> Result<(), ()> {
        if s.is_empty() {
            return Ok(());
        }
        let needed = self.buf.len().checked_add(s.len()).ok_or(())?;
        if needed > isize::MAX as usize {
            return Err(());
        }
        if needed > self.buf.capacity() {
            let target = self
                .buf
                .capacity()
                .saturating_mul(2)
                .min(isize::MAX as usize)
                .max(needed)
                .max(64);
            let additional = target.saturating_sub(self.buf.len());
            self.buf.try_reserve_exact(additional).map_err(|_| ())?;
        }
        self.buf.push_str(s);
        Ok(())
    }

    pub(crate) fn len(&self) -> usize {
        self.buf.len()
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.buf
    }

    pub(crate) fn into_string(self) -> String {
        self.buf
    }
}

impl fmt::Write for FallibleString {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.try_push_str(s).map_err(|()| fmt::Error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RpcErrorCode {
    InvalidRequest,
    UnsupportedSchema,
    UnsupportedCapability,
    StaleEpoch,
    ReleasedRun,
    InvalidValue,
    ResourceLimit,
    InternalError,
}

impl RpcErrorCode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid-request",
            Self::UnsupportedSchema => "unsupported-schema",
            Self::UnsupportedCapability => "unsupported-capability",
            Self::StaleEpoch => "stale-epoch",
            Self::ReleasedRun => "released-run",
            Self::InvalidValue => "invalid-value",
            Self::ResourceLimit => "resource-limit",
            Self::InternalError => "internal-error",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RequestError {
    pub(crate) request_id: String,
    pub(crate) worker_epoch: String,
    pub(crate) op: &'static str,
    pub(crate) code: RpcErrorCode,
    pub(crate) message: String,
}

impl RequestError {
    pub(crate) fn new(
        request_id: &str,
        worker_epoch: &str,
        op: &'static str,
        code: RpcErrorCode,
        message: impl Into<String>,
    ) -> Self {
        Self {
            request_id: if request_id.is_empty() {
                "unknown-invalid-request".to_owned()
            } else {
                request_id.to_owned()
            },
            worker_epoch: if parse_u64_decimal(worker_epoch).is_some() {
                worker_epoch.to_owned()
            } else {
                "0".to_owned()
            },
            op,
            code,
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ByteEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl ByteEncoding {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16Le => "utf-16le",
            Self::Utf16Be => "utf-16be",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "utf-8" => Some(Self::Utf8),
            "utf-16le" => Some(Self::Utf16Le),
            "utf-16be" => Some(Self::Utf16Be),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpecimenKind {
    Bytes,
    Utf16Units,
}

impl SpecimenKind {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "bytes" => Some(Self::Bytes),
            "utf16-units" => Some(Self::Utf16Units),
            _ => None,
        }
    }
}

/// A specimen to register: its ID and revision, and its kind and length, which the binary payload
/// must match (bytes, or UTF-16 units little-endian).
#[derive(Clone, Debug)]
pub(crate) struct ParsedSpecimen {
    pub(crate) id: String,
    pub(crate) revision: String,
    pub(crate) kind: SpecimenKind,
    pub(crate) length: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpecimenRef {
    pub(crate) id: String,
    pub(crate) revision: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParsedInterpretation {
    RawBytes { encoding: ByteEncoding },
    NativeUtf16,
    DecodedText,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedSpan {
    pub(crate) value: String,
    pub(crate) space: String,
    pub(crate) start: u64,
    pub(crate) end: u64,
}

/// The `text_policy::Options` caps of one evaluation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ParsedCoreOptions {
    pub(crate) input_bytes: u64,
    pub(crate) output_bytes: u64,
    pub(crate) storage_bytes: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedDebugBudget {
    pub(crate) retained_bytes: u64,
    pub(crate) serialized_bytes: u64,
    pub(crate) page_items: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedAnalysisKey {
    pub(crate) run: String,
    pub(crate) specimen: SpecimenRef,
    pub(crate) interpretation: ParsedInterpretation,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedRunKey {
    pub(crate) analysis: ParsedAnalysisKey,
    /// The pinned `tp1:` string of the policy.
    pub(crate) policy: String,
    pub(crate) core_options: ParsedCoreOptions,
    pub(crate) report_options: JcsValue,
}

/// What `compile-policy` compiles: the debugger's policy controls as a draft object, or a
/// `tp1:` or short policy string.
#[derive(Clone, Debug)]
pub(crate) enum PolicySource {
    Draft(JcsValue),
    String(String),
}

#[derive(Clone, Debug)]
pub(crate) enum RequestOp {
    Capabilities,
    RegisterSpecimen(ParsedSpecimen),
    CompilePolicy(PolicySource),
    Evaluate {
        key: ParsedRunKey,
    },
    InspectRange {
        key: ParsedAnalysisKey,
        /// Whether the scan resumes after each malformed sequence (`analysis_options.display_scan`
        /// `resume-malformed`) instead of stopping at the first.
        resume_malformed: bool,
        edition: String,
        range: ParsedSpan,
        budget: ParsedDebugBudget,
    },
    /// What in a registered specimen deserves attention, under `review@1`.
    Review {
        key: ParsedAnalysisKey,
        edition: String,
        medium: Medium,
        core_options: ParsedCoreOptions,
        /// Locations kept in the reply; the counts are exact whatever it is.
        shown: usize,
    },
    /// A recipe of transforms over a registered specimen, then admission of the whole proposed
    /// text under a policy. Nothing is retained.
    Clean {
        key: ParsedAnalysisKey,
        /// The pinned `tp1:` string of the policy that admits the proposed text.
        policy: String,
        /// The recipe, in its `tx-experimental-1:` text form.
        recipe: String,
        core_options: ParsedCoreOptions,
        /// Changes kept in the reply; the total is exact whatever it is.
        shown: usize,
    },
    /// A chunk of a value a retained run holds, by run ID.
    ReadValue {
        run: String,
        value: String,
        range: ParsedSpan,
        budget: ParsedDebugBudget,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedRequest {
    pub(crate) request_id: String,
    pub(crate) worker_epoch: String,
    pub(crate) op_name: &'static str,
    pub(crate) operation: RequestOp,
}

pub(crate) fn parse_u64_decimal(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    if s == "0" {
        return Some(0);
    }
    let mut bytes = s.bytes();
    let first = bytes.next()?;
    if !matches!(first, b'1'..=b'9') {
        return None;
    }
    let mut acc = u64::from(first - b'0');
    for b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(acc)
}

pub(crate) fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn known_op_name(s: &str) -> Option<&'static str> {
    match s {
        "capabilities" => Some("capabilities"),
        "register-specimen" => Some("register-specimen"),
        "compile-policy" => Some("compile-policy"),
        "evaluate" => Some("evaluate"),
        "inspect-range" => Some("inspect-range"),
        "read-value" => Some("read-value"),
        "review" => Some("review"),
        "clean" => Some("clean"),
        _ => None,
    }
}

struct ErrorCtx {
    request_id: String,
    worker_epoch: String,
    op: &'static str,
}

impl ErrorCtx {
    fn err(&self, code: RpcErrorCode, message: impl Into<String>) -> RequestError {
        RequestError::new(&self.request_id, &self.worker_epoch, self.op, code, message)
    }
}

fn req_non_empty_str<'a>(
    obj: &'a JcsObject,
    key: &str,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<&'a str, RequestError> {
    match obj.get(key) {
        Some(JcsValue::String(s)) if !s.is_empty() => Ok(s.as_str()),
        Some(JcsValue::String(_)) => Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label} must be non-empty"),
        )),
        _ => Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label} must be a non-empty string"),
        )),
    }
}

fn req_str<'a>(
    obj: &'a JcsObject,
    key: &str,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<&'a str, RequestError> {
    match obj.get(key) {
        Some(JcsValue::String(s)) => Ok(s.as_str()),
        _ => Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label} must be a string"),
        )),
    }
}

fn req_u64_str(
    obj: &JcsObject,
    key: &str,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<(u64, String), RequestError> {
    let s = req_str(obj, key, label, ctx)?;
    let val = parse_u64_decimal(s).ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label} must be a canonical u64 decimal string"),
        )
    })?;
    Ok((val, s.to_owned()))
}

fn req_index_usize(
    obj: &JcsObject,
    key: &str,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<usize, RequestError> {
    let Some(val) = obj.get(key).and_then(JcsValue::as_u64) else {
        return Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label} must be a non-negative integer"),
        ));
    };
    usize::try_from(val).map_err(|_| {
        ctx.err(
            RpcErrorCode::ResourceLimit,
            format!("{label} exceeds host address space"),
        )
    })
}

fn req_object<'a>(
    val: &'a JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<&'a JcsObject, RequestError> {
    val.as_object().ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label} must be an object"),
        )
    })
}

fn validate_schema(val: &JcsValue, ctx: &ErrorCtx) -> Result<(), RequestError> {
    let obj = req_object(val, "schema", ctx)?;
    let family = req_str(obj, "family", "schema.family", ctx)?;
    if family != PROTOCOL_FAMILY {
        return Err(ctx.err(
            RpcErrorCode::UnsupportedSchema,
            format!("unsupported schema family: {family}"),
        ));
    }
    let Some(major) = obj.get("major").and_then(JcsValue::as_u64) else {
        return Err(ctx.err(
            RpcErrorCode::UnsupportedSchema,
            "schema.major must be an integer",
        ));
    };
    let Some(minor) = obj.get("minor").and_then(JcsValue::as_u64) else {
        return Err(ctx.err(
            RpcErrorCode::UnsupportedSchema,
            "schema.minor must be an integer",
        ));
    };
    if major != PROTOCOL_MAJOR || minor != PROTOCOL_MINOR {
        return Err(ctx.err(
            RpcErrorCode::UnsupportedSchema,
            format!(
                "unsupported protocol version {major}.{minor} (expected {PROTOCOL_MAJOR}.{PROTOCOL_MINOR})"
            ),
        ));
    }
    Ok(())
}

fn parse_specimen_ref(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<SpecimenRef, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let id = req_non_empty_str(obj, "id", &format!("{label}.id"), ctx)?.to_owned();
    let (_, revision) = req_u64_str(obj, "revision", &format!("{label}.revision"), ctx)?;
    Ok(SpecimenRef { id, revision })
}

fn parse_specimen(val: &JcsValue, ctx: &ErrorCtx) -> Result<ParsedSpecimen, RequestError> {
    let obj = req_object(val, "operation.specimen", ctx)?;
    let id = req_non_empty_str(obj, "id", "specimen.id", ctx)?.to_owned();
    let (_, revision) = req_u64_str(obj, "revision", "specimen.revision", ctx)?;
    let kind_str = req_str(obj, "kind", "specimen.kind", ctx)?;
    let kind = SpecimenKind::parse(kind_str).ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("unsupported specimen kind: {kind_str}"),
        )
    })?;
    let length = req_index_usize(obj, "length", "specimen.length", ctx)?;
    match kind {
        SpecimenKind::Bytes if length > MAX_SPECIMEN_BYTES => Err(ctx.err(
            RpcErrorCode::ResourceLimit,
            format!("bytes specimen length {length} exceeds cap {MAX_SPECIMEN_BYTES}"),
        )),
        SpecimenKind::Utf16Units if length > MAX_SPECIMEN_UTF16_UNITS => Err(ctx.err(
            RpcErrorCode::ResourceLimit,
            format!("utf16-units specimen length {length} exceeds cap {MAX_SPECIMEN_UTF16_UNITS}"),
        )),
        _ => Ok(ParsedSpecimen {
            id,
            revision,
            kind,
            length,
        }),
    }
}

fn parse_interpretation(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedInterpretation, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let kind = req_str(obj, "kind", &format!("{label}.kind"), ctx)?;
    match kind {
        "raw-bytes" => {
            let enc_str = req_str(obj, "encoding", &format!("{label}.encoding"), ctx)?;
            let encoding = ByteEncoding::parse(enc_str).ok_or_else(|| {
                ctx.err(
                    RpcErrorCode::InvalidRequest,
                    format!("unsupported byte encoding: {enc_str}"),
                )
            })?;
            Ok(ParsedInterpretation::RawBytes { encoding })
        }
        "native-utf16" => Ok(ParsedInterpretation::NativeUtf16),
        "decoded-text" => Ok(ParsedInterpretation::DecodedText),
        other => Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("unsupported interpretation kind: {other}"),
        )),
    }
}

fn parse_span(val: &JcsValue, label: &str, ctx: &ErrorCtx) -> Result<ParsedSpan, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let value = req_non_empty_str(obj, "value", &format!("{label}.value"), ctx)?.to_owned();
    let space = req_non_empty_str(obj, "space", &format!("{label}.space"), ctx)?.to_owned();
    let Some(start) = obj.get("start").and_then(JcsValue::as_u64) else {
        return Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.start must be a non-negative integer"),
        ));
    };
    let Some(end) = obj.get("end").and_then(JcsValue::as_u64) else {
        return Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.end must be a non-negative integer"),
        ));
    };
    if start > end {
        return Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label} must satisfy start <= end (got [{start}, {end}))"),
        ));
    }
    Ok(ParsedSpan {
        value,
        space,
        start,
        end,
    })
}

fn parse_core_options(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedCoreOptions, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let (input_bytes, _) = req_u64_str(obj, "input_bytes", &format!("{label}.input_bytes"), ctx)?;
    let (output_bytes, _) =
        req_u64_str(obj, "output_bytes", &format!("{label}.output_bytes"), ctx)?;
    let (storage_bytes, _) =
        req_u64_str(obj, "storage_bytes", &format!("{label}.storage_bytes"), ctx)?;
    Ok(ParsedCoreOptions {
        input_bytes,
        output_bytes,
        storage_bytes,
    })
}

fn parse_debug_budget(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedDebugBudget, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let (retained_bytes, _) = req_u64_str(
        obj,
        "retained_bytes",
        &format!("{label}.retained_bytes"),
        ctx,
    )?;
    let (serialized_bytes, _) = req_u64_str(
        obj,
        "serialized_bytes",
        &format!("{label}.serialized_bytes"),
        ctx,
    )?;
    let page_items = req_index_usize(obj, "page_items", &format!("{label}.page_items"), ctx)?;
    if page_items > MAX_PAGE_ITEMS {
        return Err(ctx.err(
            RpcErrorCode::ResourceLimit,
            format!("{label}.page_items ({page_items}) exceeds cap {MAX_PAGE_ITEMS}"),
        ));
    }
    Ok(ParsedDebugBudget {
        retained_bytes,
        serialized_bytes,
        page_items,
    })
}

fn parse_analysis_key(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedAnalysisKey, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let run = req_non_empty_str(obj, "run", &format!("{label}.run"), ctx)?.to_owned();
    let spec_val = obj.get("specimen").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.specimen is required"),
        )
    })?;
    let specimen = parse_specimen_ref(spec_val, &format!("{label}.specimen"), ctx)?;
    let interp_val = obj.get("interpretation").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.interpretation is required"),
        )
    })?;
    let interpretation = parse_interpretation(interp_val, &format!("{label}.interpretation"), ctx)?;
    Ok(ParsedAnalysisKey {
        run,
        specimen,
        interpretation,
    })
}

/// The anatomy pass's one option, `analysis_options.display_scan` of an `inspect-range` key:
/// absent to stop at the first malformed sequence, `resume-malformed` to resume after each.
fn parse_resume_malformed(key: &JcsValue, ctx: &ErrorCtx) -> Result<bool, RequestError> {
    let key = req_object(key, "operation.key", ctx)?;
    let options = key.get("analysis_options").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            "operation.key.analysis_options is required",
        )
    })?;
    let options = req_object(options, "operation.key.analysis_options", ctx)?;
    match options.get("display_scan") {
        None => Ok(false),
        Some(v) if v.as_str() == Some("resume-malformed") => Ok(true),
        Some(_) => Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            "unsupported analysis_options.display_scan",
        )),
    }
}

fn parse_run_key(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedRunKey, RequestError> {
    let analysis = parse_analysis_key(val, label, ctx)?;
    let obj = req_object(val, label, ctx)?;
    let policy = req_non_empty_str(obj, "policy", &format!("{label}.policy"), ctx)?.to_owned();
    let options_val = obj.get("core_options").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.core_options is required"),
        )
    })?;
    let core_options = parse_core_options(options_val, &format!("{label}.core_options"), ctx)?;
    let report_options = obj
        .get("report_options")
        .ok_or_else(|| {
            ctx.err(
                RpcErrorCode::InvalidRequest,
                format!("{label}.report_options is required"),
            )
        })?
        .clone();
    Ok(ParsedRunKey {
        analysis,
        policy,
        core_options,
        report_options,
    })
}

pub(crate) fn parse_request_envelope(raw_json: &str) -> Result<ParsedRequest, RequestError> {
    if raw_json.len() > MAX_FRAME_BYTES {
        return Err(RequestError::new(
            "unknown-invalid-request",
            "0",
            "capabilities",
            RpcErrorCode::ResourceLimit,
            format!(
                "request envelope byte size {} exceeds cap {MAX_FRAME_BYTES}",
                raw_json.len()
            ),
        ));
    }

    let limits = ParseLimits::new(MAX_FRAME_BYTES, MAX_JSON_DEPTH, 65_536, 65_536);
    let root = JcsValue::parse_with_limits(raw_json.as_bytes(), limits).map_err(|err| {
        RequestError::new(
            "unknown-invalid-request",
            "0",
            "capabilities",
            RpcErrorCode::InvalidRequest,
            format!("malformed request JSON: {err}"),
        )
    })?;

    let root_obj = root.as_object().ok_or_else(|| {
        RequestError::new(
            "unknown-invalid-request",
            "0",
            "capabilities",
            RpcErrorCode::InvalidRequest,
            "request root must be an object",
        )
    })?;

    let best_req_id = root_obj
        .get("request")
        .and_then(JcsValue::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown-invalid-request")
        .to_owned();

    let best_epoch = root_obj
        .get("worker_epoch")
        .and_then(JcsValue::as_str)
        .filter(|s| parse_u64_decimal(s).is_some())
        .unwrap_or("0")
        .to_owned();

    let best_op = root_obj
        .get("operation")
        .and_then(JcsValue::as_object)
        .and_then(|op| op.get("op"))
        .and_then(JcsValue::as_str)
        .and_then(known_op_name)
        .unwrap_or("capabilities");

    let ctx = ErrorCtx {
        request_id: best_req_id.clone(),
        worker_epoch: best_epoch.clone(),
        op: best_op,
    };

    let schema_val = root_obj
        .get("schema")
        .ok_or_else(|| ctx.err(RpcErrorCode::UnsupportedSchema, "schema is required"))?;
    validate_schema(schema_val, &ctx)?;

    let request_id = req_non_empty_str(root_obj, "request", "request.request", &ctx)?.to_owned();
    let (_, worker_epoch) = req_u64_str(root_obj, "worker_epoch", "request.worker_epoch", &ctx)?;

    let op_val = root_obj.get("operation").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            "request.operation is required",
        )
    })?;
    let op_obj = req_object(op_val, "request.operation", &ctx)?;
    let op_str = req_str(op_obj, "op", "request.operation.op", &ctx)?;
    let op_name = known_op_name(op_str).ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("unknown operation: {op_str}"),
        )
    })?;

    let operation = match op_name {
        "capabilities" => RequestOp::Capabilities,
        "register-specimen" => {
            let spec_val = op_obj.get("specimen").ok_or_else(|| {
                ctx.err(
                    RpcErrorCode::InvalidRequest,
                    "operation.specimen is required",
                )
            })?;
            RequestOp::RegisterSpecimen(parse_specimen(spec_val, &ctx)?)
        }
        "compile-policy" => match (op_obj.get("draft"), op_obj.get("policy_string")) {
            (Some(draft), None) => RequestOp::CompilePolicy(PolicySource::Draft(draft.clone())),
            (None, Some(_)) => RequestOp::CompilePolicy(PolicySource::String(
                req_str(op_obj, "policy_string", "operation.policy_string", &ctx)?.to_owned(),
            )),
            _ => {
                return Err(ctx.err(
                    RpcErrorCode::InvalidRequest,
                    "operation needs exactly one of draft and policy_string",
                ));
            }
        },
        "evaluate" => {
            let key_val = op_obj.get("key").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.key is required")
            })?;
            RequestOp::Evaluate {
                key: parse_run_key(key_val, "operation.key", &ctx)?,
            }
        }
        "inspect-range" => {
            let key_val = op_obj.get("key").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.key is required")
            })?;
            let key = parse_analysis_key(key_val, "operation.key", &ctx)?;
            let resume_malformed = parse_resume_malformed(key_val, &ctx)?;
            let edition =
                req_non_empty_str(op_obj, "edition", "operation.edition", &ctx)?.to_owned();
            let range_val = op_obj.get("range").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.range is required")
            })?;
            let range = parse_span(range_val, "operation.range", &ctx)?;
            let budget_val = op_obj.get("budget").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.budget is required")
            })?;
            let budget = parse_debug_budget(budget_val, "operation.budget", &ctx)?;
            RequestOp::InspectRange {
                key,
                resume_malformed,
                edition,
                range,
                budget,
            }
        }
        "review" => {
            let key_val = op_obj.get("key").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.key is required")
            })?;
            let key = parse_analysis_key(key_val, "operation.key", &ctx)?;
            let edition =
                req_non_empty_str(op_obj, "edition", "operation.edition", &ctx)?.to_owned();
            let medium = match req_str(op_obj, "medium", "operation.medium", &ctx)? {
                "file" => Medium::File,
                "string" => Medium::String,
                _ => {
                    return Err(ctx.err(
                        RpcErrorCode::InvalidRequest,
                        "operation.medium must be \"file\" or \"string\"",
                    ));
                }
            };
            let options_val = op_obj.get("core_options").ok_or_else(|| {
                ctx.err(
                    RpcErrorCode::InvalidRequest,
                    "operation.core_options is required",
                )
            })?;
            let core_options = parse_core_options(options_val, "operation.core_options", &ctx)?;
            let shown = req_index_usize(op_obj, "shown", "operation.shown", &ctx)?;
            if shown > MAX_PAGE_ITEMS {
                return Err(ctx.err(
                    RpcErrorCode::ResourceLimit,
                    format!("operation.shown ({shown}) exceeds cap {MAX_PAGE_ITEMS}"),
                ));
            }
            RequestOp::Review {
                key,
                edition,
                medium,
                core_options,
                shown,
            }
        }
        "clean" => {
            let key_val = op_obj.get("key").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.key is required")
            })?;
            let key = parse_analysis_key(key_val, "operation.key", &ctx)?;
            let key_obj = req_object(key_val, "operation.key", &ctx)?;
            let policy =
                req_non_empty_str(key_obj, "policy", "operation.key.policy", &ctx)?.to_owned();
            let recipe =
                req_non_empty_str(key_obj, "recipe", "operation.key.recipe", &ctx)?.to_owned();
            let options_val = op_obj.get("core_options").ok_or_else(|| {
                ctx.err(
                    RpcErrorCode::InvalidRequest,
                    "operation.core_options is required",
                )
            })?;
            let core_options = parse_core_options(options_val, "operation.core_options", &ctx)?;
            let shown = req_index_usize(op_obj, "shown", "operation.shown", &ctx)?;
            if shown > MAX_PAGE_ITEMS {
                return Err(ctx.err(
                    RpcErrorCode::ResourceLimit,
                    format!("operation.shown ({shown}) exceeds cap {MAX_PAGE_ITEMS}"),
                ));
            }
            RequestOp::Clean {
                key,
                policy,
                recipe,
                core_options,
                shown,
            }
        }
        "read-value" => {
            let run = req_non_empty_str(op_obj, "run", "operation.run", &ctx)?.to_owned();
            let value = req_non_empty_str(op_obj, "value", "operation.value", &ctx)?.to_owned();
            let range_val = op_obj.get("range").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.range is required")
            })?;
            let range = parse_span(range_val, "operation.range", &ctx)?;
            let budget_val = op_obj.get("budget").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.budget is required")
            })?;
            let budget = parse_debug_budget(budget_val, "operation.budget", &ctx)?;
            RequestOp::ReadValue {
                run,
                value,
                range,
                budget,
            }
        }
        _ => {
            return Err(ctx.err(
                RpcErrorCode::InvalidRequest,
                format!("unknown operation: {op_str}"),
            ));
        }
    };

    Ok(ParsedRequest {
        request_id,
        worker_epoch,
        op_name,
        operation,
    })
}

// ============================================================================
// JSON Serialization Helpers
// ============================================================================

pub(crate) fn write_str(out: &mut FallibleString, s: &str) -> fmt::Result {
    write_jcs_string(s, out)
}

pub(crate) fn write_schema(out: &mut FallibleString) -> fmt::Result {
    write!(
        out,
        "{{\"family\":\"{PROTOCOL_FAMILY}\",\"major\":{PROTOCOL_MAJOR},\"minor\":{PROTOCOL_MINOR}}}"
    )
}

pub(crate) fn write_span(
    out: &mut FallibleString,
    value: &str,
    space: &str,
    start: u64,
    end: u64,
) -> fmt::Result {
    out.write_str("{\"end\":")?;
    write!(out, "{end},\"space\":")?;
    write_str(out, space)?;
    write!(out, ",\"start\":{start},\"value\":")?;
    write_str(out, value)?;
    out.write_char('}')
}

/// A buffer that travels with the reply: `{"byte_length":N,"id":ID}`.
pub(crate) fn write_buffer_ref(
    out: &mut FallibleString,
    id: &str,
    byte_length: usize,
) -> fmt::Result {
    write!(out, "{{\"byte_length\":{byte_length},\"id\":")?;
    write_str(out, id)?;
    out.write_char('}')
}

pub(crate) fn serialize_error_response(err: &RequestError) -> Result<String, ()> {
    let mut out = FallibleString::new();
    let res = (|| -> fmt::Result {
        out.write_str("{\"error\":{\"code\":")?;
        write_str(&mut out, err.code.as_str())?;
        out.write_str(",\"message\":")?;
        write_str(&mut out, &err.message)?;
        out.write_str("},\"op\":")?;
        write_str(&mut out, err.op)?;
        out.write_str(",\"request\":")?;
        write_str(&mut out, &err.request_id)?;
        out.write_str(",\"schema\":")?;
        write_schema(&mut out)?;
        out.write_str(",\"status\":\"error\",\"worker_epoch\":")?;
        write_str(&mut out, &err.worker_epoch)?;
        out.write_char('}')
    })();
    res.map(|()| out.into_string()).map_err(|_| ())
}

/// A page: `{"items":[ITEMS],"reference":REFERENCE}`, or the error naming the cap when it would
/// be longer than `max_bytes`.
pub(crate) fn page_json(
    items_json: &str,
    reference_json: &str,
    max_bytes: usize,
) -> Result<String, (&'static str, String)> {
    let mut page = FallibleString::new();
    let res = (|| -> fmt::Result {
        page.write_str("{\"items\":[")?;
        page.write_str(items_json)?;
        page.write_str("],\"reference\":")?;
        page.write_str(reference_json)?;
        page.write_char('}')
    })();
    if res.is_err() {
        return Err((
            "resource-limit",
            "allocation failed building a page".to_owned(),
        ));
    }
    if page.len() > max_bytes {
        return Err((
            "resource-limit",
            format!(
                "page ({}) exceeds serialized_bytes cap ({max_bytes}) (budget-exceeded)",
                page.len()
            ),
        ));
    }
    Ok(page.into_string())
}

/// What a page is of: `{"run":RUN,"specimen":{"id":ID,"revision":REV},"total":TOTAL}`, where
/// `total_json` is the page's `total` record.
pub(crate) fn write_page_reference(
    out: &mut FallibleString,
    run: &str,
    specimen_id: &str,
    specimen_rev: &str,
    total_json: &str,
) -> fmt::Result {
    out.write_str("{\"run\":")?;
    write_str(out, run)?;
    out.write_str(",\"specimen\":{\"id\":")?;
    write_str(out, specimen_id)?;
    out.write_str(",\"revision\":")?;
    write_str(out, specimen_rev)?;
    out.write_str("},\"total\":")?;
    out.write_str(total_json)?;
    out.write_char('}')
}
