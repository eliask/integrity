#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};

use text_policy::{JcsObject, JcsValue, ParseLimits, write_jcs_string};

pub const PROTOCOL_FAMILY: &str = "integrity-debugger";
pub const PROTOCOL_MAJOR: u64 = 0;
pub const PROTOCOL_MINOR: u64 = 1;

pub const MAX_SPECIMEN_BYTES: usize = 1_048_576; // 1 MiB
pub const MAX_SPECIMEN_UTF16_UNITS: usize = 524_288; // 512 Ki units
pub const MAX_PAGE_ITEMS: usize = 256;
pub const MAX_PAGE_BYTES: usize = 262_144; // 256 KiB
pub const MAX_FRAME_BYTES: usize = 8_388_608; // 8 MiB
pub const MAX_BUFFERS_PER_ENVELOPE: usize = 64;
pub const MAX_JSON_DEPTH: usize = 32;
pub const MAX_TRACE_EVENTS: usize = 4_096;
pub const MAX_TRACE_BYTES: usize = 1_048_576; // 1 MiB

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
    InvalidPage,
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
            Self::InvalidPage => "invalid-page",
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
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::Utf16Units => "utf16-units",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "bytes" => Some(Self::Bytes),
            "utf16-units" => Some(Self::Utf16Units),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpecimenSerialization {
    Bytes,
    Utf16UnitsLe,
}

impl SpecimenSerialization {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::Utf16UnitsLe => "utf16-units-le",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "bytes" => Some(Self::Bytes),
            "utf16-units-le" => Some(Self::Utf16UnitsLe),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpecimenOrigin {
    EditorObservation,
    RawEditor,
    File,
    Preset,
    Conversion,
    Case,
}

impl SpecimenOrigin {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::EditorObservation => "editor-observation",
            Self::RawEditor => "raw-editor",
            Self::File => "file",
            Self::Preset => "preset",
            Self::Conversion => "conversion",
            Self::Case => "case",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "editor-observation" => Some(Self::EditorObservation),
            "raw-editor" => Some(Self::RawEditor),
            "file" => Some(Self::File),
            "preset" => Some(Self::Preset),
            "conversion" => Some(Self::Conversion),
            "case" => Some(Self::Case),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BufferResidency {
    HostCopy,
    WorkerHandle { worker_epoch: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedBufferRef {
    pub(crate) id: String,
    pub(crate) byte_length: usize,
    pub(crate) sha256: Option<String>,
    pub(crate) residency: BufferResidency,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedSpecimen {
    pub(crate) id: String,
    pub(crate) revision: String,
    pub(crate) kind: SpecimenKind,
    pub(crate) length: usize,
    pub(crate) content_digest: Option<String>,
    pub(crate) origin: SpecimenOrigin,
    pub(crate) origin_metadata: Option<JcsValue>,
    pub(crate) buffer: ParsedBufferRef,
    pub(crate) serialization: SpecimenSerialization,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpecimenRef {
    pub(crate) id: String,
    pub(crate) revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RetainedRunRef {
    pub(crate) run: String,
    pub(crate) worker_epoch: String,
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

#[derive(Clone, Debug)]
pub(crate) struct ParsedCoreBudget {
    pub(crate) input_bytes: u64,
    pub(crate) output_bytes: u64,
    pub(crate) working_storage_bytes: u64,
    pub(crate) work: u64,
    pub(crate) optional_work: Option<u64>,
    pub(crate) optional_storage_bytes: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedDebugBudget {
    pub(crate) work: u64,
    pub(crate) retained_bytes: u64,
    pub(crate) serialized_bytes: u64,
    pub(crate) events: usize,
    pub(crate) page_items: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedPolicyIdentity {
    pub(crate) canonical_document: String,
    pub(crate) digest: String,
    pub(crate) field: Option<String>,
    pub(crate) core: String,
    pub(crate) schema: String,
    pub(crate) edition_id: String,
    pub(crate) edition_digest: String,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedAnalysisKey {
    pub(crate) run: String,
    pub(crate) worker_epoch: String,
    pub(crate) specimen: SpecimenRef,
    pub(crate) interpretation: ParsedInterpretation,
    pub(crate) analysis_options: JcsValue,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedRunKey {
    pub(crate) analysis: ParsedAnalysisKey,
    pub(crate) policy: ParsedPolicyIdentity,
    pub(crate) core_budget: ParsedCoreBudget,
    pub(crate) report_options: JcsValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectDirection {
    Forward,
    Backward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageKind {
    ValueChunks,
    RepairRecords,
    Anatomy,
    Normalization,
    Stages,
}

impl PageKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ValueChunks => "value-chunks",
            Self::RepairRecords => "repair-records",
            Self::Anatomy => "anatomy",
            Self::Normalization => "normalization",
            Self::Stages => "stages",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "value-chunks" => Some(Self::ValueChunks),
            "repair-records" => Some(Self::RepairRecords),
            "anatomy" => Some(Self::Anatomy),
            "normalization" => Some(Self::Normalization),
            "stages" => Some(Self::Stages),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedPageQuery {
    pub(crate) id: String,
    pub(crate) lens: String,
    pub(crate) ranges: Vec<ParsedSpan>,
}

#[derive(Clone, Debug)]
pub(crate) struct ParsedPageRef {
    pub(crate) id: String,
    pub(crate) run: String,
    pub(crate) kind: PageKind,
    pub(crate) query: ParsedPageQuery,
    pub(crate) snapshot: String,
    pub(crate) specimen: SpecimenRef,
    pub(crate) provider: String,
    pub(crate) next: Option<String>,
    pub(crate) worker_epoch: String,
}

#[derive(Clone, Debug)]
pub(crate) enum RequestOp {
    Capabilities,
    RegisterSpecimen(ParsedSpecimen),
    ReleaseSpecimen(SpecimenRef),
    CompilePolicy {
        document: String,
        parse_limits: JcsValue,
    },
    Evaluate {
        key: ParsedRunKey,
    },
    InspectRange {
        key: ParsedAnalysisKey,
        range: ParsedSpan,
        query: String,
        lenses: Vec<String>,
        budget: ParsedDebugBudget,
    },
    Project {
        run: RetainedRunRef,
        range: ParsedSpan,
        target: String,
        direction: ProjectDirection,
        budget: ParsedDebugBudget,
    },
    ReadValue {
        run: RetainedRunRef,
        value: String,
        range: ParsedSpan,
        query: String,
        budget: ParsedDebugBudget,
    },
    Page {
        run: RetainedRunRef,
        reference: ParsedPageRef,
        budget: ParsedDebugBudget,
    },
    ReleaseRun {
        run: RetainedRunRef,
    },
    ReenterAcceptedAsDecodedText {
        key: ParsedRunKey,
        accepted_run: RetainedRunRef,
    },
    Diagnose {
        key: ParsedRunKey,
        primary_run: RetainedRunRef,
        budget: ParsedDebugBudget,
        event_kinds: Vec<String>,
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
        "project" => Some("project"),
        "read-value" => Some("read-value"),
        "diagnose" => Some("diagnose"),
        "reenter-accepted-as-decoded-text" => Some("reenter-accepted-as-decoded-text"),
        "page" => Some("page"),
        "release-run" => Some("release-run"),
        "release-specimen" => Some("release-specimen"),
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

fn req_sha256_str(
    obj: &JcsObject,
    key: &str,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<String, RequestError> {
    let s = req_str(obj, key, label, ctx)?;
    if !is_sha256_hex(s) {
        return Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label} must be 64 lowercase hex characters"),
        ));
    }
    Ok(s.to_owned())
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
            format!("unsupported protocol version {major}.{minor} (expected 0.1)"),
        ));
    }
    let Some(exts) = obj.get("required_extensions").and_then(JcsValue::as_array) else {
        return Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            "schema.required_extensions must be an array",
        ));
    };
    if let Some(first) = exts.first() {
        let name = first.as_str().unwrap_or("<non-string>");
        return Err(ctx.err(
            RpcErrorCode::UnsupportedCapability,
            format!("unsupported required extension: {name}"),
        ));
    }
    Ok(())
}

fn parse_buffer_ref(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedBufferRef, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let id = req_non_empty_str(obj, "id", &format!("{label}.id"), ctx)?.to_owned();
    let byte_length = req_index_usize(obj, "byte_length", &format!("{label}.byte_length"), ctx)?;
    if byte_length > MAX_FRAME_BYTES {
        return Err(ctx.err(
            RpcErrorCode::ResourceLimit,
            format!("{label}.byte_length ({byte_length}) exceeds cap {MAX_FRAME_BYTES}"),
        ));
    }
    let sha256 = match obj.get("sha256") {
        None => None,
        Some(_) => Some(req_sha256_str(
            obj,
            "sha256",
            &format!("{label}.sha256"),
            ctx,
        )?),
    };
    let residency_str = req_str(obj, "residency", &format!("{label}.residency"), ctx)?;
    let residency = match residency_str {
        "host-copy" => BufferResidency::HostCopy,
        "worker-handle" => {
            let (_, worker_epoch) =
                req_u64_str(obj, "worker_epoch", &format!("{label}.worker_epoch"), ctx)?;
            BufferResidency::WorkerHandle { worker_epoch }
        }
        other => {
            return Err(ctx.err(
                RpcErrorCode::InvalidRequest,
                format!("unsupported buffer residency: {other}"),
            ));
        }
    };
    Ok(ParsedBufferRef {
        id,
        byte_length,
        sha256,
        residency,
    })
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

fn parse_retained_run_ref(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<RetainedRunRef, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let run = req_non_empty_str(obj, "run", &format!("{label}.run"), ctx)?.to_owned();
    let (_, worker_epoch) =
        req_u64_str(obj, "worker_epoch", &format!("{label}.worker_epoch"), ctx)?;
    Ok(RetainedRunRef { run, worker_epoch })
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
    let origin_str = req_str(obj, "origin", "specimen.origin", ctx)?;
    let origin = SpecimenOrigin::parse(origin_str).ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("unsupported specimen origin: {origin_str}"),
        )
    })?;
    let length = req_index_usize(obj, "length", "specimen.length", ctx)?;
    match kind {
        SpecimenKind::Bytes if length > MAX_SPECIMEN_BYTES => {
            return Err(ctx.err(
                RpcErrorCode::ResourceLimit,
                format!("bytes specimen length {length} exceeds cap {MAX_SPECIMEN_BYTES}"),
            ));
        }
        SpecimenKind::Utf16Units if length > MAX_SPECIMEN_UTF16_UNITS => {
            return Err(ctx.err(
                RpcErrorCode::ResourceLimit,
                format!(
                    "utf16-units specimen length {length} exceeds cap {MAX_SPECIMEN_UTF16_UNITS}"
                ),
            ));
        }
        _ => {}
    }
    let content_digest = match obj.get("content_digest") {
        None => None,
        Some(_) => Some(req_sha256_str(
            obj,
            "content_digest",
            "specimen.content_digest",
            ctx,
        )?),
    };
    let origin_metadata = match obj.get("origin_metadata") {
        None => None,
        Some(v) if v.as_object().is_some() => Some(v.clone()),
        Some(_) => {
            return Err(ctx.err(
                RpcErrorCode::InvalidRequest,
                "specimen.origin_metadata must be an object",
            ));
        }
    };
    let payload_val = obj
        .get("payload")
        .ok_or_else(|| ctx.err(RpcErrorCode::InvalidRequest, "specimen.payload is required"))?;
    let payload_obj = req_object(payload_val, "specimen.payload", ctx)?;
    let buf_val = payload_obj.get("buffer").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            "specimen.payload.buffer is required",
        )
    })?;
    let buffer = parse_buffer_ref(buf_val, "specimen.payload.buffer", ctx)?;
    let ser_str = req_str(
        payload_obj,
        "serialization",
        "specimen.payload.serialization",
        ctx,
    )?;
    let serialization = SpecimenSerialization::parse(ser_str).ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("unsupported specimen serialization: {ser_str}"),
        )
    })?;

    match (kind, serialization) {
        (SpecimenKind::Bytes, SpecimenSerialization::Bytes) => {
            if buffer.byte_length != length {
                return Err(ctx.err(
                    RpcErrorCode::InvalidRequest,
                    format!(
                        "bytes specimen length {length} disagrees with buffer byte_length {}",
                        buffer.byte_length
                    ),
                ));
            }
        }
        (SpecimenKind::Utf16Units, SpecimenSerialization::Utf16UnitsLe) => {
            let expected = length.checked_mul(2).ok_or_else(|| {
                ctx.err(
                    RpcErrorCode::ResourceLimit,
                    "utf16-units byte_length overflow",
                )
            })?;
            if buffer.byte_length != expected {
                return Err(ctx.err(
                    RpcErrorCode::InvalidRequest,
                    format!(
                        "utf16-units specimen length {length} disagrees with buffer byte_length {}",
                        buffer.byte_length
                    ),
                ));
            }
        }
        _ => {
            return Err(ctx.err(
                RpcErrorCode::InvalidRequest,
                format!(
                    "specimen kind {} mismatches payload serialization {}",
                    kind.as_str(),
                    serialization.as_str()
                ),
            ));
        }
    }

    Ok(ParsedSpecimen {
        id,
        revision,
        kind,
        length,
        content_digest,
        origin,
        origin_metadata,
        buffer,
        serialization,
    })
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

fn parse_core_budget(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedCoreBudget, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let (input_bytes, _) = req_u64_str(obj, "input_bytes", &format!("{label}.input_bytes"), ctx)?;
    let (output_bytes, _) =
        req_u64_str(obj, "output_bytes", &format!("{label}.output_bytes"), ctx)?;
    let (working_storage_bytes, _) = req_u64_str(
        obj,
        "working_storage_bytes",
        &format!("{label}.working_storage_bytes"),
        ctx,
    )?;
    let (work, _) = req_u64_str(obj, "work", &format!("{label}.work"), ctx)?;
    let optional_work = match obj.get("optional_work") {
        Some(JcsValue::Null) => None,
        Some(_) => {
            Some(req_u64_str(obj, "optional_work", &format!("{label}.optional_work"), ctx)?.0)
        }
        None => {
            return Err(ctx.err(
                RpcErrorCode::InvalidRequest,
                format!("{label}.optional_work must be a u64 string or null"),
            ));
        }
    };
    let optional_storage_bytes = match obj.get("optional_storage_bytes") {
        Some(JcsValue::Null) => None,
        Some(_) => Some(
            req_u64_str(
                obj,
                "optional_storage_bytes",
                &format!("{label}.optional_storage_bytes"),
                ctx,
            )?
            .0,
        ),
        None => {
            return Err(ctx.err(
                RpcErrorCode::InvalidRequest,
                format!("{label}.optional_storage_bytes must be a u64 string or null"),
            ));
        }
    };
    Ok(ParsedCoreBudget {
        input_bytes,
        output_bytes,
        working_storage_bytes,
        work,
        optional_work,
        optional_storage_bytes,
    })
}

fn parse_debug_budget(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedDebugBudget, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let (work, _) = req_u64_str(obj, "work", &format!("{label}.work"), ctx)?;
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
    let events = req_index_usize(obj, "events", &format!("{label}.events"), ctx)?;
    if events > MAX_TRACE_EVENTS {
        return Err(ctx.err(
            RpcErrorCode::ResourceLimit,
            format!("{label}.events ({events}) exceeds cap {MAX_TRACE_EVENTS}"),
        ));
    }
    let page_items = req_index_usize(obj, "page_items", &format!("{label}.page_items"), ctx)?;
    if page_items > MAX_PAGE_ITEMS {
        return Err(ctx.err(
            RpcErrorCode::ResourceLimit,
            format!("{label}.page_items ({page_items}) exceeds cap {MAX_PAGE_ITEMS}"),
        ));
    }
    Ok(ParsedDebugBudget {
        work,
        retained_bytes,
        serialized_bytes,
        events,
        page_items,
    })
}

fn validate_known_str(val: &JcsValue, label: &str, ctx: &ErrorCtx) -> Result<(), RequestError> {
    let obj = req_object(val, label, ctx)?;
    match req_str(obj, "status", &format!("{label}.status"), ctx)? {
        "known" => {
            let _ = req_str(obj, "value", &format!("{label}.value"), ctx)?;
            Ok(())
        }
        "unknown" => {
            let _ = req_str(obj, "reason", &format!("{label}.reason"), ctx)?;
            Ok(())
        }
        other => Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("invalid Known status at {label}: {other}"),
        )),
    }
}

fn validate_known_sha256(val: &JcsValue, label: &str, ctx: &ErrorCtx) -> Result<(), RequestError> {
    let obj = req_object(val, label, ctx)?;
    match req_str(obj, "status", &format!("{label}.status"), ctx)? {
        "known" => {
            let _ = req_sha256_str(obj, "value", &format!("{label}.value"), ctx)?;
            Ok(())
        }
        "unknown" => {
            let _ = req_str(obj, "reason", &format!("{label}.reason"), ctx)?;
            Ok(())
        }
        other => Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("invalid Known status at {label}: {other}"),
        )),
    }
}

fn validate_provider_identity(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<(), RequestError> {
    let obj = req_object(val, label, ctx)?;
    let _ = req_non_empty_str(obj, "id", &format!("{label}.id"), ctx)?;
    let kind = req_str(obj, "kind", &format!("{label}.kind"), ctx)?;
    if !matches!(
        kind,
        "pinned-engine" | "browser-observation" | "imported-evidence"
    ) {
        return Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("unsupported provider kind: {kind}"),
        ));
    }
    let adapter_val = obj.get("adapter").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.adapter is required"),
        )
    })?;
    let adapter = req_object(adapter_val, &format!("{label}.adapter"), ctx)?;
    let _ = req_sha256_str(
        adapter,
        "build_id",
        &format!("{label}.adapter.build_id"),
        ctx,
    )?;
    let _ = req_sha256_str(
        adapter,
        "artifact_sha256",
        &format!("{label}.adapter.artifact_sha256"),
        ctx,
    )?;

    let impl_val = obj.get("implementation").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.implementation is required"),
        )
    })?;
    let imp = req_object(impl_val, &format!("{label}.implementation"), ctx)?;
    let name_val = imp.get("name").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.implementation.name is required"),
        )
    })?;
    validate_known_str(name_val, &format!("{label}.implementation.name"), ctx)?;
    let ver_val = imp.get("version").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.implementation.version is required"),
        )
    })?;
    validate_known_str(ver_val, &format!("{label}.implementation.version"), ctx)?;
    let sha_val = imp.get("artifact_sha256").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.implementation.artifact_sha256 is required"),
        )
    })?;
    validate_known_sha256(
        sha_val,
        &format!("{label}.implementation.artifact_sha256"),
        ctx,
    )?;

    if let Some(ed_val) = obj.get("edition") {
        let ed = req_object(ed_val, &format!("{label}.edition"), ctx)?;
        let _ = req_non_empty_str(ed, "id", &format!("{label}.edition.id"), ctx)?;
        let _ = req_sha256_str(ed, "digest", &format!("{label}.edition.digest"), ctx)?;
    }

    let Some(algs) = obj.get("algorithms").and_then(JcsValue::as_array) else {
        return Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.algorithms must be an array"),
        ));
    };
    for (i, alg_val) in algs.iter().enumerate() {
        let alg = req_object(alg_val, &format!("{label}.algorithms[{i}]"), ctx)?;
        let _ = req_non_empty_str(alg, "id", &format!("{label}.algorithms[{i}].id"), ctx)?;
        let v = alg.get("version").ok_or_else(|| {
            ctx.err(
                RpcErrorCode::InvalidRequest,
                format!("{label}.algorithms[{i}].version is required"),
            )
        })?;
        validate_known_str(v, &format!("{label}.algorithms[{i}].version"), ctx)?;
    }
    Ok(())
}

fn parse_policy_identity(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedPolicyIdentity, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let canonical_document = req_str(
        obj,
        "canonical_document",
        &format!("{label}.canonical_document"),
        ctx,
    )?
    .to_owned();
    let digest = req_sha256_str(obj, "digest", &format!("{label}.digest"), ctx)?;
    let field = match obj.get("field") {
        Some(JcsValue::Null) => None,
        Some(JcsValue::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => {
            return Err(ctx.err(
                RpcErrorCode::InvalidRequest,
                format!("{label}.field must be null or a non-empty string"),
            ));
        }
    };
    let core = req_non_empty_str(obj, "core", &format!("{label}.core"), ctx)?.to_owned();
    let schema = req_non_empty_str(obj, "schema", &format!("{label}.schema"), ctx)?.to_owned();
    let ed_val = obj.get("edition").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.edition is required"),
        )
    })?;
    let ed_obj = req_object(ed_val, &format!("{label}.edition"), ctx)?;
    let edition_id =
        req_non_empty_str(ed_obj, "id", &format!("{label}.edition.id"), ctx)?.to_owned();
    let edition_digest = req_sha256_str(ed_obj, "digest", &format!("{label}.edition.digest"), ctx)?;

    Ok(ParsedPolicyIdentity {
        canonical_document,
        digest,
        field,
        core,
        schema,
        edition_id,
        edition_digest,
    })
}

fn parse_analysis_key(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedAnalysisKey, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let run = req_non_empty_str(obj, "run", &format!("{label}.run"), ctx)?.to_owned();
    let (_, worker_epoch) =
        req_u64_str(obj, "worker_epoch", &format!("{label}.worker_epoch"), ctx)?;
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
    let prov_val = obj.get("provider").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.provider is required"),
        )
    })?;
    validate_provider_identity(prov_val, &format!("{label}.provider"), ctx)?;
    let analysis_options = obj
        .get("analysis_options")
        .ok_or_else(|| {
            ctx.err(
                RpcErrorCode::InvalidRequest,
                format!("{label}.analysis_options is required"),
            )
        })?
        .clone();

    Ok(ParsedAnalysisKey {
        run,
        worker_epoch,
        specimen,
        interpretation,
        analysis_options,
    })
}

fn parse_run_key(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedRunKey, RequestError> {
    let analysis = parse_analysis_key(val, label, ctx)?;
    let obj = req_object(val, label, ctx)?;
    let policy_val = obj.get("policy").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.policy is required"),
        )
    })?;
    let policy = parse_policy_identity(policy_val, &format!("{label}.policy"), ctx)?;
    let budget_val = obj.get("core_budget").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidRequest,
            format!("{label}.core_budget is required"),
        )
    })?;
    let core_budget = parse_core_budget(budget_val, &format!("{label}.core_budget"), ctx)?;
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
        core_budget,
        report_options,
    })
}

fn parse_page_query(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedPageQuery, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let id = req_non_empty_str(obj, "id", &format!("{label}.id"), ctx)?.to_owned();
    let lens = req_non_empty_str(obj, "lens", &format!("{label}.lens"), ctx)?.to_owned();
    let Some(raw_ranges) = obj.get("ranges").and_then(JcsValue::as_array) else {
        return Err(ctx.err(
            RpcErrorCode::InvalidPage,
            format!("{label}.ranges must be an array"),
        ));
    };
    let mut ranges = Vec::new();
    ranges
        .try_reserve_exact(raw_ranges.len())
        .map_err(|_| ctx.err(RpcErrorCode::ResourceLimit, "ranges allocation failed"))?;
    for (i, r) in raw_ranges.iter().enumerate() {
        ranges.push(parse_span(r, &format!("{label}.ranges[{i}]"), ctx)?);
    }
    if let Some(tv) = obj.get("target_value")
        && tv.as_str().is_none_or(str::is_empty)
    {
        return Err(ctx.err(
            RpcErrorCode::InvalidPage,
            format!("{label}.target_value must be a non-empty string"),
        ));
    }
    if obj.get("parameters").is_none() {
        return Err(ctx.err(
            RpcErrorCode::InvalidPage,
            format!("{label}.parameters is required"),
        ));
    }
    Ok(ParsedPageQuery { id, lens, ranges })
}

fn parse_page_ref(
    val: &JcsValue,
    label: &str,
    ctx: &ErrorCtx,
) -> Result<ParsedPageRef, RequestError> {
    let obj = req_object(val, label, ctx)?;
    let id = req_non_empty_str(obj, "id", &format!("{label}.id"), ctx)?.to_owned();
    let run = req_non_empty_str(obj, "run", &format!("{label}.run"), ctx)?.to_owned();
    let kind_str = req_str(obj, "kind", &format!("{label}.kind"), ctx)?;
    let kind = PageKind::parse(kind_str).ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidPage,
            format!("unsupported page kind: {kind_str}"),
        )
    })?;
    let query_val = obj.get("query").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidPage,
            format!("{label}.query is required"),
        )
    })?;
    let query = parse_page_query(query_val, &format!("{label}.query"), ctx)?;
    let snapshot =
        req_non_empty_str(obj, "snapshot", &format!("{label}.snapshot"), ctx)?.to_owned();
    let spec_val = obj.get("specimen").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidPage,
            format!("{label}.specimen is required"),
        )
    })?;
    let specimen = parse_specimen_ref(spec_val, &format!("{label}.specimen"), ctx)?;
    let provider =
        req_non_empty_str(obj, "provider", &format!("{label}.provider"), ctx)?.to_owned();
    let _total_val = obj.get("total").ok_or_else(|| {
        ctx.err(
            RpcErrorCode::InvalidPage,
            format!("{label}.total is required"),
        )
    })?;
    let next = match obj.get("next") {
        None => None,
        Some(_) => Some(req_str(obj, "next", &format!("{label}.next"), ctx)?.to_owned()),
    };
    let (_, worker_epoch) =
        req_u64_str(obj, "worker_epoch", &format!("{label}.worker_epoch"), ctx)?;
    Ok(ParsedPageRef {
        id,
        run,
        kind,
        query,
        snapshot,
        specimen,
        provider,
        next,
        worker_epoch,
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

    let Some(raw_buffers) = root_obj.get("buffers").and_then(JcsValue::as_array) else {
        return Err(ctx.err(
            RpcErrorCode::InvalidRequest,
            "request.buffers must be an array",
        ));
    };
    if raw_buffers.len() > MAX_BUFFERS_PER_ENVELOPE {
        return Err(ctx.err(
            RpcErrorCode::ResourceLimit,
            format!(
                "request.buffers length {} exceeds cap {MAX_BUFFERS_PER_ENVELOPE}",
                raw_buffers.len()
            ),
        ));
    }
    for (i, b) in raw_buffers.iter().enumerate() {
        let _ = parse_buffer_ref(b, &format!("request.buffers[{i}]"), &ctx)?;
    }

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
        "release-specimen" => {
            let spec_val = op_obj.get("specimen").ok_or_else(|| {
                ctx.err(
                    RpcErrorCode::InvalidRequest,
                    "operation.specimen is required",
                )
            })?;
            RequestOp::ReleaseSpecimen(parse_specimen_ref(spec_val, "operation.specimen", &ctx)?)
        }
        "compile-policy" => {
            let document = req_str(op_obj, "document", "operation.document", &ctx)?.to_owned();
            let parse_limits = op_obj
                .get("parse_limits")
                .ok_or_else(|| {
                    ctx.err(
                        RpcErrorCode::InvalidRequest,
                        "operation.parse_limits is required",
                    )
                })?
                .clone();
            RequestOp::CompilePolicy {
                document,
                parse_limits,
            }
        }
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
            let range_val = op_obj.get("range").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.range is required")
            })?;
            let range = parse_span(range_val, "operation.range", &ctx)?;
            let query = req_non_empty_str(op_obj, "query", "operation.query", &ctx)?.to_owned();
            let Some(raw_lenses) = op_obj.get("lenses").and_then(JcsValue::as_array) else {
                return Err(ctx.err(
                    RpcErrorCode::InvalidRequest,
                    "operation.lenses must be an array",
                ));
            };
            let mut lenses = Vec::new();
            lenses
                .try_reserve_exact(raw_lenses.len())
                .map_err(|_| ctx.err(RpcErrorCode::ResourceLimit, "lenses allocation failed"))?;
            for item in raw_lenses {
                let Some(s) = item.as_str().filter(|s| !s.is_empty()) else {
                    return Err(ctx.err(
                        RpcErrorCode::InvalidRequest,
                        "operation.lenses[] must be non-empty strings",
                    ));
                };
                lenses.push(s.to_owned());
            }
            let budget_val = op_obj.get("budget").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.budget is required")
            })?;
            let budget = parse_debug_budget(budget_val, "operation.budget", &ctx)?;
            RequestOp::InspectRange {
                key,
                range,
                query,
                lenses,
                budget,
            }
        }
        "project" => {
            let run_val = op_obj.get("run").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.run is required")
            })?;
            let run = parse_retained_run_ref(run_val, "operation.run", &ctx)?;
            let range_val = op_obj.get("range").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.range is required")
            })?;
            let range = parse_span(range_val, "operation.range", &ctx)?;
            let target = req_non_empty_str(op_obj, "target", "operation.target", &ctx)?.to_owned();
            let dir_str = req_str(op_obj, "direction", "operation.direction", &ctx)?;
            let direction = match dir_str {
                "forward" => ProjectDirection::Forward,
                "backward" => ProjectDirection::Backward,
                other => {
                    return Err(ctx.err(
                        RpcErrorCode::InvalidRequest,
                        format!("unsupported project direction: {other}"),
                    ));
                }
            };
            let budget_val = op_obj.get("budget").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.budget is required")
            })?;
            let budget = parse_debug_budget(budget_val, "operation.budget", &ctx)?;
            RequestOp::Project {
                run,
                range,
                target,
                direction,
                budget,
            }
        }
        "read-value" => {
            let run_val = op_obj.get("run").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.run is required")
            })?;
            let run = parse_retained_run_ref(run_val, "operation.run", &ctx)?;
            let value = req_non_empty_str(op_obj, "value", "operation.value", &ctx)?.to_owned();
            let range_val = op_obj.get("range").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.range is required")
            })?;
            let range = parse_span(range_val, "operation.range", &ctx)?;
            let query = req_non_empty_str(op_obj, "query", "operation.query", &ctx)?.to_owned();
            let budget_val = op_obj.get("budget").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.budget is required")
            })?;
            let budget = parse_debug_budget(budget_val, "operation.budget", &ctx)?;
            RequestOp::ReadValue {
                run,
                value,
                range,
                query,
                budget,
            }
        }
        "page" => {
            let run_val = op_obj.get("run").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.run is required")
            })?;
            let run = parse_retained_run_ref(run_val, "operation.run", &ctx)?;
            let ref_val = op_obj.get("reference").ok_or_else(|| {
                ctx.err(
                    RpcErrorCode::InvalidRequest,
                    "operation.reference is required",
                )
            })?;
            let reference = parse_page_ref(ref_val, "operation.reference", &ctx)?;
            let budget_val = op_obj.get("budget").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.budget is required")
            })?;
            let budget = parse_debug_budget(budget_val, "operation.budget", &ctx)?;
            RequestOp::Page {
                run,
                reference,
                budget,
            }
        }
        "release-run" => {
            let run_val = op_obj.get("run").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.run is required")
            })?;
            let run = parse_retained_run_ref(run_val, "operation.run", &ctx)?;
            RequestOp::ReleaseRun { run }
        }
        "reenter-accepted-as-decoded-text" => {
            let key_val = op_obj.get("key").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.key is required")
            })?;
            let key = parse_run_key(key_val, "operation.key", &ctx)?;
            let acc_val = op_obj.get("accepted_run").ok_or_else(|| {
                ctx.err(
                    RpcErrorCode::InvalidRequest,
                    "operation.accepted_run is required",
                )
            })?;
            let accepted_run = parse_retained_run_ref(acc_val, "operation.accepted_run", &ctx)?;
            RequestOp::ReenterAcceptedAsDecodedText { key, accepted_run }
        }
        "diagnose" => {
            let key_val = op_obj.get("key").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.key is required")
            })?;
            let key = parse_run_key(key_val, "operation.key", &ctx)?;
            let primary_val = op_obj.get("primary_run").ok_or_else(|| {
                ctx.err(
                    RpcErrorCode::InvalidRequest,
                    "operation.primary_run is required",
                )
            })?;
            let primary_run = parse_retained_run_ref(primary_val, "operation.primary_run", &ctx)?;
            let budget_val = op_obj.get("budget").ok_or_else(|| {
                ctx.err(RpcErrorCode::InvalidRequest, "operation.budget is required")
            })?;
            let budget = parse_debug_budget(budget_val, "operation.budget", &ctx)?;
            let ek_arr = op_obj
                .get("event_kinds")
                .and_then(|v| v.as_array())
                .ok_or_else(|| {
                    ctx.err(
                        RpcErrorCode::InvalidRequest,
                        "operation.event_kinds must be an array",
                    )
                })?;
            let mut event_kinds = Vec::new();
            event_kinds.try_reserve_exact(ek_arr.len()).map_err(|_| {
                ctx.err(RpcErrorCode::ResourceLimit, "event_kinds allocation failed")
            })?;
            for (idx, item) in ek_arr.iter().enumerate() {
                let Some(s) = item.as_str() else {
                    return Err(ctx.err(
                        RpcErrorCode::InvalidRequest,
                        format!("operation.event_kinds[{idx}] must be a string"),
                    ));
                };
                if s.is_empty() {
                    return Err(ctx.err(
                        RpcErrorCode::InvalidRequest,
                        format!("operation.event_kinds[{idx}] must be non-empty"),
                    ));
                }
                event_kinds.push(s.to_owned());
            }
            RequestOp::Diagnose {
                key,
                primary_run,
                budget,
                event_kinds,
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
        "{{\"family\":\"{PROTOCOL_FAMILY}\",\"major\":{PROTOCOL_MAJOR},\"minor\":{PROTOCOL_MINOR},\"required_extensions\":[]}}"
    )
}

pub(crate) fn write_jcs_value(out: &mut FallibleString, val: &JcsValue) -> fmt::Result {
    val.write_canonical(out)
}

pub(crate) fn write_known_str(
    out: &mut FallibleString,
    val: Option<&str>,
    reason: &str,
) -> fmt::Result {
    match val {
        Some(v) => {
            out.write_str("{\"status\":\"known\",\"value\":")?;
            write_str(out, v)?;
            out.write_char('}')
        }
        None => {
            out.write_str("{\"reason\":")?;
            write_str(out, reason)?;
            out.write_str(",\"status\":\"unknown\"}")
        }
    }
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

pub(crate) fn write_anchor(
    out: &mut FallibleString,
    value: &str,
    space: &str,
    offset: u64,
    affinity: &str,
) -> fmt::Result {
    out.write_str("{\"affinity\":")?;
    write_str(out, affinity)?;
    write!(out, ",\"offset\":{offset},\"space\":")?;
    write_str(out, space)?;
    out.write_str(",\"value\":")?;
    write_str(out, value)?;
    out.write_char('}')
}

pub(crate) fn write_buffer_ref(
    out: &mut FallibleString,
    id: &str,
    byte_length: usize,
    sha256: Option<&str>,
    worker_epoch: Option<&str>,
) -> fmt::Result {
    write!(out, "{{\"byte_length\":{byte_length},\"id\":")?;
    write_str(out, id)?;
    match worker_epoch {
        None => out.write_str(",\"residency\":\"host-copy\"")?,
        Some(epoch) => {
            out.write_str(",\"residency\":\"worker-handle\",\"worker_epoch\":")?;
            write_str(out, epoch)?;
        }
    }
    if let Some(digest) = sha256 {
        out.write_str(",\"sha256\":")?;
        write_str(out, digest)?;
    }
    out.write_char('}')
}

pub(crate) fn write_specimen_json(
    out: &mut FallibleString,
    id: &str,
    revision: &str,
    kind: SpecimenKind,
    length: usize,
    content_digest: Option<&str>,
    origin: SpecimenOrigin,
    origin_metadata: Option<&JcsValue>,
    buffer: &ParsedBufferRef,
    serialization: SpecimenSerialization,
) -> fmt::Result {
    out.write_char('{')?;
    if let Some(digest) = content_digest {
        out.write_str("\"content_digest\":")?;
        write_str(out, digest)?;
        out.write_char(',')?;
    }
    out.write_str("\"id\":")?;
    write_str(out, id)?;
    out.write_str(",\"kind\":")?;
    write_str(out, kind.as_str())?;
    write!(out, ",\"length\":{length},\"origin\":")?;
    write_str(out, origin.as_str())?;
    if let Some(meta) = origin_metadata {
        out.write_str(",\"origin_metadata\":")?;
        write_jcs_value(out, meta)?;
    }
    out.write_str(",\"payload\":{\"buffer\":")?;
    let epoch = match &buffer.residency {
        BufferResidency::HostCopy => None,
        BufferResidency::WorkerHandle { worker_epoch } => Some(worker_epoch.as_str()),
    };
    write_buffer_ref(
        out,
        &buffer.id,
        buffer.byte_length,
        buffer.sha256.as_deref(),
        epoch,
    )?;
    out.write_str(",\"serialization\":")?;
    write_str(out, serialization.as_str())?;
    out.write_str("},\"revision\":")?;
    write_str(out, revision)?;
    out.write_char('}')
}

pub(crate) fn serialize_error_response(err: &RequestError) -> Result<String, ()> {
    let mut out = FallibleString::new();
    let res = (|| -> fmt::Result {
        out.write_str("{\"buffers\":[],\"evidence_records\":[],\"error\":{\"code\":")?;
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

pub(crate) fn finalize_serialized_page_json(
    coverage_id: &str,
    items_json: &str,
    ref_json: &str,
    max_bytes: usize,
) -> Result<String, (&'static str, String)> {
    let mut prefix = FallibleString::new();
    let prefix_res = (|| -> fmt::Result {
        prefix.write_str("{\"coverage\":")?;
        write_str(&mut prefix, coverage_id)?;
        prefix.write_str(",\"items\":[")?;
        prefix.write_str(items_json)?;
        prefix.write_str("],\"reference\":")?;
        prefix.write_str(ref_json)?;
        prefix.write_str(",\"serialized_bytes\":\"")
    })();
    if prefix_res.is_err() {
        return Err((
            "resource-limit",
            "allocation failed building serialized page".to_owned(),
        ));
    }
    let suffix = "\"}";
    let base_len = prefix.len().saturating_add(suffix.len());
    let mut est_digits = 1usize;
    let mut total_bytes = base_len.saturating_add(est_digits);
    for _ in 0..5 {
        est_digits = total_bytes.to_string().len();
        total_bytes = base_len.saturating_add(est_digits);
    }

    let mut page_out = FallibleString::new();
    let page_res = (|| -> fmt::Result {
        page_out.write_str(prefix.as_str())?;
        write!(page_out, "{total_bytes}")?;
        page_out.write_str(suffix)
    })();
    if page_res.is_err() {
        return Err((
            "resource-limit",
            "allocation failed finalizing serialized page".to_owned(),
        ));
    }
    if page_out.len() > max_bytes {
        return Err((
            "resource-limit",
            format!(
                "serialized page ({}) exceeds serialized_bytes cap ({max_bytes}) (budget-exceeded)",
                page_out.len()
            ),
        ));
    }
    Ok(page_out.into_string())
}
