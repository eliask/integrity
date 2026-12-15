//! Metered step-by-step canonical normalization explainer (`NFD` decomposition,
//! `CCC` canonical ordering, and `NFC` canonical composition).

use std::fmt::Write as _;

use super::tables;
use super::{NormalizationError, next_char_index, next_entry};
use crate::{Edition, EditionBackend, Meter};

/// A single Unicode scalar with its Canonical Combining Class and UTF-8 byte span
/// within a normalization stage buffer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExplainedScalar {
    pub scalar: char,
    pub ccc: u8,
    pub byte_start: usize,
    pub byte_end: usize,
}

/// Kind of canonical normalization construction event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CanonicalStepKind {
    Decomposition,
    CanonicalOrdering,
    Composition,
    BlockedComposition,
}

/// Canonical normalization form associated with a construction step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CanonicalForm {
    Nfd,
    Nfc,
}

/// One bounded explanatory canonical normalization step.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalStep {
    pub kind: CanonicalStepKind,
    pub form: CanonicalForm,
    pub input_byte_start: usize,
    pub input_byte_end: usize,
    pub output_byte_start: usize,
    pub output_byte_end: usize,
    pub input_scalars: Vec<char>,
    pub output_scalars: Vec<char>,
    pub reason: String,
}

/// Complete or bounded prefix explanation of canonical normalization (`Original -> Decomposed -> NFD -> NFC`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalNormalizationExplanation {
    pub original_scalars: Vec<ExplainedScalar>,
    pub decomposed_scalars: Vec<ExplainedScalar>,
    pub nfd_scalars: Vec<ExplainedScalar>,
    pub nfc_scalars: Vec<ExplainedScalar>,
    pub original_utf8_len: usize,
    pub decomposed_utf8_len: usize,
    pub nfd_utf8_len: usize,
    pub nfc_utf8_len: usize,
    pub steps: Vec<CanonicalStep>,
    pub complete: bool,
    pub truncated: bool,
    pub stop_reason: Option<&'static str>,
}

fn try_push_vec<T, M: Meter + ?Sized>(vec: &mut Vec<T>, item: T) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    if vec.len() == vec.capacity() {
        vec.try_reserve(1)
            .map_err(|_| NormalizationError::Allocation)?;
    }
    vec.push(item);
    Ok(())
}

fn try_push_reason<M: Meter + ?Sized>(s: &str) -> Result<String, M::Error>
where
    M::Error: From<NormalizationError>,
{
    let mut out = String::new();
    out.try_reserve_exact(s.len())
        .map_err(|_| NormalizationError::Allocation)?;
    out.push_str(s);
    Ok(out)
}

fn push_step<M: Meter + ?Sized>(
    steps: &mut Vec<CanonicalStep>,
    max_steps: usize,
    truncated: &mut bool,
    stop_reason: &mut Option<&'static str>,
    step: CanonicalStep,
) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    if steps.len() >= max_steps {
        *truncated = true;
        if stop_reason.is_none() {
            *stop_reason = Some("normalization explanation step limit reached");
        }
        return Ok(());
    }
    try_push_vec::<_, M>(steps, step)
}

fn decompose_scalar_explain<M: Meter + ?Sized>(
    backend: &EditionBackend,
    ch: char,
    meter: &mut M,
    out: &mut Vec<(u8, char)>,
    used_hangul: &mut bool,
    max_depth_seen: &mut u8,
    depth: u8,
) -> Result<(), M::Error>
where
    M::Error: From<NormalizationError>,
{
    if depth > 32 {
        return Err(NormalizationError::Invariant.into());
    }
    *max_depth_seen = (*max_depth_seen).max(depth);

    if let Some((values, len)) = (backend.decompose_hangul)(ch) {
        *used_hangul = true;
        let len_u64 = u64::try_from(len).map_err(|_| NormalizationError::ArithmeticOverflow {
            operation: "hangul decomposition length",
        })?;
        meter.charge(len_u64)?;
        for &value in values.get(..len).ok_or(NormalizationError::Invariant)? {
            let scalar = char::from_u32(value).ok_or(NormalizationError::Invariant)?;
            try_push_vec::<_, M>(out, (0, scalar))?;
        }
    } else if let Some((start, len)) = tables::decomposition_in(backend, ch)? {
        let mut values = tables::decomposition_values_in(backend, start, len)?.iter();
        while let Some(&value) = next_entry(meter, &mut values)? {
            let scalar = char::from_u32(value).ok_or(NormalizationError::Invariant)?;
            decompose_scalar_explain(
                backend,
                scalar,
                meter,
                out,
                used_hangul,
                max_depth_seen,
                depth + 1,
            )?;
        }
    } else {
        try_push_vec::<_, M>(out, (tables::combining_class_in(backend, ch), ch))?;
    }
    Ok(())
}

/// Explain canonical normalization (`decomposition -> canonical-ordering -> composition`)
/// for a bounded prefix of `text` under `edition`.
pub(crate) fn explain_canonical_normalization_for_edition<M: Meter + ?Sized>(
    edition: Edition,
    text: &str,
    max_scalars: usize,
    max_steps: usize,
    meter: &mut M,
) -> Result<CanonicalNormalizationExplanation, M::Error>
where
    M::Error: From<NormalizationError>,
{
    let backend = edition.backend;
    let mut original_scalars = Vec::<ExplainedScalar>::new();
    let mut decomposed_scalars = Vec::<ExplainedScalar>::new();
    let mut steps = Vec::<CanonicalStep>::new();
    let mut complete = true;
    let mut truncated = false;
    let mut stop_reason: Option<&'static str> = None;

    let mut original_utf8_len = 0usize;
    let mut chars = text.char_indices();
    while let Some((start, ch)) = next_char_index(meter, &mut chars)? {
        if original_scalars.len() >= max_scalars {
            complete = false;
            truncated = true;
            stop_reason = Some("normalization explanation scalar cap reached");
            break;
        }
        let end = start.saturating_add(ch.len_utf8());
        let ccc = tables::combining_class_in(backend, ch);
        try_push_vec::<_, M>(
            &mut original_scalars,
            ExplainedScalar {
                scalar: ch,
                ccc,
                byte_start: start,
                byte_end: end,
            },
        )?;
        original_utf8_len = end;
    }

    // Step 1: Recursive canonical decomposition (including algorithmic Hangul).
    let mut decomposed_utf8_len = 0usize;
    let mut scratch_decomp = Vec::<(u8, char)>::new();
    for &orig in &original_scalars {
        scratch_decomp.clear();
        let mut used_hangul = false;
        let mut max_depth = 0u8;
        decompose_scalar_explain(
            backend,
            orig.scalar,
            meter,
            &mut scratch_decomp,
            &mut used_hangul,
            &mut max_depth,
            0,
        )?;
        let out_start = decomposed_utf8_len;
        let decomposed_changed =
            scratch_decomp.len() != 1 || scratch_decomp.first().map(|x| x.1) != Some(orig.scalar);
        let mut out_chars = Vec::<char>::new();
        for &(ccc, scalar) in &scratch_decomp {
            let s_start = decomposed_utf8_len;
            let s_end = s_start.saturating_add(scalar.len_utf8());
            try_push_vec::<_, M>(
                &mut decomposed_scalars,
                ExplainedScalar {
                    scalar,
                    ccc,
                    byte_start: s_start,
                    byte_end: s_end,
                },
            )?;
            if decomposed_changed {
                try_push_vec::<_, M>(&mut out_chars, scalar)?;
            }
            decomposed_utf8_len = s_end;
        }
        if decomposed_changed {
            let reason_str = if used_hangul {
                "explanatory-canonical-construction: Hangul algorithmic canonical decomposition"
            } else if out_chars.len() == 1 {
                "explanatory-canonical-construction: Singleton canonical decomposition"
            } else if max_depth > 1 {
                "explanatory-canonical-construction: Recursive canonical decomposition"
            } else {
                "explanatory-canonical-construction: Canonical decomposition"
            };
            let mut in_chars = Vec::new();
            try_push_vec::<_, M>(&mut in_chars, orig.scalar)?;
            push_step::<M>(
                &mut steps,
                max_steps,
                &mut truncated,
                &mut stop_reason,
                CanonicalStep {
                    kind: CanonicalStepKind::Decomposition,
                    form: CanonicalForm::Nfd,
                    input_byte_start: orig.byte_start,
                    input_byte_end: orig.byte_end,
                    output_byte_start: out_start,
                    output_byte_end: decomposed_utf8_len,
                    input_scalars: in_chars,
                    output_scalars: out_chars,
                    reason: try_push_reason::<M>(reason_str)?,
                },
            )?;
        }
    }

    // Step 2: Canonical ordering by CCC (produces NFD).
    let mut nfd_work = Vec::<(u8, usize, char)>::new();
    nfd_work
        .try_reserve_exact(decomposed_scalars.len())
        .map_err(|_| NormalizationError::Allocation)?;
    for (idx, item) in decomposed_scalars.iter().enumerate() {
        nfd_work.push((item.ccc, idx, item.scalar));
    }

    let mut pending_ordering = Vec::<(usize, usize, Vec<char>, Vec<char>)>::new();
    let mut run_start = 0usize;
    for end in 0..=nfd_work.len() {
        meter.charge(1)?;
        if nfd_work.get(end).is_none_or(|&(ccc, _, _)| ccc == 0) {
            let count = end.saturating_sub(run_start);
            if count > 1 {
                let steps_cost = 1 + u64::from(count.ilog2());
                let count_u64 =
                    u64::try_from(count).map_err(|_| NormalizationError::ArithmeticOverflow {
                        operation: "normalization sort count",
                    })?;
                meter.charge(count_u64.saturating_mul(steps_cost))?;
                let slice = nfd_work
                    .get_mut(run_start..end)
                    .ok_or(NormalizationError::Invariant)?;
                let already_sorted = slice
                    .windows(2)
                    .all(|w| w.first().zip(w.get(1)).is_none_or(|(a, b)| a.0 <= b.0));
                if !already_sorted {
                    let mut before = Vec::new();
                    before
                        .try_reserve_exact(count)
                        .map_err(|_| NormalizationError::Allocation)?;
                    for &(_, _, ch) in slice.iter() {
                        before.push(ch);
                    }
                    slice.sort_unstable();
                    let mut after = Vec::new();
                    after
                        .try_reserve_exact(count)
                        .map_err(|_| NormalizationError::Allocation)?;
                    for &(_, _, ch) in slice.iter() {
                        after.push(ch);
                    }
                    try_push_vec::<_, M>(&mut pending_ordering, (run_start, end, before, after))?;
                }
            }
            run_start = end.saturating_add(1);
        }
    }

    let mut nfd_scalars = Vec::<ExplainedScalar>::new();
    nfd_scalars
        .try_reserve_exact(nfd_work.len())
        .map_err(|_| NormalizationError::Allocation)?;
    let mut nfd_utf8_len = 0usize;
    for &(ccc, _, scalar) in &nfd_work {
        let byte_start = nfd_utf8_len;
        let byte_end = byte_start.saturating_add(scalar.len_utf8());
        nfd_scalars.push(ExplainedScalar {
            scalar,
            ccc,
            byte_start,
            byte_end,
        });
        nfd_utf8_len = byte_end;
    }

    for (r_start, r_end, before, after) in pending_ordering {
        let in_start = decomposed_scalars.get(r_start).map_or(0, |s| s.byte_start);
        let in_end = r_end
            .checked_sub(1)
            .and_then(|i| decomposed_scalars.get(i))
            .map_or(in_start, |s| s.byte_end);
        let out_start = nfd_scalars.get(r_start).map_or(0, |s| s.byte_start);
        let out_end = r_end
            .checked_sub(1)
            .and_then(|i| nfd_scalars.get(i))
            .map_or(out_start, |s| s.byte_end);
        push_step::<M>(
            &mut steps,
            max_steps,
            &mut truncated,
            &mut stop_reason,
            CanonicalStep {
                kind: CanonicalStepKind::CanonicalOrdering,
                form: CanonicalForm::Nfd,
                input_byte_start: in_start,
                input_byte_end: in_end,
                output_byte_start: out_start,
                output_byte_end: out_end,
                input_scalars: before,
                output_scalars: after,
                reason: try_push_reason::<M>(
                    "explanatory-canonical-construction: Canonical ordering by Canonical_Combining_Class (CCC)",
                )?,
            },
        )?;
    }

    // Step 3: Canonical composition (produces NFC).
    struct PendingComp {
        kind: CanonicalStepKind,
        nfd_start: usize,
        nfd_end: usize,
        nfc_scalar_idx: usize,
        in_scalars: Vec<char>,
        out_scalars: Vec<char>,
        reason: String,
    }
    struct NfcNode {
        scalar: char,
        ccc: u8,
        nfd_start: usize,
    }

    let mut nfc_nodes = Vec::<NfcNode>::new();
    let mut pending_comp = Vec::<PendingComp>::new();
    let mut starter: Option<usize> = None;
    let mut last_class = 0u8;

    for entry in &nfd_scalars {
        meter.charge(1)?;
        let ch = entry.scalar;
        let class = entry.ccc;
        if let Some(idx) = starter {
            let starter_node = nfc_nodes.get(idx).ok_or(NormalizationError::Invariant)?;
            let starter_char = starter_node.scalar;
            let starter_nfd_start = starter_node.nfd_start;
            if last_class == 0 || last_class < class {
                if let Some(composed) = tables::compose_in(backend, starter_char, ch)? {
                    let is_hangul = (backend.compose_hangul)(starter_char, ch)?.is_some();
                    if let Some(slot) = nfc_nodes.get_mut(idx) {
                        slot.scalar = composed;
                    }
                    let mut reason = String::new();
                    let label = if is_hangul {
                        "explanatory-canonical-construction: Hangul algorithmic composition"
                    } else {
                        "explanatory-canonical-construction: Canonical composition"
                    };
                    reason
                        .try_reserve(label.len() + 32)
                        .map_err(|_| NormalizationError::Allocation)?;
                    let _ = write!(
                        reason,
                        "{label} (U+{:04X} + U+{:04X} -> U+{:04X})",
                        u32::from(starter_char),
                        u32::from(ch),
                        u32::from(composed),
                    );
                    let mut in_scalars = Vec::new();
                    try_push_vec::<_, M>(&mut in_scalars, starter_char)?;
                    try_push_vec::<_, M>(&mut in_scalars, ch)?;
                    let mut out_scalars = Vec::new();
                    try_push_vec::<_, M>(&mut out_scalars, composed)?;
                    try_push_vec::<_, M>(
                        &mut pending_comp,
                        PendingComp {
                            kind: CanonicalStepKind::Composition,
                            nfd_start: starter_nfd_start,
                            nfd_end: entry.byte_end,
                            nfc_scalar_idx: idx,
                            in_scalars,
                            out_scalars,
                            reason,
                        },
                    )?;
                    continue;
                }
            } else if let Some(would_compose) = tables::compose_in(backend, starter_char, ch)? {
                let mut reason = String::new();
                reason
                    .try_reserve(128)
                    .map_err(|_| NormalizationError::Allocation)?;
                let _ = write!(
                    reason,
                    "explanatory-canonical-construction: Composition U+{:04X} + U+{:04X} (-> U+{:04X}) blocked by intervening scalar with CCC {last_class} >= {class}",
                    u32::from(starter_char),
                    u32::from(ch),
                    u32::from(would_compose),
                );
                let mut in_scalars = Vec::new();
                try_push_vec::<_, M>(&mut in_scalars, starter_char)?;
                try_push_vec::<_, M>(&mut in_scalars, ch)?;
                let mut out_scalars = Vec::new();
                try_push_vec::<_, M>(&mut out_scalars, ch)?;
                let target_idx = nfc_nodes.len();
                try_push_vec::<_, M>(
                    &mut pending_comp,
                    PendingComp {
                        kind: CanonicalStepKind::BlockedComposition,
                        nfd_start: starter_nfd_start,
                        nfd_end: entry.byte_end,
                        nfc_scalar_idx: target_idx,
                        in_scalars,
                        out_scalars,
                        reason,
                    },
                )?;
            }
        }
        if class == 0 {
            starter = Some(nfc_nodes.len());
        }
        try_push_vec::<_, M>(
            &mut nfc_nodes,
            NfcNode {
                scalar: ch,
                ccc: class,
                nfd_start: entry.byte_start,
            },
        )?;
        last_class = class;
    }

    let mut nfc_scalars = Vec::<ExplainedScalar>::new();
    nfc_scalars
        .try_reserve_exact(nfc_nodes.len())
        .map_err(|_| NormalizationError::Allocation)?;
    let mut nfc_utf8_len = 0usize;
    for node in &nfc_nodes {
        let byte_start = nfc_utf8_len;
        let byte_end = byte_start.saturating_add(node.scalar.len_utf8());
        nfc_scalars.push(ExplainedScalar {
            scalar: node.scalar,
            ccc: node.ccc,
            byte_start,
            byte_end,
        });
        nfc_utf8_len = byte_end;
    }

    for pc in pending_comp {
        let (out_start, out_end) = nfc_scalars
            .get(pc.nfc_scalar_idx)
            .map_or((0, 0), |s| (s.byte_start, s.byte_end));
        push_step::<M>(
            &mut steps,
            max_steps,
            &mut truncated,
            &mut stop_reason,
            CanonicalStep {
                kind: pc.kind,
                form: CanonicalForm::Nfc,
                input_byte_start: pc.nfd_start,
                input_byte_end: pc.nfd_end,
                output_byte_start: out_start,
                output_byte_end: out_end,
                input_scalars: pc.in_scalars,
                output_scalars: pc.out_scalars,
                reason: pc.reason,
            },
        )?;
    }

    Ok(CanonicalNormalizationExplanation {
        original_scalars,
        decomposed_scalars,
        nfd_scalars,
        nfc_scalars,
        original_utf8_len,
        decomposed_utf8_len,
        nfd_utf8_len,
        nfc_utf8_len,
        steps,
        complete,
        truncated,
        stop_reason,
    })
}
