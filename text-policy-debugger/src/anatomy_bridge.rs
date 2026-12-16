#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};
use std::mem::size_of;

use bounded_unicode::{
    DecodePrefixOutcome, Meter, NormalizationError, RawSource, ScalarClasses, ScalarName,
    WorkBudget, WorkExhausted, grapheme::InvalidCluster, observe_verified_prefix,
};
use text_policy::Edition;

use crate::catalogue::{ProviderConfig, write_provider_identity};
use crate::codec::{
    ByteEncoding, FallibleString, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, ParsedAnalysisKey,
    ParsedDebugBudget, ParsedInterpretation, ParsedSpan, finalize_serialized_page_json,
    write_schema, write_span, write_str,
};

#[derive(Clone, Debug)]
pub(crate) enum SpecimenPayload {
    Bytes(Vec<u8>),
    Utf16Units(Vec<u16>),
}

impl SpecimenPayload {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Bytes(b) => b.len(),
            Self::Utf16Units(u) => u.len(),
        }
    }

    pub(crate) fn byte_len(&self) -> usize {
        match self {
            Self::Bytes(b) => b.len(),
            Self::Utf16Units(u) => u.len().saturating_mul(2),
        }
    }

    pub(crate) fn slice_raw_bytes(&self, start: usize, end: usize) -> Option<Vec<u8>> {
        match self {
            Self::Bytes(b) => b.get(start..end).map(|s| s.to_vec()),
            Self::Utf16Units(_) => None,
        }
    }

    pub(crate) fn slice_raw_u16(&self, start: usize, end: usize) -> Option<Vec<u16>> {
        match self {
            Self::Utf16Units(u) => u.get(start..end).map(|s| s.to_vec()),
            Self::Bytes(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum CompactTokenKind {
    Scalar {
        scalar: char,
        changes_under_nfc: bool,
    },
    InvalidUnit {
        is_byte: bool,
        raw_units: Vec<u32>,
        reason: &'static str,
    },
    Unexamined {
        reason: &'static str,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct CompactAnatomyToken {
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) kind: CompactTokenKind,
}

#[derive(Clone, Debug)]
pub(crate) struct GraphemeSpanRecord {
    pub(crate) index: u64,
    pub(crate) orig_start: u64,
    pub(crate) orig_end: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct RetainedAnatomy {
    pub(crate) edition: Edition,
    pub(crate) run_id: String,
    pub(crate) worker_epoch: String,
    pub(crate) specimen_id: String,
    pub(crate) specimen_rev: String,
    pub(crate) snapshot_id: String,
    pub(crate) orig_val_id: String,
    pub(crate) orig_space_id: String,
    pub(crate) orig_unit: &'static str,
    pub(crate) orig_encoding: Option<&'static str>,
    pub(crate) orig_length: usize,
    pub(crate) grapheme_space_id: String,
    pub(crate) tokens: Vec<CompactAnatomyToken>,
    pub(crate) graphemes: Vec<GraphemeSpanRecord>,
    pub(crate) decode_complete: bool,
    pub(crate) grapheme_complete: bool,
    pub(crate) nfc_complete: bool,
    pub(crate) valid_prefix_end: usize,
    pub(crate) stop_reason: Option<String>,
    pub(crate) work_used: u64,
    pub(crate) retained_bytes: u64,
}

#[derive(Clone, Copy, Debug)]
enum BridgeMeterErr {
    WorkExhausted,
    RetainedExhausted,
    InvalidCluster,
    Normalization,
}

impl From<WorkExhausted> for BridgeMeterErr {
    fn from(_: WorkExhausted) -> Self {
        Self::WorkExhausted
    }
}

impl From<InvalidCluster> for BridgeMeterErr {
    fn from(_: InvalidCluster) -> Self {
        Self::InvalidCluster
    }
}

impl From<NormalizationError> for BridgeMeterErr {
    fn from(_: NormalizationError) -> Self {
        Self::Normalization
    }
}

struct BridgeMeter {
    budget: WorkBudget,
}

impl BridgeMeter {
    const fn new(limit: u64) -> Self {
        Self {
            budget: WorkBudget::new(limit),
        }
    }
}

impl Meter for BridgeMeter {
    type Error = BridgeMeterErr;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
        self.budget.charge(units).map_err(BridgeMeterErr::from)
    }
}

#[derive(Clone, Copy)]
struct ScalarOffsetMap {
    utf8_start: usize,
    utf8_end: usize,
    orig_start: u64,
    orig_end: u64,
    token_index: usize,
}

fn map_utf8_range_to_orig(
    offsets: &[ScalarOffsetMap],
    utf8_start: usize,
    utf8_end: usize,
) -> Option<(u64, u64)> {
    let first_idx = offsets.partition_point(|e| e.utf8_end <= utf8_start);
    let last_idx = offsets.partition_point(|e| e.utf8_start < utf8_end);
    let first = offsets.get(first_idx)?;
    let last = last_idx.checked_sub(1).and_then(|i| offsets.get(i))?;
    Some((first.orig_start, last.orig_end))
}

pub(crate) fn analyze_anatomy(
    payload: &SpecimenPayload,
    key: &ParsedAnalysisKey,
    req_range: &ParsedSpan,
    budget: &ParsedDebugBudget,
    edition: Edition,
    snapshot_id: String,
    orig_val_id: String,
    orig_space_id: String,
) -> Result<RetainedAnatomy, (&'static str, String)> {
    let resume_malformed = match key
        .analysis_options
        .as_object()
        .and_then(|o| o.get("display_scan"))
    {
        None => false,
        Some(v) if v.as_str() == Some("resume-malformed") => true,
        Some(_) => {
            return Err((
                "invalid-request",
                "unsupported analysis_options.display_scan".to_owned(),
            ));
        }
    };

    let (orig_unit, orig_encoding, check_decoded_utf16_only) = match (payload, key.interpretation) {
        (SpecimenPayload::Bytes(_), ParsedInterpretation::RawBytes { encoding }) => {
            ("byte", Some(encoding.as_str()), false)
        }
        (SpecimenPayload::Bytes(b), ParsedInterpretation::DecodedText) => {
            if std::str::from_utf8(b).is_err() {
                return Err((
                    "invalid-value",
                    "decoded-text interpretation requires valid UTF-8 bytes".to_owned(),
                ));
            }
            ("byte", Some("utf-8"), false)
        }
        (SpecimenPayload::Utf16Units(_), ParsedInterpretation::NativeUtf16) => {
            ("utf16-unit", None, false)
        }
        (SpecimenPayload::Utf16Units(_), ParsedInterpretation::DecodedText) => {
            ("utf16-unit", None, true)
        }
        _ => {
            return Err((
                "invalid-request",
                "interpretation kind does not match specimen storage kind".to_owned(),
            ));
        }
    };

    if check_decoded_utf16_only && let SpecimenPayload::Utf16Units(u) = payload {
        let mut unlimited = WorkBudget::new(u64::MAX);
        match observe_verified_prefix(RawSource::utf16_units(u), &mut unlimited, |_, _| {
            Ok::<(), WorkExhausted>(())
        }) {
            Ok(DecodePrefixOutcome::Complete { .. }) => {}
            _ => {
                return Err((
                    "invalid-value",
                    "decoded-text interpretation requires valid UTF-16 units without unpaired surrogates".to_owned(),
                ));
            }
        }
    }

    let mut meter = BridgeMeter::new(budget.work);
    let mut tokens = Vec::<CompactAnatomyToken>::new();
    let mut scalar_offsets = Vec::<ScalarOffsetMap>::new();
    let mut valid_runs = Vec::<(usize, usize)>::new();
    let mut decoded_utf8 = String::new();
    let mut retained_bytes: u64 = 0;

    let token_stride = u64::try_from(size_of::<CompactAnatomyToken>()).unwrap_or(64);
    let map_stride = u64::try_from(size_of::<ScalarOffsetMap>()).unwrap_or(40);
    let total_len = payload.len();

    let (start_cursor, scan_limit) = if resume_malformed {
        let s = usize::try_from(req_range.start).unwrap_or(0).min(total_len);
        let e = usize::try_from(req_range.end)
            .unwrap_or(total_len)
            .min(total_len);
        (s, e.max(s))
    } else {
        (0, total_len)
    };
    let mut cursor = start_cursor;
    let mut last_orig_end = start_cursor;
    let mut first_valid_prefix_end: Option<usize> = None;
    let mut stop_reason: Option<String> = None;
    let mut hit_budget = false;

    while cursor < scan_limit {
        let raw_source = match (payload, key.interpretation) {
            (SpecimenPayload::Bytes(b), ParsedInterpretation::RawBytes { encoding }) => {
                let tail = b.get(cursor..scan_limit).unwrap_or(&[]);
                match encoding {
                    ByteEncoding::Utf8 => RawSource::utf8(tail),
                    ByteEncoding::Utf16Le => RawSource::utf16_le(tail),
                    ByteEncoding::Utf16Be => RawSource::utf16_be(tail),
                }
            }
            (SpecimenPayload::Bytes(b), ParsedInterpretation::DecodedText) => {
                RawSource::utf8(b.get(cursor..scan_limit).unwrap_or(&[]))
            }
            (SpecimenPayload::Utf16Units(u), _) => {
                RawSource::utf16_units(u.get(cursor..scan_limit).unwrap_or(&[]))
            }
            _ => break,
        };

        let run_utf8_start = decoded_utf8.len();
        let decode_res = observe_verified_prefix(raw_source, &mut meter, |ds, _| {
            let next_bytes = retained_bytes
                .saturating_add(token_stride)
                .saturating_add(map_stride)
                .saturating_add(u64::try_from(ds.scalar.len_utf8()).unwrap_or(4));
            if next_bytes > budget.retained_bytes {
                return Err(BridgeMeterErr::RetainedExhausted);
            }
            let utf8_start = decoded_utf8.len();
            if decoded_utf8.try_reserve(ds.scalar.len_utf8()).is_err() {
                return Err(BridgeMeterErr::RetainedExhausted);
            }
            decoded_utf8.push(ds.scalar);
            let utf8_end = decoded_utf8.len();

            let abs_start = cursor.saturating_add(ds.start);
            let abs_end = cursor.saturating_add(ds.end);
            let orig_start = u64::try_from(abs_start).unwrap_or(u64::MAX);
            let orig_end = u64::try_from(abs_end).unwrap_or(u64::MAX);
            let token_index = tokens.len();

            if tokens.try_reserve(1).is_err() || scalar_offsets.try_reserve(1).is_err() {
                return Err(BridgeMeterErr::RetainedExhausted);
            }
            tokens.push(CompactAnatomyToken {
                start: orig_start,
                end: orig_end,
                kind: CompactTokenKind::Scalar {
                    scalar: ds.scalar,
                    changes_under_nfc: false,
                },
            });
            scalar_offsets.push(ScalarOffsetMap {
                utf8_start,
                utf8_end,
                orig_start,
                orig_end,
                token_index,
            });
            retained_bytes = next_bytes;
            last_orig_end = abs_end;
            Ok(())
        });

        if decoded_utf8.len() > run_utf8_start {
            valid_runs.push((run_utf8_start, decoded_utf8.len()));
        }

        match decode_res {
            Ok(DecodePrefixOutcome::Complete { consumed }) => {
                cursor = cursor.saturating_add(consumed);
                last_orig_end = cursor;
                break;
            }
            Ok(DecodePrefixOutcome::Invalid {
                valid_prefix_end,
                failure,
            }) => {
                let abs_prefix_end = cursor.saturating_add(valid_prefix_end);
                let abs_start = cursor.saturating_add(failure.start);
                let abs_end = cursor.saturating_add(failure.end);
                if first_valid_prefix_end.is_none() {
                    first_valid_prefix_end = Some(abs_prefix_end);
                    stop_reason = Some(failure.reason.as_str().to_owned());
                }

                let (is_byte, raw_units): (bool, Vec<u32>) = match payload {
                    SpecimenPayload::Bytes(_) => (
                        true,
                        payload
                            .slice_raw_bytes(abs_start, abs_end)
                            .unwrap_or_default()
                            .into_iter()
                            .map(u32::from)
                            .collect(),
                    ),
                    SpecimenPayload::Utf16Units(_) => (
                        false,
                        payload
                            .slice_raw_u16(abs_start, abs_end)
                            .unwrap_or_default()
                            .into_iter()
                            .map(u32::from)
                            .collect(),
                    ),
                };

                let invalid_cost = token_stride
                    .saturating_add(u64::try_from(raw_units.len().saturating_mul(4)).unwrap_or(0));
                let next_bytes = retained_bytes.saturating_add(invalid_cost);
                if next_bytes > budget.retained_bytes {
                    tokens.try_reserve(1).map_err(|_| {
                        (
                            "resource-limit",
                            "allocation failed recording unexamined anatomy token".to_owned(),
                        )
                    })?;
                    tokens.push(CompactAnatomyToken {
                        start: u64::try_from(abs_start).unwrap_or(u64::MAX),
                        end: u64::try_from(scan_limit).unwrap_or(u64::MAX),
                        kind: CompactTokenKind::Unexamined {
                            reason: "debug-budget-retained-bytes-exhausted",
                        },
                    });
                    if stop_reason.is_none() {
                        stop_reason = Some("debug budget retained_bytes exhausted".to_owned());
                    }
                    hit_budget = true;
                    break;
                }
                retained_bytes = next_bytes;

                tokens.try_reserve(2).map_err(|_| {
                    (
                        "resource-limit",
                        "allocation failed recording anatomy stop tokens".to_owned(),
                    )
                })?;
                tokens.push(CompactAnatomyToken {
                    start: u64::try_from(abs_start).unwrap_or(u64::MAX),
                    end: u64::try_from(abs_end).unwrap_or(u64::MAX),
                    kind: CompactTokenKind::InvalidUnit {
                        is_byte,
                        raw_units,
                        reason: failure.reason.as_str(),
                    },
                });
                last_orig_end = abs_end;

                if !resume_malformed {
                    if abs_end < scan_limit {
                        tokens.push(CompactAnatomyToken {
                            start: u64::try_from(abs_end).unwrap_or(u64::MAX),
                            end: u64::try_from(scan_limit).unwrap_or(u64::MAX),
                            kind: CompactTokenKind::Unexamined {
                                reason: "after-malformed-stop",
                            },
                        });
                    }
                    break;
                }

                if abs_end <= cursor {
                    break;
                }
                cursor = abs_end;
            }
            Err(BridgeMeterErr::WorkExhausted) => {
                if last_orig_end < scan_limit {
                    tokens.try_reserve(1).map_err(|_| {
                        (
                            "resource-limit",
                            "allocation failed recording unexamined anatomy token".to_owned(),
                        )
                    })?;
                    tokens.push(CompactAnatomyToken {
                        start: u64::try_from(last_orig_end).unwrap_or(u64::MAX),
                        end: u64::try_from(scan_limit).unwrap_or(u64::MAX),
                        kind: CompactTokenKind::Unexamined {
                            reason: "debug-budget-work-exhausted",
                        },
                    });
                }
                if stop_reason.is_none() {
                    stop_reason = Some("debug budget work exhausted".to_owned());
                }
                hit_budget = true;
                break;
            }
            Err(BridgeMeterErr::RetainedExhausted) => {
                if last_orig_end < scan_limit {
                    tokens.try_reserve(1).map_err(|_| {
                        (
                            "resource-limit",
                            "allocation failed recording unexamined anatomy token".to_owned(),
                        )
                    })?;
                    tokens.push(CompactAnatomyToken {
                        start: u64::try_from(last_orig_end).unwrap_or(u64::MAX),
                        end: u64::try_from(scan_limit).unwrap_or(u64::MAX),
                        kind: CompactTokenKind::Unexamined {
                            reason: "debug-budget-retained-bytes-exhausted",
                        },
                    });
                }
                if stop_reason.is_none() {
                    stop_reason = Some("debug budget retained_bytes exhausted".to_owned());
                }
                hit_budget = true;
                break;
            }
            Err(_) => {
                if stop_reason.is_none() {
                    stop_reason = Some("decode interrupted".to_owned());
                }
                hit_budget = true;
                break;
            }
        }
    }

    let decode_complete =
        first_valid_prefix_end.is_none() && !hit_budget && last_orig_end == scan_limit;
    let valid_prefix_end = first_valid_prefix_end.unwrap_or(last_orig_end);

    let mut graphemes = Vec::<GraphemeSpanRecord>::new();
    let grapheme_stride = u64::try_from(size_of::<GraphemeSpanRecord>()).unwrap_or(24);
    let mut grapheme_complete = decode_complete;

    for (idx, &(run_start, run_end)) in valid_runs.iter().enumerate() {
        let Some(run_slice) = decoded_utf8.get(run_start..run_end) else {
            continue;
        };
        let is_last_run = idx.saturating_add(1) == valid_runs.len();
        let segment_complete = if is_last_run && first_valid_prefix_end.is_none() {
            decode_complete
        } else {
            true
        };
        let mut next_idx = u64::try_from(graphemes.len()).unwrap_or(0);
        let g_res = edition.grapheme_clusters(
            run_slice,
            segment_complete,
            &mut meter,
            |offset, cluster, _| {
                let next_bytes = retained_bytes.saturating_add(grapheme_stride);
                if next_bytes > budget.retained_bytes {
                    return Err(BridgeMeterErr::RetainedExhausted);
                }
                let u8_start = run_start.saturating_add(offset);
                let u8_end = u8_start.saturating_add(cluster.len());
                if let Some((orig_start, orig_end)) =
                    map_utf8_range_to_orig(&scalar_offsets, u8_start, u8_end)
                {
                    if graphemes.try_reserve(1).is_err() {
                        return Err(BridgeMeterErr::RetainedExhausted);
                    }
                    graphemes.push(GraphemeSpanRecord {
                        index: next_idx,
                        orig_start,
                        orig_end,
                    });
                    next_idx = next_idx.saturating_add(1);
                    retained_bytes = next_bytes;
                }
                Ok(())
            },
        );
        if g_res.is_err() {
            grapheme_complete = false;
            if stop_reason.is_none() {
                stop_reason = Some("grapheme segmentation interrupted by debug budget".to_owned());
            }
            break;
        }
    }

    let mut nfc_complete = decode_complete;
    for (idx, &(run_start, run_end)) in valid_runs.iter().enumerate() {
        let Some(run_slice) = decoded_utf8.get(run_start..run_end) else {
            continue;
        };
        let is_last_run = idx.saturating_add(1) == valid_runs.len();
        let segment_complete = if is_last_run && first_valid_prefix_end.is_none() {
            decode_complete
        } else {
            true
        };
        let n_res =
            edition.normalization_changes(run_slice, segment_complete, &mut meter, |chg, _| {
                let seg_start = run_start.saturating_add(chg.start());
                let seg_end = seg_start.saturating_add(chg.source().len());
                let first = scalar_offsets.partition_point(|e| e.utf8_end <= seg_start);
                let last = scalar_offsets.partition_point(|e| e.utf8_start < seg_end);
                if let Some(slice) = scalar_offsets.get(first..last) {
                    for entry in slice {
                        if let Some(tok) = tokens.get_mut(entry.token_index)
                            && let CompactTokenKind::Scalar {
                                changes_under_nfc, ..
                            } = &mut tok.kind
                        {
                            *changes_under_nfc = true;
                        }
                    }
                }
                Ok(())
            });
        if n_res.is_err() {
            nfc_complete = false;
            break;
        }
    }

    let work_used = meter.budget.consumed();
    let grapheme_space_id = format!("space-{}-grapheme", key.run);

    Ok(RetainedAnatomy {
        edition,
        run_id: key.run.clone(),
        worker_epoch: key.worker_epoch.clone(),
        specimen_id: key.specimen.id.clone(),
        specimen_rev: key.specimen.revision.clone(),
        snapshot_id,
        orig_val_id,
        orig_space_id,
        orig_unit,
        orig_encoding,
        orig_length: total_len,
        grapheme_space_id,
        tokens,
        graphemes,
        decode_complete,
        grapheme_complete,
        nfc_complete,
        valid_prefix_end,
        stop_reason,
        work_used,
        retained_bytes,
    })
}

fn write_scalar_name_prop(
    edition: Edition,
    scalar: char,
    ev_id: &str,
    out: &mut FallibleString,
) -> fmt::Result {
    out.write_str("{\"id\":\"name\",\"value\":")?;
    match edition.classify_scalar_name(scalar) {
        ScalarName::Formal(name) => {
            let kind = if is_algorithmic_name(scalar) {
                "algorithmic"
            } else {
                "formal"
            };
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"status\":\"available\",\"value\":{\"kind\":")?;
            write_str(out, kind)?;
            out.write_str(",\"name\":")?;
            write_str(out, &name)?;
            out.write_str("}}")?;
        }
        ScalarName::Control(u1_name) => {
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"status\":\"available\",\"value\":{\"kind\":\"control\"")?;
            if let Some(alias) = u1_name {
                out.write_str(",\"alias\":")?;
                write_str(out, &alias)?;
                out.write_str(",\"name\":")?;
                write_str(out, &alias)?;
            } else {
                out.write_str(",\"name\":\"<control>\"")?;
            }
            out.write_str("}}")?;
        }
        ScalarName::PrivateUse => {
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"status\":\"available\",\"value\":{\"kind\":\"private-use\"}}")?;
        }
        ScalarName::Noncharacter => {
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"status\":\"available\",\"value\":{\"kind\":\"noncharacter\",\"name\":\"<noncharacter>\"}}")?;
        }
        ScalarName::Unassigned => {
            out.write_str("{\"evidence\":")?;
            write_str(out, ev_id)?;
            out.write_str(",\"status\":\"available\",\"value\":{\"kind\":\"unassigned\"}}")?;
        }
        ScalarName::Unavailable => {
            out.write_str("{\"reason\":\"scalar-names data unavailable in build\",\"status\":\"unsupported\"}")?;
        }
    }
    out.write_char('}')
}

const fn is_algorithmic_name(scalar: char) -> bool {
    let cp = scalar as u32;
    matches!(
        cp,
        0xAC00..=0xD7A3
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x17000..=0x187FF
            | 0x18D00..=0x18D7F
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2B73F
            | 0x2B740..=0x2B81F
            | 0x2B820..=0x2CEAF
            | 0x2CEB0..=0x2EBEF
            | 0x2F800..=0x2FA1F
            | 0x30000..=0x3134F
            | 0x31350..=0x323AF
            | 0x323B0..=0x3347F
    )
}

fn write_classes_array(classes: ScalarClasses, out: &mut FallibleString) -> fmt::Result {
    const FLAGS: [(ScalarClasses, &str); 13] = [
        (ScalarClasses::CC, "Cc"),
        (ScalarClasses::CF, "Cf"),
        (ScalarClasses::WHITE_SPACE, "White_Space"),
        (ScalarClasses::BIDI_CONTROL, "Bidi_Control"),
        (ScalarClasses::JOIN_CONTROL, "Join_Control"),
        (ScalarClasses::VARIATION_SELECTOR, "Variation_Selector"),
        (
            ScalarClasses::DEFAULT_IGNORABLE,
            "Default_Ignorable_Code_Point",
        ),
        (ScalarClasses::TAG_PAYLOAD, "Tag_Payload"),
        (ScalarClasses::LANGUAGE_TAG, "Language_Tag"),
        (ScalarClasses::CANCEL_TAG, "Cancel_Tag"),
        (ScalarClasses::CO, "Co"),
        (ScalarClasses::NONCHARACTER, "Noncharacter_Code_Point"),
        (ScalarClasses::CN, "Cn"),
    ];
    out.write_char('[')?;
    let mut first = true;
    for (flag, name) in FLAGS {
        if classes.contains(flag) {
            if !first {
                out.write_char(',')?;
            }
            first = false;
            write_str(out, name)?;
        }
    }
    out.write_char(']')
}

fn serialize_anatomy_token(
    anat: &RetainedAnatomy,
    tok: &CompactAnatomyToken,
    ev_id: &str,
    nfc_ev_id: &str,
) -> Result<FallibleString, ()> {
    let mut out = FallibleString::new();
    let res = (|| -> fmt::Result {
        out.write_str("{\"properties\":[")?;
        match &tok.kind {
            CompactTokenKind::Scalar {
                scalar,
                changes_under_nfc,
            } => {
                let ch = *scalar;
                // 1. name
                write_scalar_name_prop(anat.edition, ch, ev_id, &mut out)?;

                // 2. general_category
                out.write_str(",{\"id\":\"general_category\",\"value\":")?;
                match anat.edition.general_category(ch) {
                    Some(gc) => {
                        out.write_str("{\"evidence\":")?;
                        write_str(&mut out, ev_id)?;
                        out.write_str(",\"status\":\"available\",\"value\":")?;
                        write_str(&mut out, gc.code())?;
                        out.write_char('}')?;
                    }
                    None => {
                        out.write_str(
                            "{\"reason\":\"anatomy feature disabled\",\"status\":\"unsupported\"}",
                        )?;
                    }
                }
                out.write_char('}')?;

                // 3. script (raw Script)
                out.write_str(",{\"id\":\"script\",\"value\":")?;
                match anat.edition.raw_script(ch) {
                    Some(sc) => {
                        out.write_str("{\"evidence\":")?;
                        write_str(&mut out, ev_id)?;
                        out.write_str(",\"status\":\"available\",\"value\":")?;
                        write_str(&mut out, sc.code())?;
                        out.write_char('}')?;
                    }
                    None => {
                        out.write_str(
                            "{\"reason\":\"anatomy feature disabled\",\"status\":\"unsupported\"}",
                        )?;
                    }
                }
                out.write_char('}')?;

                // 4. script_extensions (raw Script_Extensions)
                out.write_str(",{\"id\":\"script_extensions\",\"value\":")?;
                match anat.edition.script_extensions(ch) {
                    Some(scx) => {
                        out.write_str("{\"evidence\":")?;
                        write_str(&mut out, ev_id)?;
                        out.write_str(",\"status\":\"available\",\"value\":[")?;
                        for (idx, sc) in scx.iter().enumerate() {
                            if idx > 0 {
                                out.write_char(',')?;
                            }
                            write_str(&mut out, sc.code())?;
                        }
                        out.write_str("]}")?;
                    }
                    None => {
                        out.write_str(
                            "{\"reason\":\"anatomy feature disabled\",\"status\":\"unsupported\"}",
                        )?;
                    }
                }
                out.write_char('}')?;

                // 5. ccc
                let ccc = anat.edition.combining_class(ch);
                out.write_str(",{\"id\":\"ccc\",\"value\":{\"evidence\":")?;
                write_str(&mut out, ev_id)?;
                write!(out, ",\"status\":\"available\",\"value\":{ccc}}}}}")?;

                // 6. nfc_boundary
                let decomp = anat.edition.decomposition_values(ch).ok().flatten();
                let is_starter = ccc == 0 && !*changes_under_nfc && decomp.is_none();
                out.write_str(",{\"id\":\"nfc_boundary\",\"value\":")?;
                if anat.nfc_complete {
                    out.write_str("{\"evidence\":")?;
                    write_str(&mut out, nfc_ev_id)?;
                    write!(
                        out,
                        ",\"status\":\"available\",\"value\":{{\"ccc\":{ccc},\"changes_under_nfc\":{},\"has_decomposition\":{},\"is_nfc_starter\":{}}}}}",
                        if *changes_under_nfc { "true" } else { "false" },
                        if decomp.is_some() { "true" } else { "false" },
                        if is_starter { "true" } else { "false" }
                    )?;
                } else {
                    out.write_str("{\"evidence\":")?;
                    write_str(&mut out, nfc_ev_id)?;
                    write!(
                        out,
                        ",\"reason\":\"prefix/budget incomplete\",\"status\":\"partial\",\"value\":{{\"ccc\":{ccc},\"changes_under_nfc\":{},\"has_decomposition\":{},\"is_nfc_starter\":{}}}}}",
                        if *changes_under_nfc { "true" } else { "false" },
                        if decomp.is_some() { "true" } else { "false" },
                        if is_starter { "true" } else { "false" }
                    )?;
                }
                out.write_char('}')?;

                // 7. classes
                let classes = anat.edition.scalar_classes(ch);
                if !classes.is_empty() {
                    out.write_str(",{\"id\":\"unicode.classes\",\"value\":{\"evidence\":")?;
                    write_str(&mut out, ev_id)?;
                    out.write_str(",\"status\":\"available\",\"value\":")?;
                    write_classes_array(classes, &mut out)?;
                    out.write_str("}}")?;
                }
            }
            CompactTokenKind::InvalidUnit { .. } | CompactTokenKind::Unexamined { .. } => {}
        }

        out.write_str("],\"span\":")?;
        write_span(
            &mut out,
            &anat.orig_val_id,
            &anat.orig_space_id,
            tok.start,
            tok.end,
        )?;
        out.write_str(",\"token\":")?;
        match &tok.kind {
            CompactTokenKind::Scalar { scalar, .. } => {
                write!(
                    out,
                    "{{\"code_point\":{},\"kind\":\"scalar\"}}",
                    u32::from(*scalar)
                )?;
            }
            CompactTokenKind::InvalidUnit {
                is_byte,
                raw_units,
                reason,
            } => {
                out.write_str("{\"kind\":\"invalid-unit\",\"raw_units\":[")?;
                for (i, u) in raw_units.iter().enumerate() {
                    if i > 0 {
                        out.write_char(',')?;
                    }
                    write!(out, "{u}")?;
                }
                out.write_str("],\"reason\":")?;
                write_str(&mut out, reason)?;
                out.write_str(",\"unit\":")?;
                write_str(&mut out, if *is_byte { "byte" } else { "utf16-unit" })?;
                out.write_char('}')?;
            }
            CompactTokenKind::Unexamined { reason } => {
                out.write_str("{\"kind\":\"unexamined\",\"reason\":")?;
                write_str(&mut out, reason)?;
                out.write_char('}')?;
            }
        }
        out.write_char('}')
    })();
    res.map(|()| out).map_err(|_| ())
}

fn overlaps(tok_start: u64, tok_end: u64, range_start: u64, range_end: u64) -> bool {
    if range_start == range_end {
        tok_start <= range_start && range_start <= tok_end
    } else {
        tok_start < range_end && range_start < tok_end
    }
}

pub(crate) struct BuiltAnatomyPage {
    pub(crate) page_json: String,
    pub(crate) page_orig_start: u64,
    pub(crate) page_orig_end: u64,
}

pub(crate) fn build_anatomy_page_json(
    anat: &RetainedAnatomy,
    page_id: &str,
    query_id: &str,
    lens: &str,
    range: &ParsedSpan,
    cursor_idx: usize,
    budget: &ParsedDebugBudget,
    provider_id: &str,
    ev_id: &str,
    nfc_ev_id: &str,
) -> Result<BuiltAnatomyPage, (&'static str, String)> {
    let max_items = budget.page_items.min(MAX_PAGE_ITEMS);
    let max_bytes = usize::try_from(budget.serialized_bytes)
        .unwrap_or(MAX_PAGE_BYTES)
        .min(MAX_PAGE_BYTES);

    let matching: Vec<&CompactAnatomyToken> = anat
        .tokens
        .iter()
        .filter(|t| overlaps(t.start, t.end, range.start, range.end))
        .collect();

    if cursor_idx > matching.len() {
        return Err((
            "invalid-page",
            "anatomy page cursor out of range".to_owned(),
        ));
    }

    let total_tokens = matching.len();
    let mut items_json = FallibleString::new();
    let mut next_cursor: Option<usize> = None;
    let mut page_orig_start = range.start;
    let mut page_orig_end = range.start;
    let items_budget = max_bytes.saturating_sub(1024);

    let mut rendered_count = 0usize;
    for (count, (idx, tok)) in matching.iter().enumerate().skip(cursor_idx).enumerate() {
        if count >= max_items {
            next_cursor = Some(idx);
            break;
        }
        let tok_json = serialize_anatomy_token(anat, tok, ev_id, nfc_ev_id).map_err(|()| {
            (
                "resource-limit",
                "allocation failed serializing anatomy token".to_owned(),
            )
        })?;
        let sep_len = usize::from(count > 0);
        let projected_len = items_json
            .len()
            .saturating_add(sep_len)
            .saturating_add(tok_json.len());
        if projected_len > items_budget {
            if count == 0 {
                return Err((
                    "resource-limit",
                    format!(
                        "serialized_bytes budget ({max_bytes}) too small for a single anatomy token"
                    ),
                ));
            }
            next_cursor = Some(idx);
            break;
        }
        if count > 0 {
            let _ = items_json.try_push_str(",");
        }
        if items_json.try_push_str(tok_json.as_str()).is_err() {
            return Err((
                "resource-limit",
                "allocation failed building anatomy page".to_owned(),
            ));
        }
        if count == 0 {
            page_orig_start = tok.start;
        }
        page_orig_end = tok.end;
        rendered_count = count + 1;
    }
    let _ = rendered_count;

    let next_str = next_cursor.map(|n| format!("anat:{n}"));

    let mut ref_buf = FallibleString::new();
    let ref_res = (|| -> fmt::Result {
        ref_buf.write_str("{\"id\":")?;
        write_str(&mut ref_buf, page_id)?;
        ref_buf.write_str(",\"kind\":\"anatomy\"")?;
        if let Some(nxt) = &next_str {
            ref_buf.write_str(",\"next\":")?;
            write_str(&mut ref_buf, nxt)?;
        }
        ref_buf.write_str(",\"provider\":")?;
        write_str(&mut ref_buf, provider_id)?;
        ref_buf.write_str(",\"query\":{\"id\":")?;
        write_str(&mut ref_buf, query_id)?;
        ref_buf.write_str(",\"lens\":")?;
        write_str(&mut ref_buf, lens)?;
        ref_buf.write_str(",\"parameters\":{},\"ranges\":[")?;
        write_span(
            &mut ref_buf,
            &range.value,
            &range.space,
            range.start,
            range.end,
        )?;
        ref_buf.write_str("]},\"run\":")?;
        write_str(&mut ref_buf, &anat.run_id)?;
        ref_buf.write_str(",\"snapshot\":")?;
        write_str(&mut ref_buf, &anat.snapshot_id)?;
        ref_buf.write_str(",\"specimen\":{\"id\":")?;
        write_str(&mut ref_buf, &anat.specimen_id)?;
        ref_buf.write_str(",\"revision\":")?;
        write_str(&mut ref_buf, &anat.specimen_rev)?;
        ref_buf.write_str("},\"total\":")?;
        if anat.decode_complete {
            write!(ref_buf, "{{\"evidence\":",)?;
            write_str(&mut ref_buf, ev_id)?;
            write!(
                ref_buf,
                ",\"status\":\"available\",\"value\":\"{total_tokens}\"}}",
            )?;
        } else {
            ref_buf.write_str("{\"reason\":\"partial prefix only\",\"status\":\"incomplete\"}")?;
        }
        ref_buf.write_str(",\"worker_epoch\":")?;
        write_str(&mut ref_buf, &anat.worker_epoch)?;
        ref_buf.write_char('}')
    })();
    if ref_res.is_err() {
        return Err((
            "resource-limit",
            "allocation failed building page reference".to_owned(),
        ));
    }

    let page_json =
        finalize_serialized_page_json(ev_id, items_json.as_str(), ref_buf.as_str(), max_bytes)?;

    Ok(BuiltAnatomyPage {
        page_json,
        page_orig_start,
        page_orig_end,
    })
}

pub(crate) fn write_anatomy_evidence_records(
    anat: &RetainedAnatomy,
    provider_id: &str,
    ev_anat_id: &str,
    ev_nfc_id: &str,
    ev_egc_id: Option<&str>,
    out: &mut FallibleString,
) -> fmt::Result {
    let claim_support = if anat.decode_complete {
        "established"
    } else {
        "partial"
    };
    let domain_scan = if anat.decode_complete {
        "complete"
    } else {
        "partial"
    };

    // Evidence 1: anatomy + strict decode
    out.write_str("{\"assumptions\":[],\"basis\":\"pinned-algorithm\",\"claim_support\":")?;
    write_str(out, claim_support)?;
    out.write_str(",\"domain\":[")?;
    write_span(
        out,
        &anat.orig_val_id,
        &anat.orig_space_id,
        0,
        u64::try_from(anat.orig_length).unwrap_or(u64::MAX),
    )?;
    out.write_str("],\"domain_scan\":")?;
    write_str(out, domain_scan)?;
    out.write_str(",\"examined\":[")?;
    write_span(
        out,
        &anat.orig_val_id,
        &anat.orig_space_id,
        0,
        u64::try_from(anat.valid_prefix_end).unwrap_or(u64::MAX),
    )?;
    out.write_str("],\"id\":")?;
    write_str(out, ev_anat_id)?;
    out.write_str(",\"provider\":")?;
    write_str(out, provider_id)?;
    out.write_str(",\"references\":[")?;
    write_str(out, anat.edition.id())?;
    out.write_str(",\"strict-decode\"]},")?;

    // Evidence 2: NFC boundary
    out.write_str("{\"assumptions\":[],\"basis\":\"pinned-algorithm\",\"claim_support\":")?;
    write_str(
        out,
        if anat.nfc_complete {
            "established"
        } else {
            "partial"
        },
    )?;
    out.write_str(",\"domain\":[")?;
    write_span(
        out,
        &anat.orig_val_id,
        &anat.orig_space_id,
        0,
        u64::try_from(anat.orig_length).unwrap_or(u64::MAX),
    )?;
    out.write_str("],\"domain_scan\":")?;
    write_str(
        out,
        if anat.nfc_complete {
            "complete"
        } else {
            "partial"
        },
    )?;
    out.write_str(",\"id\":")?;
    write_str(out, ev_nfc_id)?;
    out.write_str(",\"provider\":")?;
    write_str(out, provider_id)?;
    out.write_str(",\"references\":[\"UAX #15\",")?;
    write_str(out, anat.edition.id())?;
    out.write_str("]}")?;

    if let Some(egc_id) = ev_egc_id {
        // Evidence 3: UAX #29 grapheme boundaries
        out.write_str(",{\"assumptions\":[],\"basis\":\"pinned-algorithm\",\"claim_support\":")?;
        write_str(
            out,
            if anat.grapheme_complete {
                "established"
            } else {
                "partial"
            },
        )?;
        out.write_str(",\"domain\":[")?;
        write_span(
            out,
            &anat.orig_val_id,
            &anat.orig_space_id,
            0,
            u64::try_from(anat.orig_length).unwrap_or(u64::MAX),
        )?;
        out.write_str("],\"domain_scan\":")?;
        write_str(
            out,
            if anat.grapheme_complete {
                "complete"
            } else {
                "partial"
            },
        )?;
        out.write_str(",\"id\":")?;
        write_str(out, egc_id)?;
        out.write_str(",\"provider\":")?;
        write_str(out, provider_id)?;
        out.write_str(",\"references\":[\"UAX #29\",")?;
        write_str(out, anat.edition.id())?;
        out.write_str("]}")?;
    }
    Ok(())
}

pub(crate) fn write_inspect_range_frame_json(
    anat: &RetainedAnatomy,
    key: &ParsedAnalysisKey,
    range: &ParsedSpan,
    query_id: &str,
    lenses: &[String],
    budget: &ParsedDebugBudget,
    provider: &ProviderConfig,
    page: &BuiltAnatomyPage,
    out: &mut FallibleString,
) -> fmt::Result {
    let ev_anat_id = "ev-anatomy-1";
    let ev_nfc_id = "ev-nfc-1";
    let ev_egc_id = "ev-grapheme-1";

    out.write_str("{\"analysis_runs\":[{\"analysis_options\":")?;
    key.analysis_options.write_canonical(out)?;
    out.write_str(",\"interpretation\":")?;
    match key.interpretation {
        ParsedInterpretation::RawBytes { encoding } => {
            out.write_str("{\"encoding\":")?;
            write_str(out, encoding.as_str())?;
            out.write_str(",\"kind\":\"raw-bytes\"}")?;
        }
        ParsedInterpretation::NativeUtf16 => {
            out.write_str("{\"kind\":\"native-utf16\"}")?;
        }
        ParsedInterpretation::DecodedText => {
            out.write_str("{\"kind\":\"decoded-text\"}")?;
        }
    }
    out.write_str(",\"provider\":")?;
    write_provider_identity(provider, out)?;
    out.write_str(",\"run\":")?;
    write_str(out, &anat.run_id)?;
    out.write_str(",\"specimen\":{\"id\":")?;
    write_str(out, &anat.specimen_id)?;
    out.write_str(",\"revision\":")?;
    write_str(out, &anat.specimen_rev)?;
    out.write_str("},\"worker_epoch\":")?;
    write_str(out, &anat.worker_epoch)?;
    out.write_str("}],\"anatomy\":{\"evidence\":")?;
    write_str(out, ev_anat_id)?;
    if let Some(reason) = &anat.stop_reason {
        out.write_str(",\"reason\":")?;
        write_str(out, reason)?;
        out.write_str(",\"status\":\"partial\",\"value\":")?;
    } else {
        out.write_str(",\"status\":\"available\",\"value\":")?;
    }
    out.write_str(&page.page_json)?;
    out.write_str("},\"buffers\":[],\"comparisons\":{\"reason\":\"not requested\",\"status\":\"not-requested\"},\"counterfactuals\":{\"reason\":\"not requested\",\"status\":\"not-requested\"},\"diagnostic_bindings\":[],\"evaluations\":[],\"evidence_records\":[")?;

    write_anatomy_evidence_records(
        anat,
        &provider.id,
        ev_anat_id,
        ev_nfc_id,
        Some(ev_egc_id),
        out,
    )?;
    out.write_char(']')?;

    out.write_str(",\"glyphs\":{\"reason\":\"no qualified shaping provider attached\",\"status\":\"unsupported\"}")?;
    out.write_str(",\"ledgers\":[],\"metadata\":{\"lenses\":[")?;
    for (idx, l) in lenses.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        write_str(out, l)?;
    }
    write!(out, "],\"query\":",)?;
    write_str(out, query_id)?;
    write!(
        out,
        ",\"usage\":{{\"debugger_retained_bytes\":\"{}\",\"debugger_work\":\"{}\",\"page_items\":{}}}",
        anat.retained_bytes, anat.work_used, budget.page_items
    )?;
    out.write_str(
        "},\"normalization\":{\"reason\":\"not-recorded-until-s4\",\"status\":\"unsupported\"}",
    )?;

    out.write_str(",\"providers\":[")?;
    write_provider_identity(provider, out)?;

    // Relations: grapheme clusters overlapping the current anatomy page (capped at MAX_PAGE_ITEMS)
    out.write_str("],\"relations\":[")?;
    let mut rel_count = 0usize;
    for g in &anat.graphemes {
        if !overlaps(
            g.orig_start,
            g.orig_end,
            page.page_orig_start.min(range.start),
            page.page_orig_end.max(range.end),
        ) {
            continue;
        }
        if rel_count >= MAX_PAGE_ITEMS {
            break;
        }
        if rel_count > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"evidence\":")?;
        write_str(out, ev_egc_id)?;
        write!(
            out,
            ",\"id\":\"rel-egc-{}\",\"precision\":\"exact-contribution\",\"semantics\":\"grapheme-cluster\",\"sources\":[",
            g.index
        )?;
        write_span(
            out,
            &anat.orig_val_id,
            &anat.orig_space_id,
            g.orig_start,
            g.orig_end,
        )?;
        out.write_str("],\"targets\":[")?;
        write_span(
            out,
            &anat.orig_val_id,
            &anat.grapheme_space_id,
            g.index,
            g.index.saturating_add(1),
        )?;
        out.write_str("]}")?;
        rel_count += 1;
    }

    out.write_str("],\"schema\":")?;
    write_schema(out)?;

    // CoordinateSpaces: original + grapheme
    out.write_str(",\"spaces\":[{\"extent\":{\"kind\":\"complete\",\"length\":")?;
    write!(out, "{}}},\"id\":", anat.orig_length)?;
    write_str(out, &anat.orig_space_id)?;
    if let Some(enc) = anat.orig_encoding {
        out.write_str(",\"encoding\":")?;
        write_str(out, enc)?;
    }
    out.write_str(",\"unit\":")?;
    write_str(out, anat.orig_unit)?;
    out.write_str(",\"value\":")?;
    write_str(out, &anat.orig_val_id)?;
    out.write_str("},{\"derivation\":{\"algorithm\":\"uax29-grapheme\",\"context\":[")?;
    if anat.grapheme_complete {
        write_span(
            out,
            &anat.orig_val_id,
            &anat.orig_space_id,
            0,
            u64::try_from(anat.orig_length).unwrap_or(u64::MAX),
        )?;
    }
    out.write_str("],\"evidence\":")?;
    write_str(out, ev_egc_id)?;
    out.write_str(",\"provider\":")?;
    write_str(out, &provider.id)?;
    out.write_str(",\"source_coverage\":[")?;
    if anat.grapheme_complete {
        write_span(
            out,
            &anat.orig_val_id,
            &anat.orig_space_id,
            0,
            u64::try_from(anat.orig_length).unwrap_or(u64::MAX),
        )?;
    }
    out.write_str("],\"source_domain\":[")?;
    write_span(
        out,
        &anat.orig_val_id,
        &anat.orig_space_id,
        0,
        u64::try_from(anat.orig_length).unwrap_or(u64::MAX),
    )?;
    out.write_str("]},\"extent\":")?;
    let egc_len = anat.graphemes.len();
    if anat.grapheme_complete {
        write!(out, "{{\"kind\":\"complete\",\"length\":{egc_len}}}")?;
    } else {
        out.write_str("{\"kind\":\"partial-prefix\",\"known_prefix_length\":")?;
        write!(out, "{egc_len},\"reason\":")?;
        write_str(
            out,
            anat.stop_reason
                .as_deref()
                .unwrap_or("partial decode or budget cutoff"),
        )?;
        out.write_str(",\"total_length\":{\"reason\":\"malformed or incomplete input\",\"status\":\"unknown\"}}")?;
    }
    out.write_str(",\"id\":")?;
    write_str(out, &anat.grapheme_space_id)?;
    out.write_str(",\"unit\":\"grapheme\",\"value\":")?;
    write_str(out, &anat.orig_val_id)?;
    out.write_str("}],\"specimens\":[],\"stages\":{\"reason\":\"not-recorded-until-s4\",\"status\":\"unsupported\"},\"values\":[]}")
}
