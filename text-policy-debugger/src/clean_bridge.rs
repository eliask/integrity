#![forbid(unsafe_code)]
//! The `clean` operation: a recipe of transforms over a registered specimen, then admission of
//! the whole proposed text under the policy. Nothing is retained: the reply carries the text, in
//! a buffer, with its changes in the shared record form and, when the policy refuses the text,
//! the refusal and the checks it left unrun.

use std::collections::BTreeSet;
use std::fmt::{self, Write as _};

use text_policy::changes::{self, ChangesError};
use text_policy::transform::{self, Recipe, TransformError};
use text_policy::{Input, Options, Policy};

use crate::codec::{
    FallibleString, MAX_FRAME_BYTES, ParsedAnalysisKey, ParsedRequest, RequestError, RpcErrorCode,
    write_buffer_ref, write_str,
};
use crate::ops::{
    EngineReply, OutboundBuffer, grouped, operation_error, write_checks_not_run, write_described,
    write_interpretation_json, write_ok_envelope_prefix,
};
use crate::records::{self, Style};

/// The characters of each kept change, removed and inserted, the reply names, counted from the
/// start of each.
const NAMED_PER_CHANGE: usize = 8;

/// What `clean` was asked to do, besides its input.
pub(crate) struct CleanRequest<'r> {
    pub(crate) key: &'r ParsedAnalysisKey,
    pub(crate) policy: &'r Policy,
    pub(crate) recipe: &'r str,
    pub(crate) options: &'r Options,
    pub(crate) shown: usize,
}

/// Clean `input` and answer with the text, its changes and the policy's decision.
pub(crate) fn clean_reply(
    req: &ParsedRequest,
    clean: &CleanRequest<'_>,
    input: Input<'_>,
) -> Result<EngineReply, RequestError> {
    let error = |code, message: String| {
        RequestError::new(
            &req.request_id,
            &req.worker_epoch,
            req.op_name,
            code,
            message,
        )
    };
    let recipe: Recipe = clean.recipe.parse().map_err(|err| {
        error(
            RpcErrorCode::InvalidRequest,
            format!("operation.key.recipe is not a recipe: {err}"),
        )
    })?;
    let options = clean.options;
    let cleaned =
        transform::clean(&recipe, clean.policy, input, options).map_err(|err| match err {
            TransformError::InvalidEncoding(..) => error(
                RpcErrorCode::InvalidValue,
                "Not checked: this text is not valid in its encoding, so nothing was cleaned."
                    .to_owned(),
            ),
            TransformError::Unavailable { operation } => error(
                RpcErrorCode::UnsupportedCapability,
                format!(
                    "Not checked: {} needs Unicode data this debugger lacks for edition {}.",
                    recipe
                        .operations()
                        .get(operation)
                        .map_or("an operation", |op| op.name()),
                    recipe.edition().id()
                ),
            ),
            TransformError::Operation(err) => operation_error(req, err, input),
            _ => error(RpcErrorCode::InvalidRequest, format!("Not checked: {err}.")),
        })?;
    let changes = match changes::cleaned_changes(&cleaned, options) {
        Some(accepted) => accepted,
        None => changes::proposed_changes(cleaned.transformed(), options),
    }
    .map_err(|err| match err {
        ChangesError::Operation(err) => operation_error(req, err, input),
        _ => error(
            RpcErrorCode::InternalError,
            "Not checked: the changes did not give the cleaned text.".to_owned(),
        ),
    })?;
    let text = cleaned
        .accepted()
        .map_or(cleaned.transformed().as_str(), |accepted| accepted.as_str());

    let alloc_failed = || {
        error(
            RpcErrorCode::ResourceLimit,
            "Not checked: memory ran out while writing the cleaned text.".to_owned(),
        )
    };
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(text.len())
        .map_err(|_| alloc_failed())?;
    bytes.extend_from_slice(text.as_bytes());
    let buffer_id = format!("buf-{}-cleaned", clean.key.run);

    // The characters the kept changes remove or insert that are not plain ASCII, so the page can
    // name each without a table of its own.
    let mut named = BTreeSet::new();
    for change in changes.iter().take(clean.shown) {
        let first = |s: &str| {
            s.chars()
                .take(NAMED_PER_CHANGE)
                .filter(|c| !(c.is_ascii_graphic() || *c == ' '))
                .collect::<Vec<_>>()
        };
        named.extend(first(change.removed()));
        named.extend(first(change.replacement()));
    }

    let style = Style {
        edition: clean.policy.edition(),
        ascii: false,
    };
    let mut out = FallibleString::new();
    let written = (|| -> fmt::Result {
        write_ok_envelope_prefix(req, &mut out)?;
        out.write_str("{\"key\":{\"interpretation\":")?;
        write_interpretation_json(clean.key.interpretation, &mut out)?;
        out.write_str(",\"policy\":")?;
        write_str(&mut out, clean.policy.as_str())?;
        out.write_str(",\"recipe\":")?;
        write_str(&mut out, clean.recipe)?;
        out.write_str(",\"run\":")?;
        write_str(&mut out, &clean.key.run)?;
        out.write_str(",\"specimen\":{\"id\":")?;
        write_str(&mut out, &clean.key.specimen.id)?;
        out.write_str(",\"revision\":")?;
        write_str(&mut out, &clean.key.specimen.revision)?;
        out.write_str("}},\"op\":\"clean\",\"result\":{\"changes\":")?;
        records::changes_kept(&mut out, style, &changes, clean.shown)?;
        if let Some(refused) = cleaned.refused() {
            out.write_str(",\"checks_not_run\":")?;
            write_checks_not_run(&mut out, refused.checks_not_run(clean.policy))?;
        }
        out.write_str(",\"consumed_signature\":")?;
        match cleaned.transformed().consumed_signature() {
            Some(range) => write!(out, "[{},{}]", range.start, range.end)?,
            None => out.write_str("null")?,
        }
        // The refusal's findings in the library's words, quoting the cleaned text it read.
        if let Some(refused) = cleaned.refused() {
            out.write_str(",\"described\":")?;
            write_described(
                &mut out,
                style,
                refused,
                Input::Str(cleaned.transformed().as_str()),
            )?;
        }
        out.write_str(",\"kind\":")?;
        out.write_str(if cleaned.accepted().is_some() {
            "\"accepted\""
        } else {
            "\"refused\""
        })?;
        out.write_str(",\"names\":[")?;
        for (i, &scalar) in named.iter().enumerate() {
            if i > 0 {
                out.write_char(',')?;
            }
            out.write_str("{\"name\":")?;
            records::scalar_name(&mut out, style.edition, scalar)?;
            write!(out, ",\"scalar\":{}}}", u32::from(scalar))?;
        }
        out.write_char(']')?;
        if let Some(refused) = cleaned.refused() {
            out.write_str(",\"refusal\":")?;
            records::refusal(&mut out, style, refused)?;
        }
        out.write_str(",\"text\":{\"buffer\":")?;
        write_buffer_ref(&mut out, &buffer_id, bytes.len())?;
        out.write_str("}}}}")
    })();
    if written.is_err() {
        return Err(alloc_failed());
    }
    // A reply past the frame cap would be refused whole; say which cap, in the reader's words.
    if out.len() > MAX_FRAME_BYTES {
        return Err(error(
            RpcErrorCode::ResourceLimit,
            format!(
                "Not checked: the list of changes is longer than the debugger's {}-byte reply cap.",
                grouped(u64::try_from(MAX_FRAME_BYTES).unwrap_or(u64::MAX))
            ),
        ));
    }
    Ok(EngineReply {
        json: out.into_string(),
        buffers: vec![OutboundBuffer {
            id: buffer_id,
            bytes,
        }],
    })
}
