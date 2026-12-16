//! Every Unicode scalar value under one edition: its scalar features, the crate's [`Class`]
//! vocabulary, and what each rule, pack and exemption reports for the scalar as a one-scalar
//! text.
//!
//! A singleton population is exactly the set of scalars that a matcher reports when the scalar is
//! the whole text. For a scalar-local rule, such as `controls@1`, that is the rule's population.
//! For a contextual rule, such as `invisibles@1`, it only describes the scalar on its own: the same
//! scalar can pass or match in other contexts. [`for_each_probe`] also puts every assigned scalar
//! between copies of chosen context scalars, the probes the behaviour digests use.

use std::fmt::Write as _;
use std::ops::ControlFlow;

use bounded_unicode::GeneralCategory;

use super::{InspectionOutcome, InspectionPlan};
use crate::sha256::{hex_digest, sha256};
use crate::{Class, OperationError, Options};

/// A set of scalar values, kept as ordered disjoint inclusive ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Population {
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
    pub const fn count(&self) -> u64 {
        self.count
    }

    /// Ordered disjoint inclusive ranges. U+D7FF and U+E000 are not adjacent.
    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    /// One line per range, `START..END` in uppercase hexadecimal with at least four digits,
    /// each followed by a line feed. A single scalar is written as `X..X`.
    pub fn listing(&self) -> String {
        let mut out = String::new();
        for &(start, end) in &self.ranges {
            let _ = writeln!(out, "{start:04X}..{end:04X}");
        }
        out
    }

    /// SHA-256 hex digest of [`Population::listing`].
    pub fn fingerprint(&self) -> String {
        hex_digest(&sha256(self.listing().as_bytes()))
    }
}

/// The singleton population of a span-bearing feature, with its overlap with each
/// `General_Category` value and each [`Class`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SingletonPopulation {
    feature: usize,
    by_category: Vec<(GeneralCategory, u64)>,
    by_class: Vec<(Class, u64)>,
}

impl SingletonPopulation {
    /// Index into [`InspectionPlan::features`].
    pub const fn feature(&self) -> usize {
        self.feature
    }

    /// Scalars of the population per `General_Category`, nonzero only, in category order.
    pub fn by_category(&self) -> &[(GeneralCategory, u64)] {
        &self.by_category
    }

    /// Scalars of the population per class, nonzero only, in class order.
    pub fn by_class(&self) -> &[(Class, u64)] {
        &self.by_class
    }
}

/// Populations over all 1,112,064 scalar values of the plan's edition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScalarInventory {
    scalars: u64,
    features: Vec<Population>,
    classes: Vec<(Class, Population)>,
    singletons: Vec<SingletonPopulation>,
}

impl ScalarInventory {
    /// Scalar values enumerated.
    pub const fn scalars(&self) -> u64 {
        self.scalars
    }

    /// One population per feature of the plan, in [`InspectionPlan::features`] order: the
    /// scalars with a scalar feature, or whose singleton text has an occurrence.
    pub fn features(&self) -> &[Population] {
        &self.features
    }

    /// Population of every inspection [`Class`], including those that equal a
    /// `General_Category` value. `Class::Unassigned` excludes noncharacters.
    pub fn classes(&self) -> &[(Class, Population)] {
        &self.classes
    }

    /// Breakdown of every span-bearing feature's singleton population.
    pub fn singletons(&self) -> &[SingletonPopulation] {
        &self.singletons
    }
}

/// Probe texts under one edition, in a fixed order.
#[derive(Clone, Copy, Debug)]
pub enum Probes<'a> {
    /// Every scalar value alone, in scalar order.
    Scalars,
    /// For each context scalar in turn, every assigned scalar (`General_Category` other than
    /// `Cn`), in scalar order, between two copies of the context scalar.
    Contexts(&'a [char]),
}

/// Call `visit` with each probe text of `probes` under the plan's edition, in order, until it
/// breaks.
pub fn for_each_probe<B>(
    plan: &InspectionPlan,
    probes: Probes<'_>,
    mut visit: impl FnMut(&str) -> ControlFlow<B>,
) -> ControlFlow<B> {
    let scalars = (0..=0x10_FFFFu32).filter_map(char::from_u32);
    match probes {
        Probes::Scalars => {
            let mut buffer = [0; 4];
            for scalar in scalars {
                visit(scalar.encode_utf8(&mut buffer))?;
            }
        }
        Probes::Contexts(contexts) => {
            let edition = plan.edition();
            let assigned: Vec<char> = scalars
                .filter(|&scalar| edition.general_category(scalar) != Some(GeneralCategory::Cn))
                .collect();
            let mut text = String::new();
            for &context in contexts {
                for &scalar in &assigned {
                    text.clear();
                    text.extend([context, scalar, context]);
                    visit(&text)?;
                }
            }
        }
    }
    ControlFlow::Continue(())
}

/// Inspect every scalar value as a one-scalar text with `plan`.
///
/// # Errors
///
/// The [`OperationError`] of an inspection that did not complete, which indicates a defect
/// because each scalar gets caps far above what one scalar needs.
pub fn scalar_inventory(plan: &InspectionPlan) -> Result<ScalarInventory, OperationError> {
    let edition = plan.edition();
    let options = Options::for_max_input(4);
    let plan = plan.clone().with_spans_per_feature(0);
    let mut features = vec![Population::default(); plan.features().len()];
    let mut classes: Vec<(Class, Population)> = Class::ALL
        .iter()
        .map(|&class| (class, Population::default()))
        .collect();
    let mut singletons: Vec<(usize, [u64; 30], [u64; 13])> = plan
        .features()
        .iter()
        .enumerate()
        .filter(|(_, feature)| feature.kind().has_spans())
        .map(|(index, _)| (index, [0; 30], [0; 13]))
        .collect();
    let mut scalars = 0u64;
    let visited = for_each_probe(&plan, Probes::Scalars, |text| {
        let Some(scalar) = text.chars().next() else {
            return ControlFlow::Break(OperationError::Internal);
        };
        let cp = u32::from(scalar);
        scalars += 1;
        let inspection = match plan.inspect(text, options) {
            Ok(InspectionOutcome::Complete(inspection)) => inspection,
            Err(error) => return ControlFlow::Break(error),
            Ok(InspectionOutcome::InvalidEncoding(_)) => {
                return ControlFlow::Break(OperationError::Internal);
            }
        };
        for (population, &count) in features.iter_mut().zip(inspection.counts()) {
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
        let Some(category) = edition.general_category(scalar) else {
            return ControlFlow::Break(OperationError::Internal);
        };
        for (index, by_category, by_class) in &mut singletons {
            if inspection.counts().get(*index).copied().unwrap_or(0) == 0 {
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
        ControlFlow::Continue(())
    });
    if let ControlFlow::Break(ex) = visited {
        return Err(ex);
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
