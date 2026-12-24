#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};
use std::mem::size_of;

use bounded_unicode::{
    DecodePrefixOutcome, Meter, NormalizationError, RawSource, ScalarClasses, ScalarName,
    grapheme::InvalidCluster, observe_verified_prefix,
};
use text_policy::Edition;

use crate::codec::{
    ByteEncoding, FallibleString, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, ParsedAnalysisKey,
    ParsedDebugBudget, ParsedInterpretation, ParsedSpan, page_json, write_page_reference,
    write_span, write_str,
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

    /// Whether `raw`, as a register request carries it, is exactly this payload: its bytes, or
    /// its UTF-16 units little-endian.
    pub(crate) fn has_raw_bytes(&self, raw: &[u8]) -> bool {
        match self {
            Self::Bytes(b) => b.as_slice() == raw,
            Self::Utf16Units(u) => {
                raw.len() == u.len().saturating_mul(2)
                    && raw
                        .chunks_exact(2)
                        .zip(u)
                        .all(|(pair, &unit)| pair == unit.to_le_bytes())
            }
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

/// The anatomy of a range of a specimen, which an `inspect-range` reply carries.
#[derive(Clone, Debug)]
pub(crate) struct Anatomy {
    pub(crate) edition: Edition,
    pub(crate) run_id: String,
    pub(crate) specimen_id: String,
    pub(crate) specimen_rev: String,
    pub(crate) orig_val_id: String,
    pub(crate) orig_space_id: String,
    pub(crate) grapheme_space_id: String,
    pub(crate) tokens: Vec<CompactAnatomyToken>,
    pub(crate) graphemes: Vec<GraphemeSpanRecord>,
    pub(crate) decode_complete: bool,
    pub(crate) nfc_complete: bool,
    pub(crate) stop_reason: Option<String>,
}

/// Why the anatomy pass stopped early.
#[derive(Clone, Copy, Debug)]
enum AnatomyStop {
    RetainedExhausted,
    InvalidCluster,
    Normalization,
}

impl From<InvalidCluster> for AnatomyStop {
    fn from(_: InvalidCluster) -> Self {
        Self::InvalidCluster
    }
}

impl From<NormalizationError> for AnatomyStop {
    fn from(_: NormalizationError) -> Self {
        Self::Normalization
    }
}

/// Normalization scratch that reserves nothing: the specimen cap bounds it, as the retained-byte
/// budget bounds what the anatomy keeps.
struct Unmetered;

impl Meter for Unmetered {
    type Error = AnatomyStop;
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

/// The anatomy of `req_range` of the specimen: with `resume_malformed`, the scan resumes after each
/// malformed sequence in the range; otherwise it stops at the first and leaves the rest
/// unexamined.
pub(crate) fn analyze_anatomy(
    payload: &SpecimenPayload,
    key: &ParsedAnalysisKey,
    resume_malformed: bool,
    req_range: &ParsedSpan,
    budget: &ParsedDebugBudget,
    edition: Edition,
    orig_val_id: String,
    orig_space_id: String,
) -> Result<Anatomy, (&'static str, String)> {
    let check_decoded_utf16_only = match (payload, key.interpretation) {
        (SpecimenPayload::Bytes(_), ParsedInterpretation::RawBytes { .. })
        | (SpecimenPayload::Utf16Units(_), ParsedInterpretation::NativeUtf16) => false,
        (SpecimenPayload::Bytes(b), ParsedInterpretation::DecodedText) => {
            if std::str::from_utf8(b).is_err() {
                return Err((
                    "invalid-value",
                    "decoded-text interpretation requires valid UTF-8 bytes".to_owned(),
                ));
            }
            false
        }
        (SpecimenPayload::Utf16Units(_), ParsedInterpretation::DecodedText) => true,
        _ => {
            return Err((
                "invalid-request",
                "interpretation kind does not match specimen storage kind".to_owned(),
            ));
        }
    };

    if check_decoded_utf16_only && let SpecimenPayload::Utf16Units(u) = payload {
        match observe_verified_prefix(RawSource::utf16_units(u), |_| Ok::<(), AnatomyStop>(())) {
            Ok(DecodePrefixOutcome::Complete { .. }) => {}
            _ => {
                return Err((
                    "invalid-value",
                    "decoded-text interpretation requires valid UTF-16 units without unpaired surrogates".to_owned(),
                ));
            }
        }
    }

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
        let decode_res = observe_verified_prefix(raw_source, |ds| {
            let next_bytes = retained_bytes
                .saturating_add(token_stride)
                .saturating_add(map_stride)
                .saturating_add(u64::try_from(ds.scalar.len_utf8()).unwrap_or(4));
            if next_bytes > budget.retained_bytes {
                return Err(AnatomyStop::RetainedExhausted);
            }
            let utf8_start = decoded_utf8.len();
            if decoded_utf8.try_reserve(ds.scalar.len_utf8()).is_err() {
                return Err(AnatomyStop::RetainedExhausted);
            }
            decoded_utf8.push(ds.scalar);
            let utf8_end = decoded_utf8.len();

            let abs_start = cursor.saturating_add(ds.start);
            let abs_end = cursor.saturating_add(ds.end);
            let orig_start = u64::try_from(abs_start).unwrap_or(u64::MAX);
            let orig_end = u64::try_from(abs_end).unwrap_or(u64::MAX);
            let token_index = tokens.len();

            if tokens.try_reserve(1).is_err() || scalar_offsets.try_reserve(1).is_err() {
                return Err(AnatomyStop::RetainedExhausted);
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
            Err(AnatomyStop::RetainedExhausted) => {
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

    let mut graphemes = Vec::<GraphemeSpanRecord>::new();
    let grapheme_stride = u64::try_from(size_of::<GraphemeSpanRecord>()).unwrap_or(24);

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
        let g_res =
            edition
                .unicode()
                .grapheme_clusters(run_slice, segment_complete, |offset, cluster| {
                    let next_bytes = retained_bytes.saturating_add(grapheme_stride);
                    if next_bytes > budget.retained_bytes {
                        return Err(AnatomyStop::RetainedExhausted);
                    }
                    let u8_start = run_start.saturating_add(offset);
                    let u8_end = u8_start.saturating_add(cluster.len());
                    if let Some((orig_start, orig_end)) =
                        map_utf8_range_to_orig(&scalar_offsets, u8_start, u8_end)
                    {
                        if graphemes.try_reserve(1).is_err() {
                            return Err(AnatomyStop::RetainedExhausted);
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
                });
        if g_res.is_err() {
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
        let n_res = edition.unicode().normalization_changes(
            run_slice,
            segment_complete,
            &mut Unmetered,
            |chg, _| {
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
            },
        );
        if n_res.is_err() {
            nfc_complete = false;
            break;
        }
    }

    let grapheme_space_id = format!("space-{}-grapheme", key.run);

    Ok(Anatomy {
        edition,
        run_id: key.run.clone(),
        specimen_id: key.specimen.id.clone(),
        specimen_rev: key.specimen.revision.clone(),
        orig_val_id,
        orig_space_id,
        grapheme_space_id,
        tokens,
        graphemes,
        decode_complete,
        nfc_complete,
        stop_reason,
    })
}

fn write_scalar_name_prop(edition: Edition, scalar: char, out: &mut FallibleString) -> fmt::Result {
    out.write_str("{\"id\":\"name\",\"value\":")?;
    match edition.unicode().classify_scalar_name(scalar) {
        ScalarName::Formal(name) => {
            let kind = if is_algorithmic_name(scalar) {
                "algorithmic"
            } else {
                "formal"
            };
            out.write_str("{\"status\":\"available\",\"value\":{\"kind\":")?;
            write_str(out, kind)?;
            out.write_str(",\"name\":")?;
            write_str(out, &name)?;
            out.write_str("}}")?;
        }
        ScalarName::Control(u1_name) => {
            out.write_str("{\"status\":\"available\",\"value\":{\"kind\":\"control\"")?;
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
            out.write_str("{\"status\":\"available\",\"value\":{\"kind\":\"private-use\"}}")?;
        }
        ScalarName::Noncharacter => {
            out.write_str("{\"status\":\"available\",\"value\":{\"kind\":\"noncharacter\",\"name\":\"<noncharacter>\"}}")?;
        }
        ScalarName::Unassigned => {
            out.write_str("{\"status\":\"available\",\"value\":{\"kind\":\"unassigned\"}}")?;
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
    anat: &Anatomy,
    tok: &CompactAnatomyToken,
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
                write_scalar_name_prop(anat.edition, ch, &mut out)?;

                // The name every tool prints for the character, as `U+001B ESCAPE`: the page
                // labels a character with it and nothing else.
                out.write_str(",{\"id\":\"display_name\",\"value\":")?;
                match anat.edition.unicode().scalar_display_name(ch) {
                    Some(name) => {
                        out.write_str("{\"status\":\"available\",\"value\":")?;
                        write_str(&mut out, &name)?;
                        out.write_char('}')?;
                    }
                    None => out.write_str(
                        "{\"reason\":\"no name for this scalar in this build\",\"status\":\"unsupported\"}",
                    )?,
                }
                out.write_char('}')?;

                // 2. general_category
                out.write_str(",{\"id\":\"general_category\",\"value\":")?;
                match anat.edition.unicode().general_category(ch) {
                    Some(gc) => {
                        out.write_str("{\"status\":\"available\",\"value\":")?;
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
                match anat.edition.unicode().raw_script(ch) {
                    Some(sc) => {
                        out.write_str("{\"status\":\"available\",\"value\":")?;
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
                match anat.edition.unicode().script_extensions(ch) {
                    Some(scx) => {
                        out.write_str("{\"status\":\"available\",\"value\":[")?;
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
                let ccc = anat.edition.unicode().combining_class(ch);
                write!(
                    out,
                    ",{{\"id\":\"ccc\",\"value\":{{\"status\":\"available\",\"value\":{ccc}}}}}"
                )?;

                // 6. nfc_boundary
                let decomp = anat
                    .edition
                    .unicode()
                    .decomposition_values(ch)
                    .ok()
                    .flatten();
                let is_starter = ccc == 0 && !*changes_under_nfc && decomp.is_none();
                out.write_str(",{\"id\":\"nfc_boundary\",\"value\":")?;
                if anat.nfc_complete {
                    write!(
                        out,
                        "{{\"status\":\"available\",\"value\":{{\"ccc\":{ccc},\"changes_under_nfc\":{},\"has_decomposition\":{},\"is_nfc_starter\":{}}}}}",
                        if *changes_under_nfc { "true" } else { "false" },
                        if decomp.is_some() { "true" } else { "false" },
                        if is_starter { "true" } else { "false" }
                    )?;
                } else {
                    write!(
                        out,
                        "{{\"reason\":\"prefix/budget incomplete\",\"status\":\"partial\",\"value\":{{\"ccc\":{ccc},\"changes_under_nfc\":{},\"has_decomposition\":{},\"is_nfc_starter\":{}}}}}",
                        if *changes_under_nfc { "true" } else { "false" },
                        if decomp.is_some() { "true" } else { "false" },
                        if is_starter { "true" } else { "false" }
                    )?;
                }
                out.write_char('}')?;

                // 7. classes
                let classes = anat.edition.unicode().scalar_classes(ch);
                if !classes.is_empty() {
                    out.write_str(
                        ",{\"id\":\"unicode.classes\",\"value\":{\"status\":\"available\",\"value\":",
                    )?;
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

/// The first page of the tokens overlapping `range`, within the budget's item and byte caps, and
/// how many there are when the decode was complete.
pub(crate) fn build_anatomy_page_json(
    anat: &Anatomy,
    range: &ParsedSpan,
    budget: &ParsedDebugBudget,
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

    let total_tokens = matching.len();
    let mut items_json = FallibleString::new();
    let mut page_orig_start = range.start;
    let mut page_orig_end = range.start;
    let items_budget = max_bytes.saturating_sub(1024);

    for (count, tok) in matching.iter().take(max_items).enumerate() {
        let tok_json = serialize_anatomy_token(anat, tok).map_err(|()| {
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
    }

    let total = if anat.decode_complete {
        format!("{{\"status\":\"available\",\"value\":\"{total_tokens}\"}}")
    } else {
        "{\"reason\":\"partial prefix only\",\"status\":\"incomplete\"}".to_owned()
    };
    let mut ref_buf = FallibleString::new();
    let ref_res = write_page_reference(
        &mut ref_buf,
        &anat.run_id,
        &anat.specimen_id,
        &anat.specimen_rev,
        &total,
    );
    if ref_res.is_err() {
        return Err((
            "resource-limit",
            "allocation failed building page reference".to_owned(),
        ));
    }

    let page_json = page_json(items_json.as_str(), ref_buf.as_str(), max_bytes)?;

    Ok(BuiltAnatomyPage {
        page_json,
        page_orig_start,
        page_orig_end,
    })
}

/// The frame of an `inspect-range` reply: the first anatomy page of the range and the grapheme
/// clusters that overlap it, each from its span in the original to its index in the clusters.
pub(crate) fn write_inspect_range_frame_json(
    anat: &Anatomy,
    range: &ParsedSpan,
    page: &BuiltAnatomyPage,
    out: &mut FallibleString,
) -> fmt::Result {
    out.write_str("{\"anatomy\":{")?;
    if let Some(reason) = &anat.stop_reason {
        out.write_str("\"reason\":")?;
        write_str(out, reason)?;
        out.write_str(",\"status\":\"partial\",\"value\":")?;
    } else {
        out.write_str("\"status\":\"available\",\"value\":")?;
    }
    out.write_str(&page.page_json)?;

    // At most a page of the clusters overlapping the anatomy page.
    out.write_str("},\"relations\":[")?;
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
        write!(
            out,
            "{{\"id\":\"rel-egc-{}\",\"precision\":\"exact-contribution\",\"semantics\":\"grapheme-cluster\",\"sources\":[",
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
    out.write_str("]}")
}
