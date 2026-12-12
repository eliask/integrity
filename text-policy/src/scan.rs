use std::ops::Range;

use crate::{
    Classes, Completeness, Error, Finding, Kind, Refusal, RepairConflictCause, Resource, Rule,
    Scan, Utf8, Work, checks, emoji,
    generated_properties::FLAG_IDS,
    normalization,
    profile::{Meter, Rules},
    push,
};

pub(super) struct Findings {
    observations: Vec<Finding>,
    priority: Vec<Finding>,
    cap: usize,
    omitted: usize,
    pub(super) refused: Option<(Rule, Finding)>,
}

impl Findings {
    pub(super) fn new(cap: usize) -> Self {
        Self {
            observations: Vec::new(),
            priority: Vec::new(),
            cap,
            omitted: 0,
            refused: None,
        }
    }

    pub(super) fn add(
        &mut self,
        source: Range<usize>,
        kind: Kind,
        rule: Option<Rule>,
    ) -> Result<(), Error> {
        let full = self.observations.len() + self.priority.len() == self.cap;
        let finding = Finding { source, kind, rule };
        if rule.is_some() || matches!(kind, Kind::MalformedUtf8 | Kind::XInvalidCharacter { .. }) {
            if full {
                self.omitted += 1;
                if self.observations.pop().is_none() {
                    return Ok(());
                }
            }
            push(&mut self.priority, finding)?;
        } else if full {
            self.omitted += 1;
        } else {
            push(&mut self.observations, finding)?;
        }
        Ok(())
    }

    pub(super) fn finish(mut self, scan: &mut Scan) -> Result<(), Error> {
        self.priority
            .try_reserve(self.observations.len())
            .map_err(|_| Error::Internal)?;
        self.priority.append(&mut self.observations);
        scan.findings = self.priority;
        scan.omitted_findings = self.omitted;
        Ok(())
    }
}

struct Scanner<'a> {
    at: usize,
    invalid: bool,
    meter: &'a mut Meter,
    findings: &'a mut Findings,
    selected_rules: Option<Rules>,
    work: &'a mut Work,
}

impl Scanner<'_> {
    fn run<'a>(&mut self, input: &'a [u8], input_limit: usize) -> Result<Option<&'a str>, Error> {
        let len = input.len().min(input_limit);
        while self.at < len {
            // Validate only bytes covered by the remaining work budget.
            let start = self.at;
            let end = len.min(start.saturating_add(self.work.0));
            let bytes = input.get(start..end).ok_or(Error::Internal)?;
            self.work.charge(bytes.len())?;
            let chunk = bytes
                .utf8_chunks()
                .next()
                .ok_or(Error::Exhausted(Resource::Work))?;
            let text = chunk.valid();
            let malformed = chunk.invalid();
            self.work.0 += bytes.len() - text.len() - malformed.len();
            for (offset, scalar) in text.char_indices() {
                let at = start + offset;
                let classes = Classes::of(scalar);
                if classes.0 != 0 {
                    self.findings.add(
                        at..at + scalar.len_utf8(),
                        Kind::Scalar { scalar, classes },
                        None,
                    )?;
                }
                self.meter.scalar(at, scalar);
            }
            self.at = start + text.len();
            let next = self.at + malformed.len();
            let cut = next == end
                && end < input.len()
                && std::str::from_utf8(malformed).is_err_and(|error| error.error_len().is_none());
            if !malformed.is_empty() && !cut {
                self.invalid = true;
                self.findings
                    .add(self.at..next, Kind::MalformedUtf8, None)?;
                self.at = next;
                self.run_rules(text, start, true)?;
                self.meter.reset_boundary();
            } else {
                self.run_rules(text, start, end == input.len())?;
                if end < len {
                    return Err(Error::Exhausted(Resource::Work));
                }
                return Ok((!self.invalid).then_some(text));
            }
        }
        Ok((!self.invalid).then_some(""))
    }

    fn run_rules(&mut self, text: &str, start: usize, closed: bool) -> Result<(), Error> {
        rules(
            text,
            closed,
            self.selected_rules,
            self.work,
            |range, kind, refusal, _| {
                self.findings
                    .record(start + range.start..start + range.end, kind, refusal)
            },
        )
    }
}

impl Findings {
    pub(super) fn record(
        &mut self,
        source: Range<usize>,
        kind: Kind,
        rule: Option<Rule>,
    ) -> Result<(), Error> {
        if let Some(rule) = rule
            && self
                .refused
                .as_ref()
                .is_none_or(|(current, _)| (rule as u16) < (*current as u16))
        {
            self.refused = Some((
                rule,
                Finding {
                    source: source.clone(),
                    kind,
                    rule: Some(rule),
                },
            ));
        }
        self.add(source, kind, rule)
    }

    pub(super) fn take_refusal(&mut self, repairs: Rules) -> Result<Option<Refusal>, Error> {
        let Some((rule, finding)) = self.refused.take() else {
            return Ok(None);
        };
        let reason = if repairs.has(rule) {
            let mut sources = Vec::new();
            push(&mut sources, finding.source)?;
            Refusal::RepairConflict {
                rule,
                cause: RepairConflictCause::StillMatches,
                sources,
            }
        } else {
            Refusal::Rule { rule, finding }
        };
        Ok(Some(reason))
    }
}

pub(super) fn rules(
    text: &str,
    closed: bool,
    selected_rules: Option<Rules>,
    work: &mut Work,
    mut emit: impl FnMut(Range<usize>, Kind, Option<Rule>, &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    let selected = |policy| {
        selected_rules
            .is_some_and(|set| set.has(policy))
            .then_some(policy)
    };
    if selected_rules.is_none() || selected(Rule::TagPayloads).is_some() {
        tags(text, closed, work, |span, kind, unexplained, work| {
            emit(
                span,
                kind,
                selected(Rule::TagPayloads).filter(|_| unexplained),
                work,
            )
        })?;
    }
    if selected_rules.is_none() || selected(Rule::Emoji).is_some() {
        emoji::matches(text, closed, work, |_, matched, work| {
            emit(matched, Kind::Emoji, selected(Rule::Emoji), work)
        })?;
    }
    if let Some(selected_rules) = selected_rules {
        checks::scalars(
            text,
            closed,
            selected_rules,
            work,
            |span, kind, policy, work| emit(span, kind, Some(policy), work),
        )?;
    }
    if let Some(policy) = selected(Rule::Invisibles) {
        checks::invisible(text, closed, work, |span, kind, work| {
            emit(span, kind, Some(policy), work)
        })?;
    }
    if let Some(policy) = selected(Rule::NonNfc) {
        normalization::segments(text, closed, work, |offset, original, nfc, work| {
            if nfc != original {
                emit(
                    offset..offset + original.len(),
                    Kind::NonNfc,
                    Some(policy),
                    work,
                )?;
            }
            Ok(())
        })?;
    }
    let cr = selected(Rule::Cr);
    let line_breaks_rule = selected(Rule::LineBreaks);
    if selected_rules.is_none() || cr.is_some() || line_breaks_rule.is_some() {
        line_breaks(text, closed, work, |span, kind, work| {
            if let Some(rule) = cr.filter(|_| kind != Kind::HardBreak) {
                emit(span.clone(), kind, Some(rule), work)?;
            }
            if selected_rules.is_none() || line_breaks_rule.is_some() {
                emit(span, kind, line_breaks_rule, work)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

pub(super) fn source<'a>(
    input: &'a [u8],
    input_limit: usize,
    work: &mut Work,
    findings: &mut Findings,
    meter: &mut Meter,
    selected_rules: Option<Rules>,
) -> Result<(Scan, Option<&'a str>), Error> {
    let mut scanner = Scanner {
        at: 0,
        invalid: false,
        meter,
        findings,
        selected_rules,
        work,
    };
    let (completeness, text) = match scanner.run(input, input_limit) {
        Ok(text) if input.len() <= input_limit => (Completeness::Complete, text),
        Ok(_) => (Completeness::Incomplete(Resource::InputBytes), None),
        Err(Error::Exhausted(limit)) => (Completeness::Incomplete(limit), None),
        Err(error) => return Err(error),
    };
    let utf8 = if scanner.invalid {
        Utf8::Invalid
    } else if scanner.at == input.len() {
        Utf8::Valid
    } else {
        Utf8::Undecided
    };
    Ok((
        Scan {
            scanned: 0..scanner.at,
            utf8,
            completeness,
            counts: (utf8 == Utf8::Valid).then_some(scanner.meter.counts),
            findings: Vec::new(),
            omitted_findings: 0,
        },
        text,
    ))
}

fn payload(c: char) -> Option<u8> {
    u32::from(c)
        .checked_sub(0xE0000)
        .and_then(|cp| u8::try_from(cp).ok())
        .filter(|b| (0x20..=0x7E).contains(b))
}

fn tags(
    text: &str,
    closed: bool,
    work: &mut Work,
    mut emit: impl FnMut(Range<usize>, Kind, bool, &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut previous = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = work.next_char_index(&mut chars)? {
        let Some(mut byte) = payload(c) else {
            previous = Some((at, c));
            continue;
        };
        let mut ascii = [0; 30];
        let mut len = 0;
        let mut language_valid = true;
        let mut primary = true;
        let mut part_len = 0;
        work.charge(1)?;
        loop {
            if let Some(slot) = ascii.get_mut(len) {
                *slot = byte;
            }
            len += 1;
            if byte == b'-' {
                language_valid &= (1..=8).contains(&part_len);
                part_len = 0;
                primary = false;
            } else {
                language_valid &= if primary {
                    byte.is_ascii_alphabetic()
                } else {
                    byte.is_ascii_alphanumeric()
                };
                part_len += 1;
            }
            // UTF-8 byte order lets us recognize another payload scalar
            // without advancing past the run's boundary.
            if !chars.as_str().as_bytes().get(..4).is_some_and(|bytes| {
                ("\u{E0020}".as_bytes()..="\u{E007E}".as_bytes()).contains(&bytes)
            }) {
                break;
            }
            work.charge(1)?;
            byte = chars
                .next()
                .and_then(|(_, c)| payload(c))
                .ok_or(Error::Internal)?;
        }
        let rest = chars.as_str();
        if rest.is_empty() && !closed {
            break;
        }
        let end = text.len() - rest.len();
        let legacy = matches!(previous, Some((_, '\u{E0001}')))
            && language_valid
            && (1..=8).contains(&part_len);
        let flag = matches!(previous, Some((_, '🏴')))
            && rest.starts_with("\u{E007F}")
            && ascii
                .get(..len)
                .and_then(|id| std::str::from_utf8(id).ok())
                .is_some_and(|id| FLAG_IDS.binary_search(&id).is_ok());
        emit(at..end, Kind::TagPayload, !flag && !legacy, work)?;
        if let Some((before, _)) = previous {
            if flag {
                emit(before..end + 4, Kind::FlagTagSequence, false, work)?;
            }
            if legacy {
                emit(before..end, Kind::LegacyLanguageTag, false, work)?;
            }
        }
        previous = Some((at, c));
    }
    Ok(())
}

pub(super) fn line_breaks(
    text: &str,
    closed: bool,
    work: &mut Work,
    mut visit: impl FnMut(Range<usize>, Kind, &mut Work) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut chars = text.char_indices();
    while let Some((at, c)) = work.next_char_index(&mut chars)? {
        let (end, kind) = match c {
            '\r' if chars.as_str().as_bytes().first() == Some(&b'\n') => {
                work.next_char_index(&mut chars)?;
                (at + 2, Kind::CrLf)
            }
            '\r' if chars.as_str().is_empty() && !closed => break,
            '\r' => (at + 1, Kind::Cr),
            '\n'..='\x0C' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
                (at + c.len_utf8(), Kind::HardBreak)
            }
            _ => continue,
        };
        visit(at..end, kind, work)?;
    }
    Ok(())
}
