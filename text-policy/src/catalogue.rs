//! The shared catalogue: what each preset, pack, rule, reason, check and unit is called, what it
//! means in plain English, and what a person can do about a finding.
//!
//! This is integration tier: the English text can change in any release, so never store it or
//! compare it. Store and compare the IDs, which are stable, and key your own translations by
//! them: a rule's ID, such as `direction-overrides@1`, and for every other reason
//! `kind:member` as the admission record spells it, such as `limit:max` or
//! `repertoire:unsupported_spelling` ([`reason_id`]). The record's numbers and characters fill in
//! the rest. Every entry comes from `text-policy/catalogue.toml`, which also writes the policy
//! documentation's tables, so the C, Python and JavaScript bindings, the inspector, the debugger
//! and the browser extension all show the same words.

use std::fmt;

use crate::generated_catalogue as text;
use crate::inspection::review;
use crate::{
    Action, BomMode, Check, ConflictCause, Direction, Edition, EncodingErrorKind, MatchKind,
    PackId, PresetId, Reason, Resource, RuleId, Unit,
};

/// A rule's name and explanation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RuleText {
    pub id: &'static str,
    /// A short heading, such as `Direction controls`.
    pub title: &'static str,
    /// What the characters are and why they matter, in plain words: the one-line explanation.
    pub summary: &'static str,
    /// The precise definition, for documentation.
    pub description: &'static str,
    /// What a finding contains, for a reader told what they copied, where the title names the
    /// rule rather than the characters.
    pub content_label: Option<&'static str>,
    /// For a rule that can repair, what its repair does, completing "Repair ...": `removes them`.
    pub repair_effect: Option<&'static str>,
    /// What the person who entered the text can do about a finding.
    pub next_step: &'static str,
    /// What a finding is, as a noun phrase that goes inside a sentence: `an invisible character`.
    pub noun: &'static str,
    /// What was found, completing a sentence whose subject is the text or the field: `contains
    /// an invisible character`, as in "Your display name contains an invisible character."
    pub found: &'static str,
}

impl RuleText {
    /// The rule as a reason: its summary as the explanation, with its next step and phrases.
    pub const fn explanation(&self) -> Explanation {
        Explanation {
            id: self.id,
            explanation: self.summary,
            next_step: self.next_step,
            noun: self.noun,
            found: self.found,
        }
    }
}

/// A preset's name, settings and explanation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PresetText {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub description: &'static str,
    /// The byte-order-mark handling this preset sets (`StripEncodedSignature` for `source`).
    pub bom: BomMode,
    /// The rules this preset sets, in ASCII ID order. Every other rule permits.
    pub rules: &'static [(RuleId, Action)],
}

/// A pack's name and explanation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PackText {
    pub id: &'static str,
    pub title: &'static str,
    /// The name in a list of packs, such as `Latin text`.
    pub short_label: &'static str,
    pub summary: &'static str,
    pub description: &'static str,
}

/// What a reason means and what to do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Explanation {
    /// The reason's stable ID: a rule ID, a `kind:member` reason ID or a `review` reason.
    pub id: &'static str,
    /// What was found, in one sentence.
    pub explanation: &'static str,
    /// What the person who entered the text can do, in one sentence.
    pub next_step: &'static str,
    /// What was found, as a noun phrase that goes inside a sentence: `a character this field
    /// does not accept`.
    pub noun: &'static str,
    /// What was found, completing a sentence whose subject is the text or the field: `is longer
    /// than this field allows`, as in "Your display name is longer than this field allows."
    pub found: &'static str,
}

/// A check a refusal left unrun.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CheckText {
    pub id: &'static str,
    /// A short heading, such as `Length limits`.
    pub title: &'static str,
    /// What was not checked, in one sentence.
    pub explanation: &'static str,
}

/// A length unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct UnitText {
    /// The unit as a policy string names it: `bytes`, `scalars`, `utf16` or `graphemes`.
    pub id: &'static str,
    /// The unit in running text, such as `UTF-16 units`.
    pub title: &'static str,
    pub explanation: &'static str,
}

const _: () = {
    assert!(text::RULES.len() == RuleId::ALL.len());
    assert!(text::PRESETS.len() == PresetId::ALL.len());
    assert!(text::PACKS.len() == PackId::ALL.len());
    assert!(text::REVIEW_REASONS.len() == review::Reason::ALL.len());
    assert!(text::CHECKS.len() == Check::ALL.len());
    assert!(text::UNITS.len() == Unit::ALL.len());
};

/// A rule's text.
#[allow(clippy::indexing_slicing)] // The arrays have one entry per ID, checked above.
pub fn rule(id: RuleId) -> &'static RuleText {
    &text::RULES[id.index()]
}

/// A preset's text.
#[allow(clippy::indexing_slicing)]
pub fn preset(id: PresetId) -> &'static PresetText {
    &text::PRESETS[id.index()]
}

/// A pack's text.
#[allow(clippy::indexing_slicing)]
pub fn pack(id: PackId) -> &'static PackText {
    &text::PACKS[id.index()]
}

/// A length unit's text.
#[allow(clippy::indexing_slicing)]
pub fn unit(unit: Unit) -> &'static UnitText {
    &text::UNITS[unit as usize]
}

/// The text of a check a refusal can leave unrun.
#[allow(clippy::indexing_slicing)]
pub fn check(check: Check) -> &'static CheckText {
    &text::CHECKS[check as usize]
}

/// A `review` reason's explanation. Its short heading is [`review::Reason::label`].
#[allow(clippy::indexing_slicing)]
pub fn review_reason(reason: review::Reason) -> &'static Explanation {
    &text::REVIEW_REASONS[reason as usize]
}

/// The explanation of a resource whose cap stopped a call.
#[allow(clippy::indexing_slicing)] // Each index is a generated name for an entry.
pub fn resource(resource: Resource) -> &'static Explanation {
    &text::REASONS[match resource {
        Resource::Input => text::RESOURCE_INPUT,
        Resource::Output => text::RESOURCE_OUTPUT,
        Resource::Storage => text::RESOURCE_STORAGE,
    }]
}

/// The explanation of a refusal's reason: a rule's summary and next step for a rule, and the
/// entry [`reason_id`] names otherwise.
pub fn reason(reason: &Reason) -> Explanation {
    let index = match *reason {
        Reason::Rule { id, .. } => {
            return rule(id).explanation();
        }
        Reason::OutsideRepertoire { kind } => match kind {
            MatchKind::UnsupportedSpelling => text::REPERTOIRE_UNSUPPORTED_SPELLING,
            MatchKind::InvalidMarkSequence => text::REPERTOIRE_INVALID_MARK_SEQUENCE,
            MatchKind::IdeographicSpaceContext => text::REPERTOIRE_IDEOGRAPHIC_SPACE_CONTEXT,
            _ => text::REPERTOIRE_OUTSIDE_REPERTOIRE,
        },
        Reason::RepairConflict { cause, .. } => match cause {
            ConflictCause::StillMatches => text::REPAIR_CONFLICT_STILL_MATCHES,
            ConflictCause::ChangesGraphemeSegmentation => {
                text::REPAIR_CONFLICT_CHANGES_GRAPHEME_SEGMENTATION
            }
        },
        Reason::Limit { direction, .. } => match direction {
            Direction::Max => text::LIMIT_MAX,
            Direction::Min => text::LIMIT_MIN,
        },
        Reason::InvalidEncoding(kind) => match kind {
            EncodingErrorKind::InvalidUtf8 => text::INVALID_ENCODING_INVALID_UTF8,
            EncodingErrorKind::UnpairedHighSurrogate => {
                text::INVALID_ENCODING_UNPAIRED_HIGH_SURROGATE
            }
            EncodingErrorKind::UnpairedLowSurrogate => {
                text::INVALID_ENCODING_UNPAIRED_LOW_SURROGATE
            }
            EncodingErrorKind::OddUtf16ByteLength => text::INVALID_ENCODING_ODD_UTF16_BYTE_LENGTH,
        },
    };
    #[allow(clippy::indexing_slicing)] // Each index is a generated name for an entry.
    text::REASONS[index]
}

/// The explanation of a byte-order mark at the very start of an input, which a rule matched
/// because the policy reads it as text: what [`Finding::explanation`](crate::Finding::explanation)
/// gives instead of the rule's own.
#[allow(clippy::indexing_slicing)] // The index is a generated name for an entry.
pub fn byte_order_mark() -> &'static Explanation {
    &text::REASONS[text::SIGNATURE_BYTE_ORDER_MARK]
}

/// The explanation of a line-end trim's conflict over a character after the white space, which
/// trimming would attach to the character before it, such as a skin-tone swatch after a space:
/// what [`Finding::explanation`](crate::Finding::explanation) gives instead of the conflict's own.
#[allow(clippy::indexing_slicing)] // The index is a generated name for an entry.
pub fn attached_after_whitespace() -> &'static Explanation {
    &text::REASONS[text::REPAIR_CONFLICT_ATTACHED_AFTER_WHITESPACE]
}

/// The explanation of an emoji outside a repertoire of writing-system packs, none of which
/// includes emoji: what [`Finding::explanation`](crate::Finding::explanation) gives instead of the
/// repertoire's own, so the refusal names the repertoire that takes it.
#[allow(clippy::indexing_slicing)] // The index is a generated name for an entry.
pub fn emoji_outside_packs() -> &'static Explanation {
    &text::REASONS[text::REPERTOIRE_EMOJI]
}

/// The explanation of a U+FEFF anywhere but at the very start of an input, which a rule matched:
/// an old spelling of a word joiner, or the signature of a file joined onto another. What
/// [`Finding::explanation`](crate::Finding::explanation) gives instead of the rule's own.
#[allow(clippy::indexing_slicing)] // The index is a generated name for an entry.
pub fn byte_order_mark_inside_text() -> &'static Explanation {
    &text::REASONS[text::SIGNATURE_BYTE_ORDER_MARK_INSIDE_TEXT]
}

/// The explanation of a C1 control character (`U+0080..=U+009F`) matched by a control rule:
/// usually a character from another code page, such as Windows-1252 or code page 850, read as
/// Latin-1.
#[allow(clippy::indexing_slicing)] // The index is a generated name for an entry.
pub fn c1_control() -> &'static Explanation {
    &text::REASONS[text::MATCH_C1_CONTROL]
}

/// The explanation of a match whose kind says more than its rule: a joiner before an Arabic vowel
/// mark, a zero-width space after the first of a run at a word break, or a joiner or zero-width
/// space in an unresolved Indic, Sinhala or Ol Chiki spelling, which
/// [`Finding::explanation`](crate::Finding::explanation) gives instead of the rule's own.
#[allow(clippy::indexing_slicing)] // Each index is a generated name for an entry.
pub fn match_kind(kind: crate::MatchKind) -> Option<&'static Explanation> {
    match kind {
        crate::MatchKind::MarkAfterJoiner { .. } => {
            Some(&text::REASONS[text::MATCH_MARK_AFTER_JOINER])
        }
        crate::MatchKind::RepeatedWordBreak { .. } => {
            Some(&text::REASONS[text::MATCH_REPEATED_WORD_BREAK])
        }
        crate::MatchKind::ViramaJoinerPair => Some(&text::REASONS[text::MATCH_VIRAMA_JOINER_PAIR]),
        crate::MatchKind::ChilluNonJoiner { .. } => {
            Some(&text::REASONS[text::MATCH_CHILLU_NON_JOINER])
        }
        crate::MatchKind::ViramaZeroWidthSpace { .. } => {
            Some(&text::REASONS[text::MATCH_VIRAMA_ZERO_WIDTH_SPACE])
        }
        crate::MatchKind::OlChikiNonJoiner { .. } => {
            Some(&text::REASONS[text::MATCH_OL_CHIKI_NON_JOINER])
        }
        crate::MatchKind::SinhalaVowelSignNonJoiner { .. } => {
            Some(&text::REASONS[text::MATCH_SINHALA_VOWEL_SIGN_NON_JOINER])
        }
        _ => None,
    }
}

/// The stable ID a reason's explanation is keyed by: the rule ID for a rule, otherwise
/// `kind:member`, such as `limit:max`.
pub fn reason_id(reason: &Reason) -> &'static str {
    match *reason {
        Reason::Rule { id, .. } => id.as_str(),
        Reason::OutsideRepertoire { kind } => match kind {
            MatchKind::UnsupportedSpelling => "repertoire:unsupported_spelling",
            MatchKind::InvalidMarkSequence => "repertoire:invalid_mark_sequence",
            MatchKind::IdeographicSpaceContext => "repertoire:ideographic_space_context",
            _ => "repertoire:outside_repertoire",
        },
        Reason::RepairConflict { cause, .. } => match cause {
            ConflictCause::StillMatches => "repair_conflict:still_matches",
            ConflictCause::ChangesGraphemeSegmentation => {
                "repair_conflict:changes_grapheme_segmentation"
            }
        },
        Reason::Limit { direction, .. } => match direction {
            Direction::Max => "limit:max",
            Direction::Min => "limit:min",
        },
        Reason::InvalidEncoding(kind) => match kind {
            EncodingErrorKind::InvalidUtf8 => "invalid_encoding:invalid_utf8",
            EncodingErrorKind::UnpairedHighSurrogate => "invalid_encoding:unpaired_high_surrogate",
            EncodingErrorKind::UnpairedLowSurrogate => "invalid_encoding:unpaired_low_surrogate",
            EncodingErrorKind::OddUtf16ByteLength => "invalid_encoding:odd_utf16_byte_length",
        },
    }
}

/// The explanation of any ID this catalogue explains: a rule, a `kind:member` reason or a
/// `review` reason (prefixed with `review:`). `None` for an ID it does not know, such as one from
/// a later release: show the ID as it is.
pub fn explain(id: &str) -> Option<Explanation> {
    if let Some(id) = RuleId::from_id(id) {
        return Some(rule(id).explanation());
    }
    text::REASONS
        .iter()
        .chain(text::REVIEW_REASONS.iter())
        .find(|entry| entry.id == id)
        .copied()
}

/// Write the whole catalogue, with the editions this build installs, as canonical JSON (RFC 8785):
///
/// `{"checks":[{"explanation","id","title"}],"editions":[{"digest","id"}],
/// "packs":[{"description","id","short_label","summary","title"}],
/// "presets":[{"bom","description","id","rules":{"cr":"repair",...},"summary","title"}],
/// "reasons":[{"explanation","found","id","next_step","noun"}],"review_reasons":[{"class",
/// "explanation","found","id","label","next_step","noun"}],"rules":[{"can_repair",
/// "content_label"?,"description","found","id","next_step","noun","repair_effect"?,"summary",
/// "title"}],"units":[{"explanation","id","title"}]}`.
///
/// Every list is in catalogue order, the order of the policy documentation.
pub fn write_json(out: &mut dyn fmt::Write) -> fmt::Result {
    out.write_str("{\"checks\":[")?;
    for (i, entry) in text::CHECKS.iter().enumerate() {
        comma(out, i)?;
        field(out, "{\"explanation\":", entry.explanation)?;
        field(out, ",\"id\":", entry.id)?;
        field(out, ",\"title\":", entry.title)?;
        out.write_char('}')?;
    }
    out.write_str("],\"editions\":[")?;
    for (i, edition) in Edition::installed().iter().enumerate() {
        comma(out, i)?;
        field(out, "{\"digest\":", edition.digest())?;
        field(out, ",\"id\":", edition.id())?;
        out.write_char('}')?;
    }
    out.write_str("],\"packs\":[")?;
    for (i, entry) in text::PACKS.iter().enumerate() {
        comma(out, i)?;
        field(out, "{\"description\":", entry.description)?;
        field(out, ",\"id\":", entry.id)?;
        field(out, ",\"short_label\":", entry.short_label)?;
        field(out, ",\"summary\":", entry.summary)?;
        field(out, ",\"title\":", entry.title)?;
        out.write_char('}')?;
    }
    out.write_str("],\"presets\":[")?;
    for (i, &preset_id) in PresetId::ALL.iter().enumerate() {
        comma(out, i)?;
        let entry = preset(preset_id);
        let bom = match entry.bom {
            BomMode::Text => "text",
            BomMode::StripEncodedSignature => "strip",
        };
        field(out, "{\"bom\":", bom)?;
        field(out, ",\"description\":", entry.description)?;
        field(out, ",\"id\":", entry.id)?;
        out.write_str(",\"rules\":{")?;
        // JCS orders keys by UTF-16 code units, which for ASCII IDs is byte order. A preset names
        // each rule once, so the keys are distinct.
        let mut rules = preset_id.expansion().to_vec();
        bounded_unicode::sort::sort_unstable_by_key(&mut rules, |(rule, _)| rule.as_str());
        for (j, (rule, action)) in rules.iter().enumerate() {
            comma(out, j)?;
            string(out, rule.as_str())?;
            out.write_char(':')?;
            string(out, action.as_str())?;
        }
        out.write_char('}')?;
        field(out, ",\"summary\":", entry.summary)?;
        field(out, ",\"title\":", entry.title)?;
        out.write_char('}')?;
    }
    out.write_str("],\"reasons\":[")?;
    for (i, entry) in text::REASONS.iter().enumerate() {
        comma(out, i)?;
        explanation(out, entry, None)?;
    }
    out.write_str("],\"review_reasons\":[")?;
    for (i, &reason) in review::Reason::ALL.iter().enumerate() {
        comma(out, i)?;
        explanation(out, review_reason(reason), Some(reason))?;
    }
    out.write_str("],\"rules\":[")?;
    for (i, &rule_id) in RuleId::ALL.iter().enumerate() {
        comma(out, i)?;
        let entry = rule(rule_id);
        write!(
            out,
            "{{\"can_repair\":{}",
            rule_id.repair_impact().is_some()
        )?;
        if let Some(label) = entry.content_label {
            field(out, ",\"content_label\":", label)?;
        }
        field(out, ",\"description\":", entry.description)?;
        field(out, ",\"found\":", entry.found)?;
        field(out, ",\"id\":", entry.id)?;
        field(out, ",\"next_step\":", entry.next_step)?;
        field(out, ",\"noun\":", entry.noun)?;
        if let Some(effect) = entry.repair_effect {
            field(out, ",\"repair_effect\":", effect)?;
        }
        field(out, ",\"summary\":", entry.summary)?;
        field(out, ",\"title\":", entry.title)?;
        out.write_char('}')?;
    }
    out.write_str("],\"units\":[")?;
    for (i, entry) in text::UNITS.iter().enumerate() {
        comma(out, i)?;
        field(out, "{\"explanation\":", entry.explanation)?;
        field(out, ",\"id\":", entry.id)?;
        field(out, ",\"title\":", entry.title)?;
        out.write_char('}')?;
    }
    out.write_str("]}")
}

fn explanation(
    out: &mut dyn fmt::Write,
    entry: &Explanation,
    review: Option<review::Reason>,
) -> fmt::Result {
    if let Some(reason) = review {
        write!(out, "{{\"class\":{}", reason.class().number())?;
        field(out, ",\"explanation\":", entry.explanation)?;
    } else {
        field(out, "{\"explanation\":", entry.explanation)?;
    }
    field(out, ",\"found\":", entry.found)?;
    field(out, ",\"id\":", entry.id)?;
    if let Some(reason) = review {
        field(out, ",\"label\":", reason.label())?;
    }
    field(out, ",\"next_step\":", entry.next_step)?;
    field(out, ",\"noun\":", entry.noun)?;
    out.write_char('}')
}

fn comma(out: &mut dyn fmt::Write, index: usize) -> fmt::Result {
    if index > 0 {
        out.write_char(',')?;
    }
    Ok(())
}

fn field(out: &mut dyn fmt::Write, key: &str, value: &str) -> fmt::Result {
    out.write_str(key)?;
    string(out, value)
}

/// A JSON string as RFC 8785 writes it. Catalogue text holds no control character; one would be
/// escaped all the same, DEL and the C1 controls included, so none reaches a terminal raw.
fn string(out: &mut dyn fmt::Write, value: &str) -> fmt::Result {
    crate::json::write_report_string(out, value, false)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    #[test]
    fn strings_escape_del_and_the_c1_controls_as_well_as_c0() {
        let mut out = String::new();
        string(&mut out, "a\u{1B}\u{7F}\u{85}\u{9B}b").unwrap();
        assert_eq!(out, "\"a\\u001b\\u007f\\u0085\\u009bb\"");
    }

    #[test]
    fn every_id_has_its_own_entry_in_id_order() {
        for (i, &id) in RuleId::ALL.iter().enumerate() {
            assert_eq!(id.index(), i);
            assert_eq!(rule(id).id, id.as_str());
        }
        for &id in PresetId::ALL {
            assert_eq!(preset(id).id, id.as_str());
            assert_eq!(preset(id).bom, id.bom());
            assert_eq!(preset(id).rules, id.expansion());
        }
        assert_eq!(preset(PresetId::SOURCE).bom, BomMode::StripEncodedSignature);
        assert_eq!(preset(PresetId::PROSE).bom, BomMode::Text);
        assert_eq!(preset(PresetId::LABEL).bom, BomMode::Text);
        for &id in PackId::ALL {
            assert_eq!(pack(id).id, id.as_str());
        }
        for &reason in review::Reason::ALL {
            assert_eq!(review_reason(reason).id, reason.id());
        }
        for check_id in Check::ALL {
            assert_eq!(check(check_id).id, check_id.id());
        }
        for u in Unit::ALL {
            assert_eq!(unit(u).id, u.id());
        }
    }

    #[test]
    fn explain_finds_rules_reasons_and_review_reasons() {
        assert_eq!(
            explain("direction-overrides@1").unwrap().next_step,
            rule(RuleId::DIRECTION_OVERRIDES).next_step
        );
        assert_eq!(explain("direction-overrides"), None);
        assert_eq!(explain("limit:max").unwrap().id, "limit:max");
        assert_eq!(
            explain("review:tag-payload").unwrap().id,
            "review:tag-payload"
        );
        assert_eq!(explain("tag-payload"), None);
        assert_eq!(explain("cr@2"), None);
        assert_eq!(explain("cr"), None);
        // The seven names that previously collided between rules and review reasons stay distinct.
        for (rule_id, review_id) in [
            (RuleId::EMOJI, review::Reason::Emoji),
            (RuleId::EXCESSIVE_MARKS, review::Reason::ExcessiveMarks),
            (
                RuleId::LINE_END_WHITESPACE,
                review::Reason::LineEndWhitespace,
            ),
            (RuleId::OUTER_WHITESPACE, review::Reason::OuterWhitespace),
            (RuleId::PRIVATE_USE, review::Reason::PrivateUse),
            (RuleId::REPEATED_SPACES, review::Reason::RepeatedSpaces),
            (RuleId::UNASSIGNED, review::Reason::Unassigned),
        ] {
            assert_eq!(
                explain(rule_id.as_str()).unwrap().explanation,
                rule(rule_id).summary
            );
            assert_eq!(explain(review_id.id()).unwrap().id, review_id.id());
            assert_eq!(
                explain(review_id.id()).unwrap().explanation,
                review_reason(review_id).explanation
            );
        }
        // Every entry carries the phrases an application builds its own sentence from.
        let invisible = explain("invisibles@1").unwrap();
        assert_eq!(
            format!("Your name {}.", invisible.found),
            "Your name contains an invisible character."
        );
        assert_eq!(invisible.noun, "an invisible character");
        assert_eq!(
            explain("limit:max").unwrap().found,
            "is longer than this field allows"
        );
        let mut json = String::new();
        write_json(&mut json).unwrap();
        assert!(json.contains("\"noun\":\"a character this field does not accept\""));
        assert!(json.contains("{\"bom\":\"strip\",\"description\":"));
        assert!(json.contains("{\"bom\":\"text\",\"description\":"));
        let limit = Reason::Limit {
            unit: Unit::Graphemes,
            direction: Direction::Min,
            bound: 1,
            actual: 0,
        };
        assert_eq!(reason_id(&limit), "limit:min");
        assert_eq!(resource(Resource::Input).id, "resource:input");
    }

    #[test]
    fn reason_id_matches_catalogue_reason() {
        let cases = [
            Reason::Rule {
                id: RuleId::DIRECTION_OVERRIDES,
                kind: MatchKind::TagPayload,
            },
            Reason::OutsideRepertoire {
                kind: MatchKind::UnsupportedSpelling,
            },
            Reason::OutsideRepertoire {
                kind: MatchKind::InvalidMarkSequence,
            },
            Reason::OutsideRepertoire {
                kind: MatchKind::IdeographicSpaceContext,
            },
            Reason::OutsideRepertoire {
                kind: MatchKind::TagPayload,
            },
            Reason::RepairConflict {
                id: RuleId::LINE_END_WHITESPACE,
                cause: ConflictCause::StillMatches,
            },
            Reason::RepairConflict {
                id: RuleId::LINE_END_WHITESPACE,
                cause: ConflictCause::ChangesGraphemeSegmentation,
            },
            Reason::Limit {
                unit: Unit::Bytes,
                direction: Direction::Max,
                bound: 10,
                actual: 11,
            },
            Reason::Limit {
                unit: Unit::Graphemes,
                direction: Direction::Min,
                bound: 1,
                actual: 0,
            },
            Reason::InvalidEncoding(EncodingErrorKind::InvalidUtf8),
            Reason::InvalidEncoding(EncodingErrorKind::UnpairedHighSurrogate),
            Reason::InvalidEncoding(EncodingErrorKind::UnpairedLowSurrogate),
            Reason::InvalidEncoding(EncodingErrorKind::OddUtf16ByteLength),
        ];
        for r in &cases {
            assert_eq!(reason_id(r), reason(r).id, "mismatch for {r:?}");
        }
    }
}
