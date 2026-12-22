//! `text-inspect facts --inventory`: every Unicode scalar value under one edition, its scalar
//! features, the crate's [`Class`] vocabulary, and what each rule, pack and exemption reports for
//! the scalar as a one-scalar text.
//!
//! A singleton population is exactly the set of scalars that a matcher reports when the scalar is
//! the whole text. For a scalar-local rule, such as `controls@1`, that is the rule's population.
//! For a contextual rule, such as `invisibles@1`, it only describes the scalar on its own: the same
//! scalar can pass or match in other contexts.

use std::fmt::Write as _;

use bounded_unicode::GeneralCategory;
use text_policy::inspection::InspectionOutcome;
use text_policy::{Class, OperationError, Options};

use crate::facts::{Plan, counts};
use crate::sha256::{hex_digest, sha256};

/// A set of scalar values, kept as ordered disjoint inclusive ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Population {
    count: u64,
    ranges: Vec<(u32, u32)>,
}

impl Population {
    /// Add `cp`, which must exceed every value already present.
    fn push(&mut self, cp: u32) {
        self.count += 1;
        match self.ranges.last_mut() {
            Some((_, end)) if end.checked_add(1) == Some(cp) => *end = cp,
            _ => self.ranges.push((cp, cp)),
        }
    }

    /// Number of scalar values.
    pub(crate) const fn count(&self) -> u64 {
        self.count
    }

    /// Ordered disjoint inclusive ranges. U+D7FF and U+E000 are not adjacent.
    pub(crate) fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    /// One line per range, `START..END` in uppercase hexadecimal with at least four digits,
    /// each followed by a line feed. A single scalar is written as `X..X`.
    pub(crate) fn listing(&self) -> String {
        let mut out = String::new();
        for &(start, end) in &self.ranges {
            let _ = writeln!(out, "{start:04X}..{end:04X}");
        }
        out
    }

    /// SHA-256 hex digest of [`Population::listing`].
    pub(crate) fn fingerprint(&self) -> String {
        hex_digest(&sha256(self.listing().as_bytes()))
    }
}

/// The singleton population of a span-bearing feature, with its overlap with each
/// `General_Category` value and each [`Class`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SingletonPopulation {
    feature: usize,
    by_category: Vec<(GeneralCategory, u64)>,
    by_class: Vec<(Class, u64)>,
}

impl SingletonPopulation {
    /// Index into the vocabulary.
    pub(crate) const fn feature(&self) -> usize {
        self.feature
    }

    /// Scalars of the population per `General_Category`, nonzero only, in category order.
    pub(crate) fn by_category(&self) -> &[(GeneralCategory, u64)] {
        &self.by_category
    }

    /// Scalars of the population per class, nonzero only, in class order.
    pub(crate) fn by_class(&self) -> &[(Class, u64)] {
        &self.by_class
    }
}

/// Populations over all 1,112,064 scalar values of the plan's edition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScalarInventory {
    scalars: u64,
    features: Vec<Population>,
    classes: Vec<(Class, Population)>,
    singletons: Vec<SingletonPopulation>,
}

impl ScalarInventory {
    /// Scalar values enumerated.
    pub(crate) const fn scalars(&self) -> u64 {
        self.scalars
    }

    /// One population per feature of the vocabulary, in its order: the
    /// scalars with a scalar feature, or whose singleton text has an occurrence.
    pub(crate) fn features(&self) -> &[Population] {
        &self.features
    }

    /// Population of every inspection [`Class`], including those that equal a
    /// `General_Category` value. `Class::Unassigned` excludes noncharacters.
    pub(crate) fn classes(&self) -> &[(Class, Population)] {
        &self.classes
    }

    /// Breakdown of every span-bearing feature's singleton population.
    pub(crate) fn singletons(&self) -> &[SingletonPopulation] {
        &self.singletons
    }
}

/// Inspect every scalar value as a one-scalar text under `plan`'s vocabulary.
///
/// # Errors
///
/// The [`OperationError`] of an inspection that did not complete, which indicates a defect
/// because each scalar gets caps far above what one scalar needs.
pub(crate) fn scalar_inventory(plan: &Plan) -> Result<ScalarInventory, OperationError> {
    let edition = plan.edition();
    let options = Options::for_max_input(4);
    let plan = Plan::new(edition, 0).map_err(|_| OperationError::Internal)?;
    let mut features = vec![Population::default(); plan.features().len()];
    let mut classes: Vec<(Class, Population)> = Class::ALL
        .iter()
        .map(|&class| (class, Population::default()))
        .collect();
    let mut singletons: Vec<(usize, [u64; 30], [u64; 13])> = plan
        .features()
        .iter()
        .enumerate()
        .filter(|(_, feature)| feature.kind().has_occurrences())
        .map(|(index, _)| (index, [0; 30], [0; 13]))
        .collect();
    let mut scalars = 0u64;
    let mut buffer = [0; 4];
    for scalar in (0..=0x10_FFFFu32).filter_map(char::from_u32) {
        let text = scalar.encode_utf8(&mut buffer);
        let cp = u32::from(scalar);
        scalars += 1;
        let InspectionOutcome::Complete(inspection) = plan.inspect(&*text, options)? else {
            return Err(OperationError::Internal);
        };
        let counts: Vec<u64> = counts(&inspection).collect();
        for (population, &count) in features.iter_mut().zip(&counts) {
            if count > 0 {
                population.push(cp);
            }
        }
        let scalar_classes = edition.classes(scalar);
        for (class, population) in &mut classes {
            if scalar_classes.contains(*class) {
                population.push(cp);
            }
        }
        let category = edition
            .unicode()
            .general_category(scalar)
            .ok_or(OperationError::Internal)?;
        for (index, by_category, by_class) in &mut singletons {
            if counts.get(*index).copied().unwrap_or(0) == 0 {
                continue;
            }
            if let Some(slot) = by_category.get_mut(usize::from(category as u8)) {
                *slot += 1;
            }
            for (slot, class) in by_class.iter_mut().zip(Class::ALL) {
                if scalar_classes.contains(class) {
                    *slot += 1;
                }
            }
        }
    }
    let singletons = singletons
        .into_iter()
        .map(|(feature, by_category, by_class)| SingletonPopulation {
            feature,
            by_category: GeneralCategory::ALL
                .into_iter()
                .zip(by_category)
                .filter(|&(_, count)| count > 0)
                .collect(),
            by_class: Class::ALL
                .into_iter()
                .zip(by_class)
                .filter(|&(_, count)| count > 0)
                .collect(),
        })
        .collect();
    Ok(ScalarInventory {
        scalars,
        features,
        classes,
        singletons,
    })
}
