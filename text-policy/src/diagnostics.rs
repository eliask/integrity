//! Experimental: a refusal's violations grouped by location, what each finding is, and the checks
//! the refusal left unrun.
//!
//! This view sits above the stable refusal record and is built from it: the record keeps every
//! violation as found, and this view only groups, names and explains them. It can change in any
//! release.

use std::borrow::Cow;

use crate::admission::{Edited, location_of};
use crate::catalogue::{self, Explanation};
use crate::{
    CheckPoint, Class, ConflictCause, Edition, Location, MatchKind, Policy, Reason, Refused,
    RuleId, Unit, Violation, WITNESSES,
};

/// A check of admission, in the order admission runs them. A refusal stops at the first stage
/// that fails, so the checks after it are not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Check {
    /// The repair passes after the one that failed.
    Repairs,
    /// The rejected rules and the repertoire, on the repaired candidate.
    Rules,
    /// NFC and the checks of the normalized output.
    Normalization,
    /// The length limits, which only the final output can be measured against.
    Limits,
}

impl Check {
    /// Every check, in the order admission runs them.
    pub const ALL: [Self; 4] = [
        Self::Repairs,
        Self::Rules,
        Self::Normalization,
        Self::Limits,
    ];

    /// `repairs`, `rules`, `normalization` or `limits`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Repairs => "repairs",
            Self::Rules => "rules",
            Self::Normalization => "normalization",
            Self::Limits => "limits",
        }
    }

    const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// A set of checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Checks(u8);

impl Checks {
    pub const fn contains(self, check: Check) -> bool {
        self.0 & check.bit() != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The checks, in the order admission runs them.
    pub fn iter(self) -> impl Iterator<Item = Check> {
        Check::ALL
            .into_iter()
            .filter(move |&check| self.contains(check))
    }

    /// One bit per check, `1 << n` for the `n`th of [`Check::ALL`], as the C ABI gives them.
    pub const fn bits(self) -> u32 {
        self.0 as u32
    }

    const fn with(self, check: Check, present: bool) -> Self {
        if present {
            Self(self.0 | check.bit())
        } else {
            self
        }
    }
}

impl Refused {
    /// Experimental: the checks of `policy` this refusal left unrun, because it stopped at an
    /// earlier stage. Pass the policy that refused. A form can then say "length limits were not
    /// checked" instead of implying the text meets them. A refusal at the output stage ran every
    /// check.
    pub fn checks_not_run(&self, policy: &Policy) -> Checks {
        let plan = policy.plan();
        let limits = Unit::ALL.into_iter().any(|unit| {
            let bounds = policy.limit(unit);
            bounds.min.is_some() || bounds.max.is_some()
        });
        let repairs_after = |failed: Option<crate::RuleId>| {
            let mut after = failed.is_none();
            plan.prelim_repairs().any(|rule| {
                if Some(rule) == failed {
                    after = true;
                    return false;
                }
                after
            })
        };
        let rules = plan.candidate_matchers().next().is_some();
        let none = Checks::default();
        match self.at() {
            CheckPoint::Ingress => none
                .with(Check::Repairs, repairs_after(None))
                .with(Check::Rules, rules)
                .with(Check::Normalization, plan.repair_nfc)
                .with(Check::Limits, limits),
            CheckPoint::Repair(rule) => none
                .with(Check::Repairs, repairs_after(Some(rule)))
                .with(Check::Rules, rules)
                .with(Check::Normalization, plan.repair_nfc)
                .with(Check::Limits, limits),
            CheckPoint::Candidate => none
                .with(Check::Normalization, plan.repair_nfc)
                .with(Check::Limits, limits),
            CheckPoint::Output => none,
        }
    }

    /// Experimental: the kept violations grouped by location, one [`Finding`] per location. Pass
    /// the edition of the policy that refused, which names the characters.
    ///
    /// Findings come from the kept violations ([`Refused::violations`]); when the refusal is
    /// truncated, later locations are not among them, and [`Findings::is_truncated`] says so.
    pub fn findings(&self, edition: Edition) -> Findings<'_> {
        let violations = self.violations();
        let mut members = [0u8; WITNESSES];
        let mut starts = [0u8; WITNESSES + 1];
        let mut taken = [false; WITNESSES];
        let mut len = 0usize;
        let mut filled = 0usize;
        for (i, first) in violations.iter().enumerate().take(WITNESSES) {
            if taken.get(i).copied().unwrap_or(true) {
                continue;
            }
            if let Some(start) = starts.get_mut(len) {
                *start = u8::try_from(filled).unwrap_or(u8::MAX);
            }
            len += 1;
            for (j, other) in violations.iter().enumerate().take(WITNESSES).skip(i) {
                if taken.get(j).copied().unwrap_or(true) || other.location() != first.location() {
                    continue;
                }
                if let (Some(slot), Some(member)) = (taken.get_mut(j), members.get_mut(filled)) {
                    *slot = true;
                    *member = u8::try_from(j).unwrap_or(u8::MAX);
                    filled += 1;
                }
            }
        }
        if let Some(end) = starts.get_mut(len) {
            *end = u8::try_from(filled).unwrap_or(u8::MAX);
        }
        Findings {
            refused: self,
            edition,
            members,
            starts,
            len,
        }
    }
}

/// Experimental: a refusal's kept violations, one entry per location.
#[derive(Clone, Debug)]
pub struct Findings<'r> {
    refused: &'r Refused,
    edition: Edition,
    /// Violation indices, grouped: group `g` is `members[starts[g]..starts[g + 1]]`.
    members: [u8; WITNESSES],
    starts: [u8; WITNESSES + 1],
    len: usize,
}

impl<'r> Findings<'r> {
    /// The number of locations found among the kept violations.
    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The finding at `index`, in the order of the kept violations: by where each location starts
    /// and ends, whole-field limits last.
    pub fn get(&self, index: usize) -> Option<Finding<'r>> {
        if index >= self.len {
            return None;
        }
        let start = usize::from(*self.starts.get(index)?);
        let end = usize::from(*self.starts.get(index + 1)?);
        let mut members = [0u8; WITNESSES];
        members
            .get_mut(..end.checked_sub(start)?)?
            .copy_from_slice(self.members.get(start..end)?);
        Some(Finding {
            violations: self.refused.violations(),
            members,
            len: end - start,
            edition: self.edition,
        })
    }

    /// Every finding, in order.
    pub fn iter(&self) -> impl Iterator<Item = Finding<'r>> + '_ {
        (0..self.len).filter_map(|index| self.get(index))
    }

    /// The stage that failed.
    pub const fn at(&self) -> CheckPoint {
        self.refused.at()
    }

    /// The number of violations, kept or not; several can share one location.
    pub const fn violations_total(&self) -> u64 {
        self.refused.total()
    }

    /// Whether violations were left out of the record, and so locations out of these findings.
    pub fn is_truncated(&self) -> bool {
        self.refused.is_truncated()
    }
}

/// Experimental: everything a refusal found at one location.
#[derive(Clone, Copy, Debug)]
pub struct Finding<'a> {
    violations: &'a [Violation],
    /// The first `len` are the indices of its violations, the primary first.
    members: [u8; WITNESSES],
    len: usize,
    edition: Edition,
}

impl<'a> Finding<'a> {
    fn violation(&self, member: usize) -> Option<&'a Violation> {
        if member >= self.len {
            return None;
        }
        self.violations.get(usize::from(*self.members.get(member)?))
    }

    fn primary_violation(&self) -> Option<&'a Violation> {
        self.violation(0)
    }

    /// Where it is in the original input, in the input's units.
    pub fn location(&self) -> Location<'a> {
        self.primary_violation()
            .map_or(Location::WholeField, Violation::location)
    }

    /// The first reason in catalogue order: rules from the most to the least severe, then the
    /// repertoire, then length limits.
    pub fn primary(&self) -> Option<&'a Reason> {
        self.primary_violation().map(Violation::reason)
    }

    /// The other reasons at the same location, in catalogue order.
    pub fn secondary(&self) -> impl Iterator<Item = &'a Reason> + 'a {
        let this = *self;
        (1..self.len).filter_map(move |member| this.violation(member).map(Violation::reason))
    }

    /// Every violation at this location, the primary first: the same location, each with its own
    /// reason.
    pub fn violations(&self) -> impl Iterator<Item = &'a Violation> + 'a {
        let this = *self;
        (0..self.len).filter_map(move |member| this.violation(member))
    }

    /// Every reason, the primary first.
    pub fn reasons(&self) -> impl Iterator<Item = &'a Reason> + 'a {
        let this = *self;
        (0..self.len).filter_map(move |member| this.violation(member).map(Violation::reason))
    }

    /// The character the finding is about: the one a reason matched, or for a repair that would
    /// change how the characters around it combine, the character the repair edits.
    pub fn scalar(&self) -> Option<char> {
        self.reasons()
            .find_map(|reason| reason.kind().and_then(crate::MatchKind::scalar))
            .or_else(|| self.edited().map(|(scalar, _)| scalar))
    }

    /// The Unicode name of [`Finding::scalar`], or `U+XXXX` in a build without names; for a
    /// finding with no single character, what the primary reason matched, such as `word with
    /// incompatible scripts`.
    pub fn name(&self) -> Option<Cow<'static, str>> {
        if let Some(scalar) = self.scalar() {
            return Some(
                self.edition
                    .unicode()
                    .scalar_display_name(scalar)
                    .unwrap_or_else(|| Cow::Owned(format!("U+{:04X}", u32::from(scalar)))),
            );
        }
        self.primary()
            .and_then(Reason::kind)
            .map(|kind| kind.label(self.edition))
    }

    /// For a repair that would change grapheme segmentation, the character whose removal or
    /// replacement causes it and where it is in the original; [`Finding::location`] gives the
    /// neighbors whose clusters would change. For white space that `line-end-whitespace@1` would
    /// trim before a character attached to it, such as a skin-tone swatch after a space, it is
    /// that attached character, which the trim would attach to the character before the space.
    pub fn edited(&self) -> Option<(char, Location<'a>)> {
        let edited: &'a Edited = self.primary_violation()?.edited.as_ref()?;
        Some((edited.scalar, location_of(&edited.location)))
    }

    /// The stage the violations fail.
    pub fn at(&self) -> Option<CheckPoint> {
        self.primary_violation().map(Violation::at)
    }

    /// The primary reason's explanation and next step from the shared catalogue. A rule's match
    /// of U+FEFF at the very start of the input is the byte-order mark that marks a file's
    /// encoding, so it gets [`catalogue::byte_order_mark`], which says to strip it as one; a
    /// match kind that says more than its rule gets [`catalogue::match_kind`].
    pub fn explanation(&self) -> Option<Explanation> {
        let primary = self.primary()?;
        let at_start = match self.location() {
            Location::Exact(range) | Location::Covering(range) => range.start == 0,
            _ => false,
        };
        if let Reason::Rule { kind, .. } = primary
            && kind.scalar() == Some('\u{FEFF}')
        {
            return Some(if at_start {
                *catalogue::byte_order_mark()
            } else {
                *catalogue::byte_order_mark_inside_text()
            });
        }
        // An emoji outside the packs: no pack includes one, so only the unrestricted
        // repertoire takes it.
        if let Reason::OutsideRepertoire {
            kind: MatchKind::OutsideRepertoire { scalar },
        } = primary
            && crate::matchers::is_emoji(self.edition, *scalar)
        {
            return Some(*catalogue::emoji_outside_packs());
        }
        if let Some(explanation) = primary.kind().and_then(catalogue::match_kind) {
            return Some(*explanation);
        }
        if let Reason::Rule { id, kind } = primary
            && matches!(
                *id,
                RuleId::CONTROLS_V1
                    | RuleId::CONTROLS_EXCEPT_LF_V1
                    | RuleId::CONTROLS_EXCEPT_TAB_LF_V1
                    | RuleId::SOURCE_CONTROLS_V1
            )
            && kind.scalar().is_some_and(crate::c1::is_c1)
        {
            return Some(*catalogue::c1_control());
        }
        if let Reason::RepairConflict {
            id: RuleId::LINE_END_WHITESPACE_V1,
            cause: ConflictCause::ChangesGraphemeSegmentation,
        } = primary
            && self.edited().is_some_and(|(scalar, _)| {
                !self.edition.classes(scalar).contains(Class::WhiteSpace)
            })
        {
            return Some(*catalogue::attached_after_whitespace());
        }
        Some(catalogue::reason(primary))
    }
}
