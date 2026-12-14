use std::ops::Range;

use bounded_unicode::Edition;

use crate::{
    Class, Classes, Completeness, Error, Finding, FindingKind, Resource, Rule, Scan, SourceText,
    Utf8, Work, checks, emoji,
    profile::{Meter, Rules},
    push,
};

pub(super) struct Findings {
    observations: Vec<Finding>,
    priority: Vec<Finding>,
    cap: usize,
    omitted: usize,
    omit_whitespace_only: bool,
    pub(super) text: SourceText,
}

impl Findings {
    pub(super) fn new(cap: usize, omit_whitespace_only: bool) -> Self {
        Self {
            observations: Vec::new(),
            priority: Vec::new(),
            cap,
            omitted: 0,
            omit_whitespace_only,
            text: SourceText::Input,
        }
    }

    pub(super) fn add(
        &mut self,
        source: Range<usize>,
        kind: FindingKind,
        rule: Option<Rule>,
        work: &mut Work<'_>,
    ) -> Result<(), Error> {
        let priority = rule.is_some() || matches!(kind, FindingKind::MalformedUtf8);
        if !priority {
            // The step that found the observation also pays for one move
            // to put it after the priority findings, regardless of the cap.
            work.record_reads(1);
        }
        let full = self.observations.len() + self.priority.len() == self.cap;
        let finding = Finding {
            text: self.text,
            source,
            kind,
            rule,
        };
        if priority {
            if full {
                self.omitted += 1;
                if self.observations.pop().is_none() {
                    return Ok(());
                }
            }
            self.reserve_priority()?;
            self.priority.push(finding);
        } else if full {
            self.omitted += 1;
        } else {
            if !self.priority.is_empty() {
                self.reserve_priority()?;
            }
            push(&mut self.observations, finding)?;
        }
        Ok(())
    }

    fn reserve_priority(&mut self) -> Result<(), Error> {
        self.priority
            .try_reserve(self.observations.len() + 1)
            .map_err(|_| Error::Internal)
    }

    pub(super) fn finish(mut self, scan: &mut Scan) {
        scan.findings = if self.priority.is_empty() {
            self.observations
        } else {
            self.priority.append(&mut self.observations);
            self.priority
        };
        scan.omitted_findings = self.omitted;
    }
}

struct Scanner<'a, 'w> {
    at: usize,
    invalid: bool,
    meter: &'a mut Meter,
    findings: &'a mut Findings,
    selected_rules: Option<Rules>,
    work: &'a mut Work<'w>,
}

impl Scanner<'_, '_> {
    fn run<'a>(&mut self, input: &'a [u8], input_limit: usize) -> Result<Option<&'a str>, Error> {
        let len = input.len().min(input_limit);
        while self.at < len {
            // Validate only bytes covered by the remaining work budget.
            let start = self.at;
            let end = len.min(
                start.saturating_add(usize::try_from(self.work.remaining).unwrap_or(usize::MAX)),
            );
            let bytes = input.get(start..end).ok_or(Error::Internal)?;
            self.work.charge(bytes.len())?;
            let chunk = bytes
                .utf8_chunks()
                .next()
                .ok_or(Error::Exhausted(Resource::Work))?;
            let text = chunk.valid();
            let malformed = chunk.invalid();
            let used = text.len() + malformed.len();
            let next = start + used;
            let scalar_prefix = malformed
                .first()
                .is_some_and(|byte| (0xC2..=0xF4).contains(byte));
            let cut = scalar_prefix && next == end && end < input.len();
            // The validator checks one more byte when a scalar has an invalid continuation.
            let lookahead = usize::from(scalar_prefix && next < end);
            self.work.remaining +=
                u64::try_from(bytes.len() - used - lookahead).unwrap_or(u64::MAX);
            self.work.record_reads(used + lookahead);
            if !malformed.is_empty() && !cut {
                self.invalid = true;
                if self.work.decide(crate::Verdict::InvalidUtf8) {
                    self.work.refusal_source = Some(start + text.len()..next);
                }
            }
            // The validation charge also covers one scalar pass over these bytes.
            self.work.record_reads(text.len());
            for (offset, scalar) in text.char_indices() {
                let at = start + offset;
                let classes = Classes::for_edition(self.meter.edition, scalar);
                if classes.0 != 0
                    && !(self.findings.omit_whitespace_only
                        && classes.0 == Class::WhiteSpace as u16)
                {
                    self.findings.add(
                        at..at + scalar.len_utf8(),
                        FindingKind::Scalar { scalar, classes },
                        None,
                        self.work,
                    )?;
                }
                self.meter.scalar(at, scalar);
            }
            self.at = start + text.len();
            if !malformed.is_empty() && !cut {
                self.findings
                    .add(self.at..next, FindingKind::MalformedUtf8, None, self.work)?;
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
        rules_for_edition(
            self.meter.edition,
            text,
            closed,
            self.selected_rules,
            self.work,
            |range, kind, refusal, work| {
                if let Some(range) = range {
                    self.findings.add(
                        start + range.start..start + range.end,
                        kind,
                        refusal,
                        work,
                    )?;
                }
                Ok(())
            },
        )
    }
}

#[cfg(feature = "edition-u18")]
#[cfg_attr(not(all(test, feature = "emoji-data")), allow(dead_code))]
pub(super) fn rules(
    text: &str,
    closed: bool,
    selected_rules: Option<Rules>,
    work: &mut Work<'_>,
    // A missing span means the match is proven but its full range is still being read.
    emit: impl FnMut(
        Option<Range<usize>>,
        FindingKind,
        Option<Rule>,
        &mut Work<'_>,
    ) -> Result<(), Error>,
) -> Result<(), Error> {
    rules_for_edition(
        Edition::U18_0_2026,
        text,
        closed,
        selected_rules,
        work,
        emit,
    )
}

pub(super) fn rules_for_edition(
    edition: Edition,
    text: &str,
    closed: bool,
    selected_rules: Option<Rules>,
    work: &mut Work<'_>,
    // A missing span means the match is proven but its full range is still being read.
    mut emit: impl FnMut(
        Option<Range<usize>>,
        FindingKind,
        Option<Rule>,
        &mut Work<'_>,
    ) -> Result<(), Error>,
) -> Result<(), Error> {
    let selected = |policy| {
        selected_rules
            .is_some_and(|set| set.has(policy))
            .then_some(policy)
    };
    if selected_rules.is_none() || selected(Rule::TagPayloads).is_some() {
        tags(
            edition,
            text,
            closed,
            work,
            |span, kind, unexplained, work| {
                emit(
                    Some(span),
                    kind,
                    selected(Rule::TagPayloads).filter(|_| unexplained),
                    work,
                )
            },
        )?;
    }
    if selected_rules.is_none() && edition.has_emoji_data() {
        emoji::matches(edition, text, closed, work, |_, matched, work| {
            emit(Some(matched), FindingKind::Emoji, None, work)
        })?;
    } else if selected(Rule::Emoji).is_some() {
        if !edition.has_emoji_data() {
            return Err(Error::Internal);
        }
        emoji::matches(edition, text, closed, work, |_, matched, work| {
            emit(
                Some(matched),
                FindingKind::Emoji,
                selected(Rule::Emoji),
                work,
            )
        })?;
    }
    if let Some(selected_rules) = selected_rules {
        checks::scalars(
            edition,
            text,
            closed,
            selected_rules,
            work,
            |span, kind, policy, work| emit(Some(span), kind, Some(policy), work),
        )?;
    }
    if let Some(policy) = selected(Rule::Invisibles) {
        if !edition.has_emoji_data() {
            return Err(Error::Internal);
        }
        checks::invisible(edition, text, closed, work, |span, kind, work| {
            emit(Some(span), kind, Some(policy), work)
        })?;
    }
    if let Some(policy) = selected(Rule::NonNfc) {
        edition.normalization_changes(text, closed, work, |change, work| {
            emit(
                Some(change.start()..change.start() + change.source().len()),
                FindingKind::NonNfc,
                Some(policy),
                work,
            )
        })?;
    }
    let cr = selected(Rule::Cr);
    let line_breaks_rule = selected(Rule::LineBreaks);
    if selected_rules.is_none() || cr.is_some() || line_breaks_rule.is_some() {
        line_breaks(text, closed, work, |span, kind, work| {
            if let Some(rule) = cr.filter(|_| !matches!(kind, FindingKind::HardBreak { .. })) {
                emit(Some(span.clone()), kind, Some(rule), work)?;
            }
            if selected_rules.is_none() || line_breaks_rule.is_some() {
                emit(Some(span), kind, line_breaks_rule, work)?;
            }
            Ok(())
        })?;
    }
    for rule in [Rule::PasteDebris, Rule::SpaceVariants, Rule::HyphenVariants] {
        if selected(rule).is_some() {
            paste_scalars(rule, text, work, |span, scalar, _, work| {
                let kind = FindingKind::Scalar {
                    scalar,
                    classes: Classes::for_edition(edition, scalar),
                };
                emit(Some(span), kind, Some(rule), work)
            })?;
        }
    }
    if let Some(rule) = selected(Rule::LineEndWhitespace) {
        line_end_whitespace(edition, text, closed, work, |span, work| {
            emit(Some(span), FindingKind::LineEndWhitespace, Some(rule), work)
        })?;
    }
    if let Some(rule) = selected(Rule::OuterWhitespace) {
        outer_whitespace(edition, text, closed, work, |span, work| {
            emit(span, FindingKind::OuterWhitespace, Some(rule), work)
        })?;
    }
    if let Some(rule) = selected(Rule::RepeatedSpaces) {
        repeated_spaces(edition, text, closed, work, |span, work| {
            emit(span, FindingKind::RepeatedSpaces, Some(rule), work)
        })?;
    }
    if let Some(rule) = selected(Rule::MixedScriptWords) {
        checks::mixed_script_words(edition, text, closed, work, |span, work| {
            emit(span, FindingKind::MixedScriptWord, Some(rule), work)
        })?;
    }
    Ok(())
}

pub(super) fn paste_scalars(
    rule: Rule,
    text: &str,
    work: &mut Work<'_>,
    mut emit: impl FnMut(Range<usize>, char, &'static str, &mut Work<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        let replacement = match (rule, scalar) {
            (Rule::PasteDebris, '\u{00AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}') => "",
            (
                Rule::SpaceVariants,
                '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}',
            ) => " ",
            (Rule::HyphenVariants, '\u{2010}' | '\u{2011}') => "-",
            _ => continue,
        };
        emit(at..at + scalar.len_utf8(), scalar, replacement, work)?;
    }
    Ok(())
}

pub(super) fn is_line_break(scalar: char) -> bool {
    matches!(scalar, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

pub(super) fn is_horizontal_whitespace(edition: Edition, scalar: char) -> bool {
    Classes::for_edition(edition, scalar).contains(Class::WhiteSpace) && !is_line_break(scalar)
}

pub(super) fn line_end_whitespace(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut Work<'_>,
    mut emit: impl FnMut(Range<usize>, &mut Work<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut run = None;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        if is_horizontal_whitespace(edition, scalar) {
            run.get_or_insert(at);
        } else if let Some(start) = run.take()
            && is_line_break(scalar)
        {
            emit(start..at, work)?;
        }
    }
    if let Some(start) = run.filter(|_| closed) {
        emit(start..text.len(), work)?;
    }
    Ok(())
}

pub(super) fn outer_whitespace(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut Work<'_>,
    mut emit: impl FnMut(Option<Range<usize>>, &mut Work<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut run = None;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        if Classes::for_edition(edition, scalar).contains(Class::WhiteSpace) {
            if at == 0 {
                emit(None, work)?;
            }
            run.get_or_insert(at);
        } else if run.take() == Some(0) {
            emit(Some(0..at), work)?;
        }
    }
    if let Some(start) = run.filter(|_| closed) {
        emit(Some(start..text.len()), work)?;
    }
    Ok(())
}

fn repeated_spaces(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut Work<'_>,
    mut emit: impl FnMut(Option<Range<usize>>, &mut Work<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut run: Option<(usize, bool)> = None;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        if is_horizontal_whitespace(edition, scalar) {
            if let Some((_, multiple)) = &mut run {
                if !*multiple {
                    emit(None, work)?;
                    *multiple = true;
                }
            } else {
                run = Some((at, false));
            }
        } else if let Some((start, true)) = run.take() {
            emit(Some(start..at), work)?;
        }
    }
    if let Some((start, true)) = run.filter(|_| closed) {
        emit(Some(start..text.len()), work)?;
    }
    Ok(())
}

pub(super) fn source<'a>(
    input: &'a [u8],
    input_limit: usize,
    work: &mut Work<'_>,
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
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut Work<'_>,
    mut emit: impl FnMut(Range<usize>, FindingKind, bool, &mut Work<'_>) -> Result<(), Error>,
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
            let lookahead = chars.as_str().as_bytes().get(..4);
            work.record_reads(lookahead.map_or(0, <[u8]>::len));
            if !lookahead.is_some_and(|bytes| {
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
            && {
                work.record_reads(rest.len().min(4));
                rest.starts_with("\u{E007F}")
            }
            && ascii
                .get(..len)
                .and_then(|id| std::str::from_utf8(id).ok())
                .is_some_and(|id| edition.is_flag_id(id));
        emit(at..end, FindingKind::TagPayload, !flag && !legacy, work)?;
        if let Some((before, _)) = previous {
            if flag {
                emit(before..end + 4, FindingKind::FlagTagSequence, false, work)?;
            }
            if legacy {
                emit(before..end, FindingKind::LegacyLanguageTag, false, work)?;
            }
        }
        previous = Some((at, c));
    }
    Ok(())
}

pub(super) fn line_breaks(
    text: &str,
    closed: bool,
    work: &mut Work<'_>,
    mut visit: impl FnMut(Range<usize>, FindingKind, &mut Work<'_>) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut chars = text.char_indices();
    while let Some((at, c)) = work.next_char_index(&mut chars)? {
        let (end, kind) = match c {
            '\r' => {
                let next = chars.as_str().as_bytes().first();
                work.record_reads(usize::from(next.is_some()));
                if next == Some(&b'\n') {
                    work.next_char_index(&mut chars)?;
                    (at + 2, FindingKind::CrLf)
                } else if next.is_none() && !closed {
                    break;
                } else {
                    (at + 1, FindingKind::Cr)
                }
            }
            _ if is_line_break(c) => (at + c.len_utf8(), FindingKind::HardBreak { scalar: c }),
            _ => continue,
        };
        visit(at..end, kind, work)?;
    }
    Ok(())
}

#[cfg(all(test, debug_assertions, feature = "edition-u18"))]
#[test]
#[allow(clippy::unwrap_used)]
fn malformed_source_prepays_findings_consolidation_at_any_retention_cap() {
    let mut input = vec![0; 100_001];
    if let Some(first) = input.first_mut() {
        *first = 0xFF;
    }
    for cap in [0, 1, input.len()] {
        let mut work = Work::new(u64::try_from(input.len()).unwrap_or(u64::MAX));
        let mut findings = Findings::new(cap, false);
        let (mut scan, _) = source(
            &input,
            input.len(),
            &mut work,
            &mut findings,
            &mut Meter::default(),
            Some(Rules::default()),
        )
        .unwrap();
        assert_eq!(scan.utf8, Utf8::Invalid);
        assert_eq!(work.remaining, 0);
        assert_eq!(work.reads, u64::try_from(input.len() * 3 - 2).unwrap());
        let allocation = findings.priority.as_ptr();
        findings.finish(&mut scan);
        assert_eq!(scan.findings.len(), cap);
        assert_eq!(scan.omitted_findings, input.len() - cap);
        if cap > 0 {
            assert_eq!(scan.findings.as_ptr(), allocation);
            assert_eq!(
                scan.findings.first().map(|finding| finding.kind),
                Some(FindingKind::MalformedUtf8)
            );
        }
    }
}
